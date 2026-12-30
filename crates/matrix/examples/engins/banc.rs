//! La flotte en temps simulé : les mêmes nœuds et les mêmes liens chiffrés, sur un fil à débit
//! et latence fixés.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use matrix::HostTime;
use mx_crypto_link::XChaChaPskLink;

use crate::noeud::{Noeud, Position, Trace};
use crate::reseau::{Coupable, Flotte, Liens, Resultat};

pub(crate) const DEPART: u64 = 1_800_000_000_000;
const PAS_MS: u64 = 20;
/// Positions à 10 Hz.
pub(crate) const PERIODE_MS: u64 = 100;
/// En-têtes IPv4 et UDP comptés sur le fil.
const EN_TETES: u64 = 28;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Fil {
    pub(crate) bits_par_seconde: u64,
    pub(crate) latence_ms: u64,
}

pub(crate) const SANS_LIMITE: Fil = Fil {
    bits_par_seconde: u64::MAX,
    latence_ms: 0,
};

/// Un sens d'un lien : les trames y font la queue et sortent au débit du fil.
#[derive(Debug, Default)]
struct Sens {
    libre_us: u64,
    en_route: VecDeque<(u64, Vec<u8>)>,
    /// Octets mis sur le fil, en-têtes comptés.
    octets: u64,
}

#[derive(Debug)]
pub(crate) struct Bout {
    fil: Fil,
    horloge_us: Rc<Cell<u64>>,
    voisin: NodeId,
    emission: Rc<RefCell<Sens>>,
    reception: Rc<RefCell<Sens>>,
}

impl Transport for Bout {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let bits = (frame.bytes.len() as u64 + EN_TETES) * 8;
        let mut sens = self.emission.borrow_mut();
        let debut = sens.libre_us.max(self.horloge_us.get());
        sens.libre_us = debut + bits.saturating_mul(1_000_000) / self.fil.bits_par_seconde;
        let arrivee = sens.libre_us + self.fil.latence_ms * 1_000;
        sens.octets += bits / 8;
        sens.en_route.push_back((arrivee, frame.bytes));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let mut sens = self.reception.borrow_mut();
        if sens.en_route.front()?.0 > self.horloge_us.get() {
            return None;
        }
        let (_, bytes) = sens.en_route.pop_front()?;
        Some((self.voisin, Frame { bytes }))
    }
}

pub(crate) type Lien = Coupable<XChaChaPskLink<Bout>>;
pub(crate) type NoeudSimule = Noeud<Liens<Lien>>;

pub(crate) struct Banc {
    pub(crate) flotte: Flotte,
    dir: PathBuf,
    horloge_us: Rc<Cell<u64>>,
    pub(crate) coupe: Rc<Cell<bool>>,
    /// Sens engin vers poste et poste vers engin, par engin.
    fils: [[Rc<RefCell<Sens>>; 2]; 2],
    fil: Fil,
    trace: Trace,
    pub(crate) engins: [Option<NoeudSimule>; 2],
    pub(crate) poste: Option<NoeudSimule>,
    /// Millisecondes écoulées depuis [`DEPART`].
    pub(crate) ms: u64,
    /// Les engins mesurent et écrivent leur position.
    pub(crate) mesures: bool,
}

