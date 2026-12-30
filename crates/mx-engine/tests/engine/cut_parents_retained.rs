//! Ce que le nœud retient d'une écriture à l'autre : ce qu'il cite doit rester ce que citerait un
//! nœud qui relit tout le journal.

use std::cell::Cell;
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{OpId, Operation, Priority, UnixMillis, VerifiedOp};
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, HostTime, LinkId, Output};
use mx_ports::{AllowAll, LocalWrite, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::cut_parents::{
    engine_on, evict, inserted, key, node, one_place, parents, pile, put, revoke, revoke_at, scene,
    sorted, write, TestEngine, BASE, CAPTURED, ENTITY, HONEST, NODE_SEED, NOW,
};
use crate::support::{
    enrolment_op_by, host, name, revocation_op, sealed, set, signer, state_at, stored_ops,
    verified, CountingStore, FlakyStore, ADMIN_SEED,
};

/// Second administrateur : sa révocation retire les écritures de la clé qu'il a enrôlée.
pub(crate) const OTHER_ADMIN: [u8; 32] = [0xa2; 32];
pub(crate) const ENROLLED: [u8; 32] = [0x0d; 32];
pub(crate) const ENTITIES: [&str; 2] = ["/t1/c42/state/track/7f3a", "/t1/c42/state/track/8a00"];

/// Deux administrateurs ; `ENROLLED` est enrôlée par le second.
pub(crate) fn base_registry() -> Registry {
    let admins = [ADMIN_SEED, OTHER_ADMIN].map(key);
    let mut registry = Registry::new("t1", admins).expect("théâtre valide");
    for (admin, seed) in [
        (ADMIN_SEED, NODE_SEED),
        (ADMIN_SEED, HONEST),
        (ADMIN_SEED, CAPTURED),
        (OTHER_ADMIN, ENROLLED),
    ] {
        let op = enrolment_op_by(admin, &key(seed), 1_000);
        registry.admit(&verified(&op, admin)).expect("enrôlement");
    }
    registry
}

pub(crate) fn engine_with<S: Store>(
    store: S,
    registry: Registry,
    config: EngineConfig,
) -> TestEngine<S> {
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// L'heure de l'hôte avance d'une seconde par pas : le budget de vérification se recharge.
pub(crate) fn at(step: u64) -> HostTime {
    host(UnixMillis(NOW.0 + 1_000 * step))
}

pub(crate) fn deliver<S: Store>(
    engine: &mut TestEngine<S>,
    op: &Operation,
    seed: [u8; 32],
    now: HostTime,
) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(7),
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now,
        })
        .expect("réception")
}

/// Une écriture locale refusée pour son contenu, après le choix de ses parents : l'historique
/// est lu et rien n'entre au journal.
pub(crate) fn refused_write<S: Store>(engine: &mut TestEngine<S>, entity: &str, now: HostTime) {
    let refused = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(entity),
            priority: Priority::Routine,
            payload: vec![0xff; 4],
        },
        now,
    });
    assert!(refused.is_err(), "contenu illisible");
}

pub(crate) fn write_on<S: Store>(engine: &mut TestEngine<S>, entity: &str, now: HostTime) -> OpId {
    inserted(&written_on(engine, entity, now))
}

pub(crate) fn written_on<S: Store>(
    engine: &mut TestEngine<S>,
    entity: &str,
    now: HostTime,
) -> Output {
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(entity),
                priority: Priority::Routine,
                payload: set(b"y"),
            },
            now,
        })
        .expect("écriture locale")
}

/// Les écritures de `before` que `written` cite, à travers les fusions faites par la même écriture.
pub(crate) fn cited<S: Store>(
    engine: &TestEngine<S>,
    written: OpId,
    before: &BTreeSet<OpId>,
) -> Vec<OpId> {
    let mut stack = parents(engine, written);
    let mut found = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if before.contains(&id) {
            found.insert(id);
        } else {
            stack.extend(parents(engine, id));
        }
    }
    found.into_iter().collect()
}

/// Ce que cite sur `entity` un nœud qui n'a rien retenu : même journal, mêmes révocations.
pub(crate) fn cited_from_scratch(
    held: &[VerifiedOp],
    admitted: &[VerifiedOp],
    entity: &str,
) -> Vec<OpId> {
    let mut store = MemStore::new();
    let mut before = BTreeSet::new();
    for op in held {
        before.insert(op.id());
        store.insert(op.clone()).expect("insertion");
    }
    let mut registry = base_registry();
    for op in admitted {
        registry.admit(op).expect("mise à jour du registre");
    }
    let mut engine = engine_with(store, registry, EngineConfig::default());
    let written = write_on(&mut engine, entity, at(0));
    cited(&engine, written, &before)
}

const OTHER: &str = ENTITIES[1];

#[test]
fn a_write_received_over_cut_writes_is_followed_without_reading_the_history() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 2, 100);
    revoke(&mut engine);
    let first = write(&mut engine);
    reads.reset();

    let received = put(&mut engine, HONEST, 900, &[top]);
    let second = write(&mut engine);

    assert_eq!(reads.totals().2, 0);
    assert_eq!(parents(&engine, second), sorted(vec![first, received]));
}

