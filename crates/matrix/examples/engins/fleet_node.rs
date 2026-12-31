//! L'application embarquée sur `matrix::Node` : ce qu'un engin écrit, ce que chacun lit.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;

use matrix::mx_core::{NodeId, Priority, PublicKey};
use matrix::ports::{Adapter, EntityUpdate, LocalWrite, Transport};
use matrix::{HostTime, LinkKind, Node, NodeBuilder, NodeConfig, Notice};
use mx_store_redb::RedbStore;

use crate::network::{random, AppResult, Fleet, Identity, FRAME_BYTES, THEATRE};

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

    fn encode(self, out: &mut Vec<u8>) {
        out.extend(self.t.to_be_bytes());
        out.extend(self.lat.to_be_bytes());
        out.extend(self.lon.to_be_bytes());
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (t, rest) = bytes.split_first_chunk()?;
        let (lat, rest) = rest.split_first_chunk()?;
        let (lon, _) = rest.split_first_chunk()?;
        Some(Self {
            t: u64::from_be_bytes(*t),
            lat: i32::from_be_bytes(*lat),
            lon: i32::from_be_bytes(*lon),
        })
    }
}

/// Découpage de la trace. Les noms des segments tournent : `ring` segments au plus par engin.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Trace {
    pub(crate) positions_per_segment: usize,
    pub(crate) ring: u64,
}

/// Ce que le nœud a appris par les publications, les siennes comprises.
#[derive(Debug, Default)]
pub(crate) struct View {
    writes: VecDeque<LocalWrite>,
    /// Dernière position connue de chaque engin.
    pub(crate) positions: BTreeMap<String, Position>,
    /// Alertes reçues : « engin-aléa ».
    pub(crate) alerts: BTreeSet<String>,
    /// Positions rendues par les segments : engin et date.
    pub(crate) trace: BTreeSet<(String, u64)>,
    /// Ce nœud, et le numéro qui suit le plus haut de ses segments publiés.
    name: &'static str,
    next: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Host(Rc<RefCell<View>>);

impl Adapter for Host {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.borrow_mut().writes.pop_front()
    }

    fn publish(&mut self, update: EntityUpdate) {
        let mut view = self.0.borrow_mut();
        let mut segments = update.entity.as_str().split('/').skip(4);
        let (kind, who) = (segments.next(), segments.next().unwrap_or_default());
        match kind {
            Some("pos") => {
                if let Some(position) = Position::decode(&update.value) {
                    view.positions.insert(who.to_owned(), position);
                }
            }
            Some("alert") => {
                view.alerts.insert(who.to_owned());
            }
            Some("trace") => {
                let vehicle = who.split('-').next().unwrap_or_default();
                let Some((number, positions)) = update.value.split_first_chunk() else {
                    return;
                };
                // Après un redémarrage, le premier pas republie le journal : la suite des
                // numéros en sort, sans compteur à garder à part.
                if vehicle == view.name {
                    view.next = view.next.max(u64::from_be_bytes(*number) + 1);
                }
                for position in positions.as_chunks::<{ Position::BYTES }>().0 {
                    if let Some(position) = Position::decode(position) {
                        view.trace.insert((vehicle.to_owned(), position.t));
                    }
                }
            }
            _ => {}
        }
    }
}

/// Un nœud de la flotte, engin ou poste.
#[derive(Debug)]
pub(crate) struct FleetNode<T> {
    node: Node<Host, T, RedbStore>,
    host: Host,
    name: &'static str,
    trace: Trace,
    /// Positions du segment en cours, pas encore écrites.
    segment: Vec<Position>,
    /// Numéro du prochain segment.
    number: u64,
    /// Écritures refusées : l'exemple n'en attend aucune.
    pub(crate) rejected: usize,
}

