//! L'application embarquée sur `matrix::Node` : ce qu'un engin écrit, ce que chacun lit.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use matrix::mx_core::{NodeId, Priority, PublicKey};
use matrix::ports::{Adapter, EntityUpdate, LocalWrite, Transport};
use matrix::{HostTime, LinkKind, Node, NodeBuilder, NodeConfig, Notice};
use mx_store_redb::RedbStore;

use crate::reseau::{Flotte, Identite, Resultat, FRAME_BYTES, THEATRE};

/// Une position : 16 octets sur le fil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Position {
    /// Millisecondes Unix de la mesure.
    pub(crate) t: u64,
    pub(crate) lat: i32,
    pub(crate) lon: i32,
}

impl Position {
    const BYTES: usize = 16;

    fn encoder(self, sortie: &mut Vec<u8>) {
        sortie.extend(self.t.to_be_bytes());
        sortie.extend(self.lat.to_be_bytes());
        sortie.extend(self.lon.to_be_bytes());
    }

    fn decoder(octets: &[u8]) -> Option<Self> {
        let (t, reste) = octets.split_first_chunk()?;
        let (lat, reste) = reste.split_first_chunk()?;
        let (lon, _) = reste.split_first_chunk()?;
        Some(Self {
            t: u64::from_be_bytes(*t),
            lat: i32::from_be_bytes(*lat),
            lon: i32::from_be_bytes(*lon),
        })
    }
}

/// Découpage de la trace. Les noms des segments tournent : `anneau` segments au plus par engin.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Trace {
    pub(crate) positions_par_segment: usize,
    pub(crate) anneau: u64,
}

/// Ce que le nœud a appris par les publications, les siennes comprises.
#[derive(Debug, Default)]
pub(crate) struct Vue {
    ecritures: VecDeque<LocalWrite>,
    /// Dernière position connue de chaque engin.
    pub(crate) positions: BTreeMap<String, Position>,
    /// Alertes reçues : « engin-date ».
    pub(crate) alertes: BTreeSet<String>,
    /// Positions rendues par les segments : engin et date.
    pub(crate) trace: BTreeSet<(String, u64)>,
    /// Ce nœud, et le numéro qui suit le plus haut de ses segments publiés.
    nom: &'static str,
    suivant: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Hote(Rc<RefCell<Vue>>);

impl Adapter for Hote {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.borrow_mut().ecritures.pop_front()
    }

