//! Clés, registre et liens chiffrés de la flotte : deux engins et un poste.

use std::cell::Cell;
use std::error::Error;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use matrix::mx_core::{EntityName, EntityPrefix, Hlc, NodeId, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{Destination, Frame, Signer as _, Transport, TransportError};
use mx_crypto_link::{Entropy, EntropyError, KeyId, LinkBudget, LinkPeers, Psk, XChaChaPskLink};
use mx_transport_udp::DEFAULT_PAYLOAD;

pub(crate) type Resultat<T> = Result<T, Box<dyn Error>>;

pub(crate) const THEATRE: &str = "t1";
/// Le plus grand contenu émis, un segment de trace de 5 s (808 octets), y tient ; et le budget
/// reste sous la charge UDP d'un lien sans MTU déclaré, surcoût du chiffrement retiré.
pub(crate) const FRAME_BYTES: usize = 1_100;

/// L'aléa du système. Il faut `/dev/urandom` : Linux, comme tout Unix.
#[derive(Debug)]
pub(crate) struct Urandom;

impl Entropy for Urandom {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(dest))
            .map_err(|_| EntropyError)
    }
}

fn secret() -> Resultat<[u8; 32]> {
    let mut bytes = [0; 32];
    Urandom.fill(&mut bytes).map_err(|_| "aléa indisponible")?;
    Ok(bytes)
}

/// Un nœud : sa clé (fichier de 32 octets, comme en production) et son journal.
#[derive(Debug, Clone)]
pub(crate) struct Identite {
    pub(crate) nom: &'static str,
    pub(crate) id: NodeId,
    pub(crate) cle: PathBuf,
    pub(crate) journal: PathBuf,
}

/// Ce que la mise en service distribue : les identités, le registre et une clé par lien.
#[derive(Debug, Clone)]
pub(crate) struct Flotte {
    pub(crate) engins: [Identite; 2],
    pub(crate) poste: Identite,
    pub(crate) registre: Registry,
    cles_de_lien: [[u8; 32]; 2],
}

impl Flotte {
    /// Tire les clés et écrit dans `dir` ce que chaque nœud garde. La clé d'administration
    /// signe le registre puis est jetée : aucun nœud ne la détient.
    pub(crate) fn provisionner(dir: &Path, maintenant_ms: u64) -> Resultat<Self> {
        let admin = Ed25519Signer::from_seed(secret()?);
        let mut registre = Registry::new(THEATRE, [admin.public_key()])?;
        let tout: EntityPrefix = "".parse()?;
        let date = Hlc::from_raw(maintenant_ms << 16);
        let mut identite = |nom: &'static str| -> Resultat<Identite> {
            let graine = secret()?;
            let cle = dir.join(format!("{nom}.key"));
            ecrire_prive(&cle, &graine)?;
            let publique = Ed25519Signer::from_seed(graine).public_key();
            for contenu in [
                mx_registry::enrolment(THEATRE, &publique)?,
                mx_registry::acl_grant(THEATRE, &publique, &tout)?,
            ] {
                registre.admit(&signer(contenu, &admin, date)?)?;
            }
            Ok(Identite {
                nom,
                id: NodeId(publique.0),
                cle,
                journal: dir.join(format!("{nom}.redb")),
            })
        };
        let engins = [identite("a")?, identite("b")?];
        let poste = identite("poste")?;
        Ok(Self {
            engins,
            poste,
            registre,
            cles_de_lien: [secret()?, secret()?],
        })
    }

    /// Le lien chiffré entre l'engin `engin` (0 ou 1) et le poste, vu de `local`.
    pub(crate) fn chiffrer<T: Transport>(
        &self,
        engin: usize,
        local: NodeId,
        voisin: NodeId,
        brut: T,
    ) -> Resultat<XChaChaPskLink<T>> {
        let cle = self.cles_de_lien.get(engin).ok_or("engin inconnu")?;
        Ok(XChaChaPskLink::open(
            brut,
            LinkPeers {
                local,
                neighbor: voisin,
            },
            KeyId::try_from(1)?,
            &Psk::new(*cle),
            LinkBudget(DEFAULT_PAYLOAD),
            &mut Urandom,
        )?)
    }
}

fn ecrire_prive(chemin: &Path, octets: &[u8]) -> Resultat<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(chemin)?, octets)?;
    Ok(())
}

fn signer(
    (entite, contenu): (EntityName, Vec<u8>),
    admin: &Ed25519Signer,
    date: Hlc,
) -> Resultat<VerifiedOp> {
    let op = Operation::new(
        entite,
        Vec::new(),
        date,
        admin.public_key(),
        Priority::Flash,
        contenu,
    )?;
    Ok(open(seal(&op, admin)?)?)
}

/// Les liens d'un nœud, un par voisin : `matrix::Node` ne prend qu'un `Transport`.
#[derive(Debug)]
pub(crate) struct Liens<T> {
    liens: Vec<(NodeId, T)>,
    tour: usize,
}

impl<T> Liens<T> {
    pub(crate) fn new(liens: Vec<(NodeId, T)>) -> Self {
        Self { liens, tour: 0 }
    }

    pub(crate) fn voisins(&self) -> Vec<NodeId> {
        self.liens.iter().map(|(id, _)| *id).collect()
    }
}

impl<T: Transport> Transport for Liens<T> {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.liens
            .iter_mut()
            .find(|(id, _)| *to == Destination::Peer(*id))
            .ok_or(TransportError::Unreachable)?
            .1
            .send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        for _ in 0..self.liens.len() {
            self.tour = (self.tour + 1) % self.liens.len();
            if let Some(recu) = self.liens.get_mut(self.tour)?.1.poll_recv() {
                return Some(recu);
            }
        }
        None
    }
}

/// Une coupure provoquée par l'essai : tant qu'elle dure, rien ne part et rien n'arrive.
#[derive(Debug)]
pub(crate) struct Coupable<T> {
    pub(crate) lien: T,
    pub(crate) coupe: Rc<Cell<bool>>,
}

impl<T: Transport> Transport for Coupable<T> {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        if self.coupe.get() {
            return Ok(());
        }
        self.lien.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        while let Some(recu) = self.lien.poll_recv() {
            if !self.coupe.get() {
                return Some(recu);
            }
        }
        None
    }
}