impl Drop for Banc {
    fn drop(&mut self) {
        self.engins = [None, None];
        self.poste = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Banc {
    pub(crate) fn new(nom: &str, fil: Fil, trace: Trace) -> Resultat<Self> {
        let dir = std::env::temp_dir().join(format!("mx-engins-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let flotte = Flotte::provisionner(&dir, DEPART)?;
        let mut banc = Self {
            flotte,
            dir,
            horloge_us: Rc::default(),
            coupe: Rc::default(),
            fils: Default::default(),
            fil,
            trace,
            engins: [None, None],
            poste: None,
            ms: 0,
            mesures: true,
        };
        banc.engins = [Some(banc.engin(0)?), Some(banc.engin(1)?)];
        let liens = (0..2)
            .map(|i| {
                let engin = banc.flotte.engins[i].id;
                let lien = banc.lien(i, banc.flotte.poste.id, engin, 1)?;
                Ok((engin, lien))
            })
            .collect::<Resultat<Vec<_>>>()?;
        banc.poste = Some(banc.noeud(&banc.flotte.poste, Liens::new(liens))?);
        Ok(banc)
    }

    fn lien(&self, engin: usize, local: NodeId, voisin: NodeId, cote: usize) -> Resultat<Lien> {
        let bout = Bout {
            fil: self.fil,
            horloge_us: self.horloge_us.clone(),
            voisin,
            emission: self.fils[engin][cote].clone(),
            reception: self.fils[engin][1 - cote].clone(),
        };
        Ok(Coupable {
            lien: self.flotte.chiffrer(engin, local, voisin, bout)?,
            coupe: self.coupe.clone(),
        })
    }

    fn noeud(&self, moi: &crate::reseau::Identite, liens: Liens<Lien>) -> Resultat<NoeudSimule> {
        let voisins = liens.voisins();
        Noeud::assembler(&self.flotte, moi, liens, &voisins, self.trace)
    }

    /// Assemble l'engin `i`, sur son journal s'il en a déjà un.
    pub(crate) fn engin(&self, i: usize) -> Resultat<NoeudSimule> {
        let (moi, poste) = (&self.flotte.engins[i], self.flotte.poste.id);
        let lien = self.lien(i, moi.id, poste, 0)?;
        self.noeud(moi, Liens::new(vec![(poste, lien)]))
    }

    pub(crate) fn heure(&self) -> u64 {
        DEPART + self.ms
    }

    pub(crate) fn avancer(&mut self, duree_ms: u64) -> Resultat<()> {
        for _ in 0..duree_ms / PAS_MS {
            self.ms += PAS_MS;
            self.horloge_us.set(self.ms * 1_000);
            let t = self.heure();
            let maintenant = self.maintenant();
            if self.mesures && self.ms.is_multiple_of(PERIODE_MS) {
                for engin in self.engins.iter_mut().flatten() {
                    engin.position(Position { t, lat: 1, lon: 2 })?;
                }
            }
            for noeud in self.engins.iter_mut().flatten().chain(&mut self.poste) {
                noeud.pas(maintenant)?;
            }
        }
        Ok(())
    }

    /// Ce que l'hôte fait quand il constate le retour : le dire à chaque nœud.
    pub(crate) fn retour(&mut self) -> Resultat<()> {
        self.coupe.set(false);
        let poste = self.flotte.poste.id;
        for (i, engin) in self.engins.iter_mut().enumerate() {
            if let Some(engin) = engin {
                engin.lien_revenu(poste)?;
            }
            if let Some(p) = &mut self.poste {
                p.lien_revenu(self.flotte.engins[i].id)?;
            }
        }
        Ok(())
    }

    fn maintenant(&self) -> HostTime {
        HostTime::new(UnixMillis(self.heure()), Millis(self.ms))
    }

    /// Arrêt propre de l'engin `i`.
    pub(crate) fn eteindre(&mut self, i: usize) -> Resultat<()> {
        let maintenant = self.maintenant();
        if let Some(mut engin) = self.engins[i].take() {
            engin.arreter(maintenant)?;
        }
        Ok(())
    }

    /// Octets mis sur les fils depuis le départ : vers le poste, puis depuis le poste.
    pub(crate) fn octets(&self) -> [u64; 2] {
        [0, 1].map(|sens| {
            self.fils
                .iter()
                .map(|lien| lien[sens].borrow().octets)
                .sum()
        })
    }

    pub(crate) fn poste(&self) -> &NoeudSimule {
        self.poste.as_ref().expect("poste")
    }

    pub(crate) fn engin_mut(&mut self, i: usize) -> &mut NoeudSimule {
        self.engins[i].as_mut().expect("engin")
    }
}