    fn publish(&mut self, maj: EntityUpdate) {
        let mut vue = self.0.borrow_mut();
        let mut segments = maj.entity.as_str().split('/').skip(4);
        let (genre, qui) = (segments.next(), segments.next().unwrap_or_default());
        match genre {
            Some("pos") => {
                if let Some(position) = Position::decoder(&maj.value) {
                    vue.positions.insert(qui.to_owned(), position);
                }
            }
            Some("alert") => {
                vue.alertes.insert(qui.to_owned());
            }
            Some("trace") => {
                let engin = qui.split('-').next().unwrap_or_default();
                let Some((numero, positions)) = maj.value.split_first_chunk() else {
                    return;
                };
                // Après un redémarrage, le premier pas republie le journal : la suite des
                // numéros en sort, sans compteur à garder à part.
                if engin == vue.nom {
                    vue.suivant = vue.suivant.max(u64::from_be_bytes(*numero) + 1);
                }
                for position in positions.as_chunks::<{ Position::BYTES }>().0 {
                    if let Some(position) = Position::decoder(position) {
                        vue.trace.insert((engin.to_owned(), position.t));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Un nœud de la flotte, engin ou poste.
#[derive(Debug)]
pub(crate) struct Noeud<T> {
    node: Node<Hote, T, RedbStore>,
    hote: Hote,
    nom: &'static str,
    trace: Trace,
    /// Positions du segment en cours, pas encore écrites.
    segment: Vec<Position>,
    /// Numéro du prochain segment.
    numero: u64,
    /// Écritures refusées : l'exemple n'en attend aucune.
    pub(crate) refus: usize,
}

impl<T: Transport> Noeud<T> {
    pub(crate) fn assembler(
        flotte: &Flotte,
        moi: &Identite,
        transport: T,
        voisins: &[NodeId],
        trace: Trace,
    ) -> Resultat<Self> {
        let config = NodeConfig::from_toml(&format!(
            "[node]\nidentity = {:?}\n[transport]\nframe_bytes = {FRAME_BYTES}\n",
            moi.cle
        ))?;
        // Sur disque, une alerte `Flash` est validée à la fin du pas, les autres `obs` en 30 s au
        // plus.
        let journal = RedbStore::open(&moi.journal, THEATRE, PublicKey(moi.id.0))?;
        let hote = Hote::default();
        hote.0.borrow_mut().nom = moi.nom;
        let mut builder = NodeBuilder::new(config)
            .adapter(hote.clone())
            .transport(transport)
            .registry(flotte.registre.clone())
            .store(journal);
        for voisin in voisins {
            builder = builder.neighbor_over(*voisin, LinkKind::Ip);
        }
        Ok(Self {
            node: builder.build()?,
            hote,
            nom: moi.nom,
            trace,
            segment: Vec::new(),
            numero: 0,
            refus: 0,
        })
    }

    pub(crate) fn nom(&self) -> &'static str {
        self.nom
    }

    pub(crate) fn vue(&self) -> Ref<'_, Vue> {
        self.hote.0.borrow()
    }

    fn ecrire(&mut self, nom: &str, priorite: Priority, contenu: Vec<u8>) -> Resultat<()> {
        self.hote.0.borrow_mut().ecritures.push_back(LocalWrite {
            entity: nom.parse()?,
            priority: priorite,
            payload: contenu,
        });
        Ok(())
    }

    /// Une mesure de position : la valeur courante, et sa place dans le segment en cours.
    pub(crate) fn position(&mut self, position: Position) -> Resultat<()> {
        let mut octets = Vec::with_capacity(Position::BYTES);
        position.encoder(&mut octets);
        let nom = format!("/t1/c42/obs/pos/{}", self.nom);
        self.ecrire(&nom, Priority::Routine, octets)?;
        self.segment.push(position);
        if self.segment.len() >= self.trace.positions_par_segment {
            self.clore_segment()?;
        }
        Ok(())
    }

    /// Écrit le segment en cours sous le nom suivant de l'anneau.
    fn clore_segment(&mut self) -> Resultat<()> {
        if self.segment.is_empty() {
            return Ok(());
        }
        let numero = self.numero.max(self.vue().suivant);
        let mut octets = numero.to_be_bytes().to_vec();
        for position in self.segment.drain(..) {
            position.encoder(&mut octets);
        }
        self.numero = numero + 1;
        // Un nom réutilisé remplace l'ancien segment : le journal cesse de grandir (L-35).
        let place = numero % self.trace.anneau;
        let nom = format!("/t1/c42/obs/trace/{}-{place}", self.nom);
        self.ecrire(&nom, Priority::Routine, octets)
    }

    /// Arrêt propre : le segment en cours est écrit, puis le journal validé.
    pub(crate) fn arreter(&mut self, maintenant: HostTime) -> Resultat<()> {
        self.clore_segment()?;
        self.node.shutdown(maintenant)?;
        Ok(())
    }

    pub(crate) fn alerte(&mut self, t: u64, texte: &str) -> Resultat<()> {
        // Un nom par alerte : sous un même nom, une `obs` remplacerait la précédente.
        let nom = format!("/t1/c42/obs/alert/{}-{t}", self.nom);
        self.ecrire(&nom, Priority::Flash, texte.as_bytes().to_vec())
    }

    pub(crate) fn pas(&mut self, maintenant: HostTime) -> Resultat<()> {
        for avis in self.node.step(maintenant)? {
            if matches!(avis, Notice::WriteRejected { .. }) {
                eprintln!("{} : {avis:?}", self.nom);
                self.refus += 1;
            }
        }
        Ok(())
    }

    /// À appeler quand l'hôte constate que `voisin` est de nouveau joignable.
    pub(crate) fn lien_revenu(&mut self, voisin: NodeId) -> Resultat<()> {
        Ok(self.node.link_restored(voisin)?)
    }
}
