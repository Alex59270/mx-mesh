//! Histoires au hasard : après chaque écriture locale, le nœud cite ce que citerait un nœud qui
//! relit tout le journal.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{OpId, Operation, VerifiedOp};
use mx_engine::{
    encode_parents_request_frame, Action, EngineConfig, Event, LinkId, ParentsRequest,
};
use mx_ports::Store;
use mx_store_mem::MemStore;

use crate::cut_parents::inserted;
use crate::cut_parents::{drain, key, sent_ids, TestEngine, BASE, CAPTURED, HONEST};
use crate::cut_parents_retained::{
    at, base_registry, cited, cited_from_scratch, deliver, engine_with, refused_write, written_on,
    ENROLLED, ENTITIES, OTHER_ADMIN,
};
use crate::support::{
    acl_grant_op, enrolment_op_by, enrolment_op_with_expiry, name, revocation_op, state_at,
    stored_ops, verified, CountingStore, ADMIN_SEED,
};

/// Générateur reproductible : une graine donne toujours le même essai.
struct Rng(u64);

impl Rng {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % bound
    }

    fn index(&mut self, len: usize) -> usize {
        usize::try_from(self.below(len as u64)).expect("tient")
    }
}

/// Écritures d'autres nœuds, pas encore livrées ou déjà livrées.
#[derive(Default)]
struct Others {
    built: [Vec<OpId>; 2],
    queue: Vec<(Operation, [u8; 32])>,
    clock: u64,
}

impl Others {
    /// Ajoute une chaîne d'écritures d'une clé, posée sur une écriture récente ou quelconque.
    fn build(&mut self, rng: &mut Rng) {
        let entity = rng.index(ENTITIES.len());
        let seed = [HONEST, CAPTURED, CAPTURED, ENROLLED][rng.index(4)];
        let len = if seed != HONEST && rng.below(3) == 0 {
            1 + rng.below(16)
        } else {
            1
        };
        for _ in 0..len {
            let built = &mut self.built[entity];
            let mut on = BTreeSet::new();
            if let Some(last) = built.last() {
                if rng.below(4) == 0 {
                    on.insert(built[rng.index(built.len())]);
                } else {
                    on.insert(*last);
                }
                if rng.below(5) == 0 {
                    on.insert(built[rng.index(built.len())]);
                }
            }
            self.clock += 1;
            let value = self.clock.to_be_bytes().to_vec();
            let hlc = BASE + self.clock;
            let on = on.into_iter().collect();
            let op = state_at(seed, ENTITIES[entity], hlc, on, value);
            built.push(verified(&op, seed).id());
            self.queue.push((op, seed));
        }
    }

    /// La prochaine écriture à livrer : la plus ancienne, ou parfois une autre.
    fn next(&mut self, rng: &mut Rng) -> Option<(Operation, [u8; 32])> {
        if self.queue.is_empty() {
            return None;
        }
        let at = if rng.below(5) == 0 {
            rng.index(self.queue.len().min(8))
        } else {
            0
        };
        Some(self.queue.remove(at))
    }
}

/// Une mise à jour du registre : révocation à un horizon quelconque, ou enrôlement repris par le
/// premier administrateur.
fn registry_update(rng: &mut Rng, clock: u64, step: u64) -> (Operation, [u8; 32]) {
    let horizon = BASE + rng.below(clock + 1);
    let at = 10_000 + step;
    match rng.below(8) {
        0 => (
            revocation_op(&key(HONEST), horizon, at, Vec::new()),
            ADMIN_SEED,
        ),
        1 => (
            revocation_op(&key(OTHER_ADMIN), 0, at, Vec::new()),
            ADMIN_SEED,
        ),
        2 => (enrolment_op_by(ADMIN_SEED, &key(ENROLLED), at), ADMIN_SEED),
        3 => (acl_grant_op(&key(HONEST), "c42/state", at), ADMIN_SEED),
        4 => (
            enrolment_op_with_expiry(&key(ENROLLED), at, horizon),
            ADMIN_SEED,
        ),
        _ => (
            revocation_op(&key(CAPTURED), horizon, at, Vec::new()),
            ADMIN_SEED,
        ),
    }
}

