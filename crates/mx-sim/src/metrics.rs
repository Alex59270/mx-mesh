//! Compteurs de la simulation : lecture de ceux du moteur par nœud, et issues d'envoi que seul
//! le transport simulé connaît, cumulées par lien et par sens.
//!
//! Les cumuls vivent dans le fil, qui survit à une coupure : ils ne sont pas relus dans la trace.
//! Une trame remise par [`Simulation::inject`] ou émise sur un lien inconnu du moteur n'a pas de
//! fil : elle n'est pas comptée.

use mx_metrics::{wide, Energy, Snapshot};

use crate::{EngineKind, SimEngine, SimLinkId, Simulation};

/// Trames et octets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Flow {
    pub frames: u64,
    pub bytes: u64,
}

impl Flow {
    pub(crate) fn add(&mut self, len: usize) {
        self.frames = self.frames.saturating_add(1);
        self.bytes = self.bytes.saturating_add(wide(len));
    }

    fn sum(self, other: Self) -> Self {
        Self {
            frames: self.frames.saturating_add(other.frames),
            bytes: self.bytes.saturating_add(other.bytes),
        }
    }

    fn minus(self, other: Self) -> Self {
        Self {
            frames: self.frames.saturating_sub(other.frames),
            bytes: self.bytes.saturating_sub(other.bytes),
        }
    }
}

/// Sens d'un lien : `Forward` va de `a` vers `b` dans l'appel à [`Simulation::connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Forward,
    Backward,
}

/// Sort de chaque trame que le moteur a émise sur un fil. Les issues sont disjointes : la
/// somme de `delivered`, `lost`, `dropped`, `lost_asleep`, `discarded`, `refused_cut` et
/// [`WireCounts::in_flight`] vaut `emitted`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct WireCounts {
    /// Trames que le moteur a remises au fil, quelle qu'en soit l'issue.
    pub emitted: Flow,
    /// Acceptées par la liaison, livrées ou non.
    pub queued: Flow,
    pub delivered: Flow,
    /// Perdues par le canal.
    pub lost: Flow,
    /// Refusées par la file de service de la liaison.
    pub dropped: Flow,
    /// Arrivées sur un nœud en veille.
    pub lost_asleep: Flow,
    /// En vol au moment d'une coupure du lien.
    pub discarded: Flow,
    /// Émises alors que le lien était déjà coupé.
    pub refused_cut: Flow,
}

impl WireCounts {
    /// Acceptées par la liaison, ni livrées, ni perdues à l'arrivée, ni écartées.
    #[must_use]
    pub fn in_flight(&self) -> Flow {
        self.queued
            .minus(self.delivered)
            .minus(self.lost_asleep)
            .minus(self.discarded)
    }

    fn sum(self, other: Self) -> Self {
        Self {
            emitted: self.emitted.sum(other.emitted),
            queued: self.queued.sum(other.queued),
            delivered: self.delivered.sum(other.delivered),
            lost: self.lost.sum(other.lost),
            dropped: self.dropped.sum(other.dropped),
            lost_asleep: self.lost_asleep.sum(other.lost_asleep),
            discarded: self.discarded.sum(other.discarded),
            refused_cut: self.refused_cut.sum(other.refused_cut),
        }
    }
}

impl SimEngine {
    /// Instantané des compteurs du moteur.
    #[must_use]
    pub fn metrics(&self) -> Snapshot {
        match &self.inner {
            EngineKind::AllowAll(engine) => engine.metrics(),
            EngineKind::Registry(engine) => engine.metrics(),
        }
    }
}

impl Simulation {
    /// Instantané des compteurs du moteur de `node`, `None` si le nœud n'existe pas.
    #[must_use]
    pub fn metrics(&self, node: usize) -> Option<Snapshot> {
        self.engine(node).map(SimEngine::metrics)
    }

    /// Les quatre compteurs énergie du moteur de `node`.
    #[must_use]
    pub fn energy(&self, node: usize) -> Option<Energy> {
        self.metrics(node).map(|snapshot| snapshot.energy())
    }

    /// Cumul d'un lien dans un sens, y compris après coupure ; `None` si le lien est inconnu.
    #[must_use]
    pub fn link_counts(&self, id: SimLinkId, direction: Direction) -> Option<WireCounts> {
        let pair = self.pairs.get(id.0)?;
        let wire = match direction {
            Direction::Forward => pair.wire_a,
            Direction::Backward => pair.wire_b,
        };
        self.wires.get(wire).map(|wire| wire.counts)
    }

    /// Somme des fils dont `node` est l'émetteur ; `None` si le nœud n'existe pas.
    #[must_use]
    pub fn node_counts(&self, node: usize) -> Option<WireCounts> {
        if node >= self.nodes.len() {
            return None;
        }
        Some(
            self.wires
                .iter()
                .filter(|wire| wire.from_node == node)
                .fold(WireCounts::default(), |total, wire| total.sum(wire.counts)),
        )
    }

    pub(crate) fn count(
        &mut self,
        wire: usize,
        pick: fn(&mut WireCounts) -> &mut Flow,
        len: usize,
    ) {
        if let Some(wire) = self.wires.get_mut(wire) {
            pick(&mut wire.counts).add(len);
        }
    }
}

#[cfg(test)]
mod tests {
    use mx_core::Millis;
    use mx_ports::Frame;
    use mx_transport_sim::{LinkParams, Permille};

    use super::*;

    #[test]
    fn a_frame_emitted_onto_a_cut_link_is_counted_apart() {
        let mut sim = Simulation::new(1, 2).expect("simulation");
        let params = LinkParams {
            latency: Millis(5),
            loss: Permille::try_from(0).expect("au plus 1000"),
        };
        let id = sim.connect(0, 1, params).expect("lien");
        sim.disconnect_link(id).expect("coupure");
        let before = sim.link_counts(id, Direction::Forward).expect("lien");
        let link = sim.link_of(id, 0).expect("lien");
        for _ in 0..2 {
            let frame = Frame {
                bytes: vec![0xEE; 7],
            };
            sim.send(0, link, frame).expect("envoi");
        }
        let after = sim.link_counts(id, Direction::Forward).expect("lien");
        assert_eq!(after.refused_cut.frames - before.refused_cut.frames, 2);
        assert_eq!(after.refused_cut.bytes - before.refused_cut.bytes, 14);
        assert_eq!(after.emitted.frames - before.emitted.frames, 2);
        assert_eq!(after.emitted.bytes - before.emitted.bytes, 14);
        assert_eq!(after.queued, before.queued);
        assert_eq!(after.lost, before.lost);
        assert_eq!(after.in_flight().frames, 0);
    }
}