/// Ce qu'une écriture locale cite après la réception, sur une entité déjà écrite depuis la
/// révocation, d'une écriture posée sur `cut` retirées ; rend aussi la précédente et la reçue.
fn cited_after_a_late_reception(cut: u64) -> (Vec<OpId>, OpId, OpId) {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, cut, 100);
    revoke(&mut engine);
    let first = write(&mut engine);

    let received = put(&mut engine, HONEST, 900, &[top]);
    let second = write(&mut engine);

    (parents(&engine, second), first, received)
}

#[test]
fn a_write_received_late_over_twelve_cut_writes_is_cited() {
    let (cited, first, received) = cited_after_a_late_reception(12);

    assert_eq!(cited, sorted(vec![first, received]));
}

#[test]
fn a_write_received_late_over_thirteen_cut_writes_is_not_cited() {
    let (cited, first, _) = cited_after_a_late_reception(13);

    assert_eq!(cited, vec![first]);
}

#[test]
fn a_late_write_over_cut_writes_takes_the_place_of_the_write_under_them() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 2, 100);
    revoke(&mut engine);
    refused_write(&mut engine, ENTITY, host(NOW));

    let received = put(&mut engine, HONEST, 900, &[top]);
    let written = write(&mut engine);

    assert_eq!(parents(&engine, written), vec![received]);
}

#[test]
fn a_late_descendant_of_a_late_blocked_write_is_not_cited() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 13, 100);
    revoke(&mut engine);
    let first = write(&mut engine);

    let blocked = put(&mut engine, HONEST, 900, &[top]);
    put(&mut engine, HONEST, 901, &[blocked]);
    let second = write(&mut engine);

    assert_eq!(parents(&engine, second), vec![first]);
}

/// Sur `entity`, treize retirées, une écriture bloquée et `children` écritures qui en descendent :
/// le nœud retient `children + 2` identifiants.
fn blocked_scene<S: Store>(engine: &mut TestEngine<S>, entity: &str, children: u64) {
    let mut step = 0;
    let mut add = |engine: &mut TestEngine<S>, seed, offset: u64, on: Vec<OpId>| {
        step += 1;
        let value = offset.to_be_bytes().to_vec();
        let op = state_at(seed, entity, BASE + offset, on, value);
        inserted(&deliver(engine, &op, seed, at(step)))
    };
    let valid = add(engine, HONEST, 10, Vec::new());
    let top = (100..113).fold(valid, |on, offset| add(engine, CAPTURED, offset, vec![on]));
    let above = add(engine, HONEST, 900, vec![top]);
    (901..901 + children).fold(above, |on, offset| add(engine, HONEST, offset, vec![on]));
}

/// Lectures de l'historique par chacune des écritures locales de `order`, faites après une
/// première écriture sur `ENTITY` puis sur `OTHER`.
fn history_reads(
    capacity: usize,
    fill: impl FnOnce(&mut TestEngine<CountingStore>),
    order: &[&str],
) -> Vec<usize> {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(capacity);
    let mut engine = engine_with(store, base_registry(), config);
    fill(&mut engine);
    revoke_at(&mut engine, CAPTURED, BASE + 50, 2_000);
    write_on(&mut engine, ENTITY, at(200));
    write_on(&mut engine, OTHER, at(201));
    order
        .iter()
        .map(|entity| {
            reads.reset();
            write_on(&mut engine, entity, at(202));
            reads.totals().2
        })
        .collect()
}

#[test]
fn two_places_keep_the_two_entities_written_last() {
    let third = "/t1/c42/state/track/9b00";
    let order = [ENTITY, third, ENTITY, OTHER];

    let reads = history_reads(2, |_| {}, &order);

    // `third` puis `OTHER` sont relus, chacun aussi par la fusion, qui a la même borne.
    assert_eq!(reads[0], 0);
    assert_eq!(reads[2], 0);
    assert_eq!(reads[3], 2);
}

#[test]
fn an_entity_whose_lists_fill_the_bound_of_one_place_stays() {
    let reads = history_reads(1, |engine| blocked_scene(engine, OTHER, 14), &[OTHER]);

    assert_eq!(reads, vec![0]);
}

#[test]
fn an_entity_whose_lists_exceed_the_bound_of_one_place_is_read_again() {
    let reads = history_reads(1, |engine| blocked_scene(engine, OTHER, 15), &[OTHER]);

    assert_eq!(reads, vec![1]);
}

#[test]
fn two_entities_that_fill_the_bound_together_both_stay() {
    let fill = |engine: &mut TestEngine<CountingStore>| {
        blocked_scene(engine, ENTITY, 14);
        blocked_scene(engine, OTHER, 14);
    };

    let reads = history_reads(2, fill, &[ENTITY, OTHER, ENTITY]);

    assert_eq!(reads, vec![0, 0, 0]);
}