/// Une suite au hasard d'écritures reçues, dans le désordre, d'écritures locales et de mises à
/// jour du registre. Chaque écriture locale doit citer ce que citerait un nœud qui relit tout, et,
/// sans éviction ni recalcul étalé, ne pas relire l'historique d'une entité déjà écrite depuis la
/// dernière mise à jour du registre. Les avis de blocage sont ceux d'un nœud qui relit tout. Rend
/// le nombre d'écritures locales qui n'ont pas cité les têtes, et celui des écritures annoncées.
fn run(seed: u64, config: EngineConfig) -> (usize, usize) {
    let every_history_stays =
        config.state_cache_capacity.is_none() && config.max_recalc_per_tick.is_none();
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_with(store, base_registry(), config);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut others = Others::default();
    let mut admitted = Vec::new();
    let mut read: BTreeSet<&str> = BTreeSet::new();
    let mut away_from_heads = 0;
    let mut announced = BTreeSet::new();
    for step in 0..400 {
        let mut actions = Vec::new();
        match rng.below(16) {
            0..=3 => others.build(&mut rng),
            4..=9 => {
                for _ in 0..3 {
                    if let Some((op, author)) = others.next(&mut rng) {
                        actions.extend(deliver(&mut engine, &op, author, at(step)).actions);
                    }
                }
            }
            10..=13 => {
                let which = rng.index(ENTITIES.len());
                let entity = ENTITIES[which];
                let held = stored_ops(engine.store());
                let before: BTreeSet<OpId> = held.iter().map(VerifiedOp::id).collect();
                let heads = engine.store().heads(&name(entity)).expect("têtes");
                let expected = cited_from_scratch(&held, &admitted, entity);
                reads.reset();
                let output = written_on(&mut engine, entity, at(step));
                let written = inserted(&output);
                actions.extend(output.actions);
                let history_reads = reads.totals().2;
                others.built[which].push(written);
                assert_eq!(
                    cited(&engine, written, &before),
                    expected,
                    "graine {seed}, pas {step}"
                );
                if every_history_stays && !read.insert(entity) {
                    assert_eq!(history_reads, 0, "graine {seed}, pas {step} : relu");
                }
                away_from_heads += usize::from(expected != heads);
            }
            14 if rng.below(2) == 0 => {
                let entity = ENTITIES[rng.index(ENTITIES.len())];
                refused_write(&mut engine, entity, at(step));
            }
            14 if step > 40 && rng.below(3) == 0 => {
                let (op, admin) = registry_update(&mut rng, others.clock, step);
                let output = deliver(&mut engine, &op, admin, at(step));
                inserted(&output);
                actions.extend(output.actions);
                admitted.push(verified(&op, admin));
                read.clear();
            }
            _ => {
                actions.extend(tick(&mut engine, step));
            }
        }
        let new = noticed(&actions);
        if !new.is_empty() {
            let blocked = blocked_from_scratch(&stored_ops(engine.store()), &admitted);
            for id in new {
                assert!(
                    blocked.contains(&id),
                    "graine {seed}, pas {step} : avis à tort"
                );
                assert!(
                    announced.insert(id),
                    "graine {seed}, pas {step} : avis répété"
                );
            }
        }
    }
    // Les recalculs étalés finissent.
    for step in 400..440 {
        announced.extend(noticed(&tick(&mut engine, step)));
    }
    let blocked = blocked_from_scratch(&stored_ops(engine.store()), &admitted);
    assert!(
        announced.is_superset(&blocked),
        "graine {seed} : avis manquant"
    );
    let sent = asked_for_everything(&mut engine);
    assert!(
        sent.is_disjoint(&blocked),
        "graine {seed} : bloquée envoyée"
    );
    assert!(!sent.is_empty(), "graine {seed} : rien d'envoyé");
    (away_from_heads, announced.len())
}

fn tick<S: Store>(engine: &mut TestEngine<S>, step: u64) -> Vec<Action> {
    engine
        .handle(Event::Tick { now: at(step) })
        .expect("tic")
        .actions
}

fn noticed(actions: &[Action]) -> Vec<OpId> {
    actions
        .iter()
        .filter_map(|action| match action {
            Action::WriteBlocked { op, .. } => Some(*op),
            _ => None,
        })
        .collect()
}

