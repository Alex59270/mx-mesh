//! Compteurs de la simulation : lecture de ceux du moteur par nœud, et issues d'envoi que seul
//! le transport simulé connaît, cumulées par lien et par sens.
//!
//! Les cumuls vivent dans le fil, qui survit à une coupure : ils ne sont pas relus dans la trace.
//! Une trame remise par [`Simulation::inject`] ou émise sur un lien inconnu du moteur n'a pas de
//! fil : elle n'est pas comptée.

use mx_metrics::{wide, Energy, Snapshot};

use crate::{SimEngine, SimLinkId, Simulation};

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

    pub(crate) fn remove(&mut self, len: usize) {
        self.frames = self.frames.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(wide(len));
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
    /// Acceptées par la liaison, livrées ou non. Sur un canal partagé, celles qui attendent
    /// leur tour en font partie ; une perte du canal ne les passe dans `lost` qu'à leur émission,
    /// ou, sur un canal radio, à la dernière répétition qui les manque.
    pub queued: Flow,
    pub delivered: Flow,
    /// Perdues par le canal.
    pub lost: Flow,
    /// Refusées par la file de service de la liaison.
    pub dropped: Flow,
    /// Arrivées sur un nœud en veille.
    pub lost_asleep: Flow,
    /// En vol, ou en attente d'un canal, au moment d'une coupure du lien.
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
        on_engine!(&self.inner, engine => engine.metrics())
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
    use mx_core::{EntityName, Millis, Priority, UnixMillis};
    use mx_ports::{Frame, LocalWrite};
    use mx_transport_sim::{LinkParams, LinkProfile, Permille};
    use proptest::prelude::*;
    use std::num::NonZeroU64;

    use super::*;
    use crate::clock::NodeClock;
    use crate::{SimulationSetup, START};

    fn params(loss: u16) -> LinkParams {
        LinkParams {
            latency: Millis(5),
            loss: Permille::try_from(loss).expect("au plus 1000"),
        }
    }

    fn obs(payload: u8) -> LocalWrite {
        LocalWrite {
            entity: format!("/t1/c42/obs/track/7f{payload:02x}")
                .parse::<EntityName>()
                .expect("nom"),
            priority: Priority::Routine,
            payload: vec![payload; 32],
        }
    }

    fn settled(counts: &WireCounts) -> Flow {
        [
            counts.delivered,
            counts.lost,
            counts.dropped,
            counts.lost_asleep,
            counts.discarded,
            counts.refused_cut,
        ]
        .into_iter()
        .fold(Flow::default(), Flow::sum)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(30))]

        #[test]
        fn the_identity_holds_against_the_frames_really_waiting_in_the_links(
            seed in 0u64..1_000_000,
            loss in 0u16..600,
            sleep in (1u64..60, 1u64..80),
            shared in any::<bool>(),
            steps in proptest::collection::vec((0u8..4, 0usize..2, 1u64..30), 1..14),
        ) {
            let clock = NodeClock::identity()
                .with_sleep(
                    UnixMillis(START.0 + sleep.0),
                    UnixMillis(START.0 + sleep.0 + sleep.1),
                )
                .expect("veille");
            let setup = SimulationSetup::new(seed, 2, 1)
                .with_fail_closed(false)
                .with_node_clock(1, clock);
            let mut sim = Simulation::from_setup(setup).expect("simulation");
            let channel = sim.add_channel();
            let profile = || LinkProfile::default().rate_bps(NonZeroU64::new(80_000).expect("non nul"));
            let ids = [params(loss), params(0)].map(|link| {
                if shared {
                    sim.connect_on_channel(channel, 0, 1, link, profile(), profile())
                } else {
                    sim.connect(0, 1, link)
                }
                .expect("lien")
            });
            let mut payload = 0u8;
            for (op, which, wait) in steps {
                let id = ids[which];
                match op {
                    0 | 1 => {
                        payload = payload.wrapping_add(1);
                        let _ = sim.write(which, obs(payload));
                    }
                    2 => {
                        let _ = sim.disconnect_link(id);
                    }
                    _ => {
                        let _ = sim.reconnect_link_with_profiles(
                            id,
                            params(loss),
                            profile(),
                            profile(),
                        );
                    }
                }
                sim.run_until(UnixMillis(sim.now().0 + wait)).expect("exécution");
            }
            for wire in &sim.wires {
                let waiting = wire.link.as_ref().map_or(0, |link| link.pending());
                prop_assert_eq!(wire.counts.in_flight().frames, wide(waiting));
                prop_assert_eq!(
                    wire.counts.emitted.bytes,
                    settled(&wire.counts).bytes.saturating_add(wire.counts.in_flight().bytes)
                );
                prop_assert_eq!(
                    wire.counts.emitted.frames,
                    settled(&wire.counts).frames.saturating_add(wire.counts.in_flight().frames)
                );
            }
            sim.run_until_idle().expect("tout arrive");
            for wire in &sim.wires {
                prop_assert_eq!(wire.counts.in_flight(), Flow::default());
                prop_assert_eq!(wire.counts.emitted.bytes, settled(&wire.counts).bytes);
                prop_assert_eq!(wire.counts.emitted.frames, settled(&wire.counts).frames);
            }
            for node in 0..2 {
                let engine = sim.metrics(node).expect("nœud").node().clone();
                let counted = sim.node_counts(node).expect("nœud");
                prop_assert_eq!(counted.emitted.frames, engine.frames());
                let engine_bytes: u64 = mx_metrics::Category::ALL
                    .iter()
                    .map(|category| engine.bytes(*category))
                    .sum();
                prop_assert_eq!(counted.emitted.bytes, engine_bytes);
            }
        }
    }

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