#[test]
fn past_the_bound_the_entity_written_least_recently_is_forgotten() {
    let fill = |engine: &mut TestEngine<CountingStore>| {
        blocked_scene(engine, ENTITY, 15);
        blocked_scene(engine, OTHER, 14);
    };

    let reads = history_reads(2, fill, &[ENTITY]);

    assert_eq!(reads, vec![1]);
}

#[test]
fn a_local_write_that_a_revocation_cuts_is_not_cited_next() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke_at(&mut engine, NODE_SEED, BASE, 2_000);

    let written = [(); 3].map(|()| write(&mut engine));

    for op in written {
        assert_eq!(parents(&engine, op), vec![valid]);
    }
}

#[test]
fn a_lowered_horizon_blocks_writes_that_were_cited() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    pile(&mut engine, valid, 13, 100);
    revoke_at(&mut engine, CAPTURED, BASE + 200, 2_000);
    write(&mut engine);

    revoke_at(&mut engine, CAPTURED, BASE + 50, 3_000);
    let second = write(&mut engine);

    assert_eq!(parents(&engine, second), vec![valid]);
}

/// Deux retirées sous une écriture reçue après une première écriture locale, le journal refusant
/// les lectures après les `served` premières de cette réception. L'écriture locale suivante cite
/// ce que citerait un nœud qui relit tout.
fn after_a_reception_on_a_failing_disk(served: usize) {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let gets_left = Rc::clone(&store.gets_left);
    let mut engine = engine_with(store, base_registry(), EngineConfig::default());
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 2, 100);
    revoke_at(&mut engine, CAPTURED, BASE + 50, 2_000);
    write(&mut engine);
    let op = state_at(HONEST, ENTITY, BASE + 900, vec![top], b"x".to_vec());
    gets_left.set(served);
    let _ = engine.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: LinkId(7),
        frame: encode_envelope_frame(&sealed(&op, HONEST), 400).expect("tient"),
        now: host(NOW),
    });
    gets_left.set(usize::MAX);

    let held = stored_ops(engine.store().inner());
    let before: BTreeSet<OpId> = held.iter().map(VerifiedOp::id).collect();
    let admitted = revocation_op(&key(CAPTURED), BASE + 50, 2_000, Vec::new());
    let expected = cited_from_scratch(&held, &[verified(&admitted, ADMIN_SEED)], ENTITY);
    let written = write(&mut engine);

    assert_eq!(
        cited(&engine, written, &before),
        expected,
        "{served} lectures"
    );
}

#[test]
fn a_disk_that_fails_during_a_reception_leaves_nothing_wrong_behind() {
    for served in 0..24 {
        after_a_reception_on_a_failing_disk(served);
    }
}

#[test]
fn a_history_that_could_not_be_read_is_read_at_the_next_write() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let fail_scan = Rc::clone(&store.fail_scan);
    let mut engine = one_place(store);
    let (_, above) = scene(&mut engine, 1);
    revoke(&mut engine);
    evict(&mut engine);
    fail_scan.set(true);
    let failed = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(ENTITY),
            priority: Priority::Routine,
            payload: set(b"y"),
        },
        now: host(NOW),
    });
    assert!(failed.is_err());
    fail_scan.set(false);

    let written = write(&mut engine);

    assert_eq!(parents(&engine, written), vec![above]);
}

/// Deux places. `ENTITIES[1]` puis `ENTITIES[0]`, qui porte une retirée, sont retenues ; une
/// écriture reçue sur la seconde tombe sur un journal qui ne sert que `served` lectures. Vrai si,
/// une troisième entité retenue ensuite, la première l'est toujours.
fn keeps_the_other_entity(served: usize) -> bool {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let gets_left = Rc::clone(&store.gets_left);
    let fail_scan = Rc::clone(&store.fail_scan);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(2);
    let registry =
        crate::support::registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]);
    let mut engine = engine_with(store, registry, config);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 1, 100);
    put(&mut engine, HONEST, 900, &[top]);
    revoke(&mut engine);
    refused_write(&mut engine, ENTITIES[1], at(1));
    refused_write(&mut engine, ENTITY, at(2));

    let value = b"w".to_vec();
    let op = state_at(HONEST, ENTITY, BASE + 901, vec![valid], value);
    gets_left.set(served);
    let _ = engine.handle(Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: LinkId(7),
        frame: encode_envelope_frame(&sealed(&op, HONEST), 400).expect("tient"),
        now: at(3),
    });
    gets_left.set(usize::MAX);
    refused_write(&mut engine, "/t1/c42/state/track/9b00", at(4));

    // Refusée pour son contenu, sauf s'il faut d'abord relire l'historique.
    fail_scan.set(true);
    let refused = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(ENTITIES[1]),
            priority: Priority::Routine,
            payload: vec![0xff; 4],
        },
        now: at(5),
    });
    !matches!(refused, Err(mx_engine::EngineError::Store(_)))
}

/// Une entité dont la suite n'a pas pu être tenue est oubliée : sa place revient aux autres.
#[test]
fn an_entity_that_cannot_be_followed_gives_up_its_place() {
    assert!((0..32).any(keeps_the_other_entity));
}