/// Les écritures qu'un nœud qui n'a rien retenu annonce bloquées à son démarrage.
fn blocked_from_scratch(held: &[VerifiedOp], admitted: &[VerifiedOp]) -> BTreeSet<OpId> {
    let mut store = MemStore::new();
    for op in held {
        store.insert(op.clone()).expect("insertion");
    }
    let mut registry = base_registry();
    for op in admitted {
        registry.admit(op).expect("mise à jour du registre");
    }
    let mut engine = engine_with(store, registry, EngineConfig::default());
    noticed(&tick(&mut engine, 0)).into_iter().collect()
}

/// Ouvre un lien, demande une à une toutes les écritures du journal et rend celles qui partent.
fn asked_for_everything(engine: &mut TestEngine<CountingStore>) -> BTreeSet<OpId> {
    let mut all = MemStore::new();
    let held = stored_ops(engine.store());
    for op in &held {
        all.insert(op.clone()).expect("insertion");
    }
    let link_up = Event::LinkUp {
        link: LinkId(7),
        now: at(440),
    };
    let up = engine.handle(link_up).expect("lien").actions;
    let mut sent: BTreeSet<OpId> = sent_ids(&drain(engine, up, at(440)), LinkId(7), &all)
        .into_iter()
        .collect();
    for (step, op) in (441..).zip(&held) {
        let request = ParentsRequest::new(vec![op.id().prefix()], Vec::new()).expect("demande");
        let received = Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: at(step),
        };
        let actions = engine.handle(received).expect("demande servie").actions;
        let actions = drain(engine, actions, at(step));
        sent.extend(sent_ids(&actions, LinkId(7), &all));
    }
    sent
}

/// Les trois graines, et l'assurance qu'elles ont bien écarté des têtes.
fn check(seeds: [u64; 3], config: &EngineConfig) {
    let runs = seeds.map(|seed| run(seed, *config));
    let away: usize = runs.iter().map(|run| run.0).sum();
    let announced: usize = runs.iter().map(|run| run.1).sum();
    assert!(away > 0, "graines {seeds:?} : aucune tête écartée");
    assert!(announced > 0, "graines {seeds:?} : aucun blocage");
}

#[test]
fn random_histories_cite_as_a_full_reading_seeds_1_to_3() {
    check([1, 2, 3], &EngineConfig::default());
}

#[test]
fn random_histories_cite_as_a_full_reading_seeds_4_to_6() {
    check([4, 5, 6], &EngineConfig::default());
}

#[test]
fn random_histories_cite_as_a_full_reading_seeds_7_to_9() {
    check([7, 8, 9], &EngineConfig::default());
}

#[test]
fn random_histories_cite_as_a_full_reading_when_entities_are_evicted() {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    check([10, 11, 12], &config);
}

#[test]
fn random_histories_cite_as_a_full_reading_when_recalculation_is_spread() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    check([13, 14, 15], &config);
}

/// Des piles de 11 à 15 retirées, de forme tirée au hasard : la révocation annonce ce qu'annonce un
/// nœud qui relit tout. [`run`] empile trop pour tomber sur le seuil.
#[test]
fn random_piles_around_the_threshold_are_announced_at_the_revocation() {
    for seed in 1..=40_u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let mut engine = engine_with(MemStore::new(), base_registry(), EngineConfig::default());
        let mut ids: Vec<OpId> = Vec::new();
        let len = 11 + rng.below(5);
        for clock in 0..len + 2 {
            let author = if clock == 0 || clock > len {
                HONEST
            } else {
                CAPTURED
            };
            let mut on: BTreeSet<OpId> = ids.last().copied().into_iter().collect();
            if clock > 1 && rng.below(6) == 0 {
                on.insert(ids[rng.index(ids.len())]);
            }
            let on = on.into_iter().collect();
            let op = state_at(author, ENTITIES[0], BASE + clock, on, vec![0]);
            ids.push(inserted(&deliver(&mut engine, &op, author, at(clock))));
        }
        let op = revocation_op(&key(CAPTURED), BASE, 10_000, Vec::new());
        let output = deliver(&mut engine, &op, ADMIN_SEED, at(100));

        let notices: BTreeSet<OpId> = noticed(&output.actions).into_iter().collect();
        let admitted = [verified(&op, ADMIN_SEED)];
        let expected = blocked_from_scratch(&stored_ops(engine.store()), &admitted);
        assert_eq!(notices, expected, "graine {seed}");
    }
}
