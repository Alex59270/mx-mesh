//! Sonde d'égalité des journaux des nœuds d'une simulation.

use mx_core::{Hlc, Priority, PublicKey};
use mx_engine::EngineError;
use mx_ports::{Store, StoreError, SyncDigest, SyncKey, SyncRange};
use mx_store_mem::MemStore;

use crate::{SimError, Simulation};

#[derive(Debug, Default)]
pub(crate) struct JournalProbe {
    /// Révisions des nœuds à la dernière comparaison, et son verdict. La sonde ne sert donc
    /// qu'une simulation.
    last: Option<(Vec<u64>, bool)>,
    /// Journaux dont les clés ont été copiées.
    #[cfg(test)]
    copies: usize,
}

impl JournalProbe {
    /// `true` si les journaux de tous les nœuds contiennent les mêmes opérations.
    pub(crate) fn identical(&mut self, sim: &Simulation) -> Result<bool, SimError> {
        let revisions: Vec<u64> = sim.nodes.iter().map(|node| node.revision).collect();
        if let Some((seen, verdict)) = &self.last {
            if *seen == revisions {
                return Ok(*verdict);
            }
        }
        let verdict = self.compare(sim)?;
        self.last = Some((revisions, verdict));
        Ok(verdict)
    }

    fn compare(&mut self, sim: &Simulation) -> Result<bool, SimError> {
        let digests = digests(store(sim, 0)?)?;
        for node in 1..sim.nodes.len() {
            if self::digests(store(sim, node)?)? != digests {
                return Ok(false);
            }
        }
        let first = self.keys(sim, 0)?;
        for node in 1..sim.nodes.len() {
            if self.keys(sim, node)? != first {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn keys(&mut self, sim: &Simulation, node: usize) -> Result<Vec<SyncKey>, SimError> {
        #[cfg(test)]
        {
            self.copies += 1;
        }
        journal(sim, node)
    }
}

/// Comme [`JournalProbe::identical`], entre les seuls nœuds `witnesses` et sans les opérations
/// d'un auteur de `horizons` postérieures à son horizon. Tout est recopié à chaque appel.
pub(crate) fn identical_among(
    sim: &Simulation,
    witnesses: &[usize],
    horizons: &[(PublicKey, Hlc)],
) -> Result<bool, SimError> {
    let mut reference = None;
    for &node in witnesses {
        let held = store(sim, node)?;
        let mut keys = journal(sim, node)?;
        let mut failure = None;
        keys.retain(|key| match held.get(&key.id) {
            Ok(op) => !op.is_some_and(|op| {
                horizons
                    .iter()
                    .any(|&(author, horizon)| op.op().author() == author && key.hlc > horizon)
            }),
            Err(error) => {
                failure = Some(error);
                true
            }
        });
        if let Some(error) = failure {
            return Err(store_error(error));
        }
        if reference.get_or_insert_with(|| keys.clone()) != &keys {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Copie des clés du journal, dans l'ordre `(hlc, id)` du `Store` : égales d'un nœud à l'autre
/// si et seulement si les journaux ont les mêmes opérations.
pub(crate) fn journal(sim: &Simulation, node: usize) -> Result<Vec<SyncKey>, SimError> {
    store(sim, node)?
        .sync_keys(None, usize::MAX)
        .map_err(store_error)
}

fn store(sim: &Simulation, node: usize) -> Result<&MemStore, SimError> {
    let engine = sim.engine(node).ok_or(SimError::NoSuchNode(node))?;
    Ok(engine.store())
}

fn store_error(error: StoreError) -> SimError {
    SimError::Engine(EngineError::Store(error))
}

/// Nombre et somme des identifiants de chaque priorité, sans copie de clé. Ils ne couvrent pas
/// les opérations de la cellule `_mx` : différents, les journaux diffèrent ; égaux, ils ne
/// prouvent rien.
fn digests(store: &MemStore) -> Result<[SyncDigest; 3], SimError> {
    let of = |priority| {
        store
            .sync_digest(SyncRange::ALL, priority)
            .map_err(store_error)
    };
    Ok([
        of(Priority::Flash)?,
        of(Priority::Immediate)?,
        of(Priority::Routine)?,
    ])
}

#[cfg(test)]
mod tests {
    use mx_core::Millis;
    use mx_crdt::Mutation;
    use mx_ports::LocalWrite;
    use mx_transport_sim::{LinkParams, Permille};
    use proptest::prelude::*;

    use super::*;
    use crate::SimulationSetup;

    fn write(sim: &mut Simulation, node: usize, value: u8) {
        let write = LocalWrite {
            entity: "/t1/c42/state/track/r1".parse().expect("nom"),
            priority: Priority::Routine,
            payload: Mutation::Set(vec![value]).encode().expect("mutation"),
        };
        sim.write(node, write).expect("écriture");
    }

    #[test]
    fn journals_of_different_sizes_differ_without_copying_any_key() {
        let mut sim = Simulation::new(1, 3).expect("simulation");
        write(&mut sim, 2, 1);
        let mut probe = JournalProbe::default();
        assert_eq!(probe.identical(&sim), Ok(false));
        assert_eq!(probe.copies, 0);
    }

    #[test]
    fn journals_left_unchanged_are_not_compared_again() {
        let sim = Simulation::new(1, 2).expect("simulation");
        let mut probe = JournalProbe::default();
        assert_eq!(probe.identical(&sim), Ok(true));
        assert_eq!(probe.identical(&sim), Ok(true));
        assert_eq!(probe.copies, 2);
    }

    #[test]
    fn a_single_node_agrees_with_itself() {
        let mut sim = Simulation::new(1, 1).expect("simulation");
        write(&mut sim, 0, 1);
        assert_eq!(JournalProbe::default().identical(&sim), Ok(true));
    }

    #[test]
    fn a_write_after_a_verdict_is_seen_by_the_next_probe() {
        let mut sim = Simulation::new(1, 2).expect("simulation");
        let mut probe = JournalProbe::default();
        assert_eq!(probe.identical(&sim), Ok(true));
        write(&mut sim, 1, 1);
        assert_eq!(probe.identical(&sim), Ok(false));
    }

    #[test]
    fn journals_of_the_same_size_and_different_content_differ() {
        let mut sim = Simulation::new(1, 2).expect("simulation");
        write(&mut sim, 0, 1);
        write(&mut sim, 1, 2);
        assert_eq!(JournalProbe::default().identical(&sim), Ok(false));
    }

    #[test]
    fn registry_journals_of_the_same_size_and_different_content_differ() {
        let mut sim = Simulation::from_setup(SimulationSetup::new(1, 4, 2)).expect("simulation");
        for (administrator, target) in [(0, 2), (1, 3)] {
            let key = sim.key(target).expect("clé");
            sim.enrol(administrator, &key).expect("enrôlement");
        }
        let mut probe = JournalProbe::default();
        assert_eq!(probe.identical(&sim), Ok(false));
    }

    #[derive(Debug, Clone)]
    enum Step {
        Write { node: usize, value: u8 },
        Enrol { target: usize },
        Connect { a: usize, b: usize },
        Disconnect { a: usize, b: usize },
        Run { ms: u64 },
    }

    fn step() -> impl Strategy<Value = Step> {
        let pair = || prop_oneof![Just((0, 1)), Just((1, 2)), Just((0, 2))];
        prop_oneof![
            (0..3_usize, any::<u8>()).prop_map(|(node, value)| Step::Write { node, value }),
            (1..3_usize).prop_map(|target| Step::Enrol { target }),
            pair().prop_map(|(a, b)| Step::Connect { a, b }),
            pair().prop_map(|(a, b)| Step::Disconnect { a, b }),
            (1..60_000_u64).prop_map(|ms| Step::Run { ms }),
        ]
    }

    /// Verdict d'avant la sonde : toutes les clés de tous les journaux.
    fn full_copies_equal(sim: &Simulation) -> bool {
        let keys = |node| {
            sim.engine(node)
                .expect("nœud")
                .store()
                .sync_keys(None, usize::MAX)
                .expect("journal")
        };
        (1..sim.nodes.len()).all(|node| keys(node) == keys(0))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(32))]

        #[test]
        fn a_probe_kept_across_steps_gives_the_verdict_of_full_copies(
            seed in any::<u64>(),
            steps in prop::collection::vec(step(), 1..40),
        ) {
            let mut sim = Simulation::with_administrator(seed, 3, 0)
                .expect("simulation")
                .with_periodic_reconciliation();
            let mut probe = JournalProbe::default();
            for step in steps {
                match step {
                    Step::Write { node, value } => write(&mut sim, node, value),
                    Step::Enrol { target } => {
                        let key = sim.key(target).expect("clé");
                        sim.enrol(0, &key).expect("enrôlement");
                    }
                    Step::Connect { a, b } => {
                        let params = LinkParams {
                            latency: Millis(20),
                            loss: Permille::try_from(100).expect("au plus 1000"),
                        };
                        sim.connect(a, b, params).expect("liaison");
                    }
                    Step::Disconnect { a, b } => {
                        // Refusé si la paire n'est pas reliée : l'étape est alors sans effet.
                        let _ = sim.disconnect(a, b);
                    }
                    Step::Run { ms } => {
                        let until = mx_core::UnixMillis(sim.now().0.saturating_add(ms));
                        sim.run_until(until).expect("exécution");
                    }
                }
                prop_assert_eq!(probe.identical(&sim), Ok(full_copies_equal(&sim)));
            }
        }
    }
}