impl<T: Transport> FleetNode<T> {
    pub(crate) fn assemble(
        fleet: &Fleet,
        me: &Identity,
        transport: T,
        neighbors: &[NodeId],
        trace: Trace,
    ) -> AppResult<Self> {
        let config = NodeConfig::from_toml(&format!(
            "[node]\nidentity = {:?}\n[transport]\nframe_bytes = {FRAME_BYTES}\n",
            me.key
        ))?;
        // Sur disque, une alerte `Flash` est validée à la fin du pas, les autres `obs` en 30 s au
        // plus.
        let journal = RedbStore::open(&me.journal, THEATRE, PublicKey(me.id.0))?;
        let host = Host::default();
        host.0.borrow_mut().name = me.name;
        let mut builder = NodeBuilder::new(config)
            .adapter(host.clone())
            .transport(transport)
            .registry(fleet.registry.clone())
            .store(journal);
        for neighbor in neighbors {
            builder = builder.neighbor_over(*neighbor, LinkKind::Ip);
        }
        Ok(Self {
            node: builder.build()?,
            host,
            name: me.name,
            trace,
            segment: Vec::new(),
            number: 0,
            rejected: 0,
        })
    }

    pub(crate) fn name(&self) -> &'static str {
        self.name
    }

    pub(crate) fn view(&self) -> Ref<'_, View> {
        self.host.0.borrow()
    }

    fn write(&mut self, name: &str, priority: Priority, payload: Vec<u8>) -> AppResult<()> {
        self.host.0.borrow_mut().writes.push_back(LocalWrite {
            entity: name.parse()?,
            priority,
            payload,
        });
        Ok(())
    }

    /// Une mesure de position : la valeur courante, et sa place dans le segment en cours.
    pub(crate) fn position(&mut self, position: Position) -> AppResult<()> {
        let mut bytes = Vec::with_capacity(Position::BYTES);
        position.encode(&mut bytes);
        let name = format!("/t1/c42/obs/pos/{}", self.name);
        self.write(&name, Priority::Routine, bytes)?;
        self.segment.push(position);
        if self.segment.len() >= self.trace.positions_per_segment {
            self.close_segment()?;
        }
        Ok(())
    }

    /// Écrit le segment en cours sous le nom suivant de l'anneau.
    fn close_segment(&mut self) -> AppResult<()> {
        if self.segment.is_empty() {
            return Ok(());
        }
        let number = self.number.max(self.view().next);
        let mut bytes = number.to_be_bytes().to_vec();
        for position in self.segment.drain(..) {
            position.encode(&mut bytes);
        }
        self.number = number + 1;
        // Un nom réutilisé remplace l'ancien segment : le journal cesse de grandir (L-35).
        let slot = number % self.trace.ring;
        let name = format!("/t1/c42/obs/trace/{}-{slot}", self.name);
        self.write(&name, Priority::Routine, bytes)
    }

    /// Arrêt propre : le segment en cours est écrit, puis le journal validé.
    pub(crate) fn stop(&mut self, now: HostTime) -> AppResult<()> {
        self.close_segment()?;
        self.node.shutdown(now)?;
        Ok(())
    }

    /// Lève une alerte et rend le nom sous lequel le poste la recevra.
    pub(crate) fn alert(&mut self, text: &str) -> AppResult<String> {
        // Un nom par alerte : sous un même nom, une `obs` remplacerait la précédente. Il est tiré au
        // hasard : une date se partage et peut reculer, et un numéro relu dans les publications
        // manque tant que le premier pas n'a pas eu lieu. Un nom n'a que 40 octets : pas les deux.
        let alert = format!("{}-{:016x}", self.name, u64::from_be_bytes(random()?));
        let name = format!("/t1/c42/obs/alert/{alert}");
        self.write(&name, Priority::Flash, text.as_bytes().to_vec())?;
        Ok(alert)
    }

    pub(crate) fn step(&mut self, now: HostTime) -> AppResult<()> {
        for notice in self.node.step(now)? {
            if matches!(notice, Notice::WriteRejected { .. }) {
                eprintln!("{} : {notice:?}", self.name);
                self.rejected += 1;
            }
        }
        Ok(())
    }

    /// À appeler quand l'hôte constate que `neighbor` est de nouveau joignable.
    pub(crate) fn link_restored(&mut self, neighbor: NodeId) -> AppResult<()> {
        Ok(self.node.link_restored(neighbor)?)
    }
}
