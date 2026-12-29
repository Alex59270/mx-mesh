use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Hlc, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crdt::Mutation;
use mx_crypto::Ed25519Signer;
use mx_engine::{
    encode_envelope_frame, Action, Engine, EngineConfig, EngineError, Event, Ingestion, LinkId,
    Output, Refusal, Uncommitted,
};
use mx_ports::AllowAll;
use mx_ports::{EntityUpdate, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, obs_at, registry_enrolling, revocation_op, sealed, signer, state_at, stored,
    verified, FlakyStore, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const REGISTER: &str = "/t1/c42/state/track/7f3a";
const SET: &str = "/t1/c42/state/set-tags/7f3a";
const OBS: &str = "/t1/c42/obs/track/7f3a";
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const BASE: u64 = REFERENCE_HLC;

fn writer() -> PublicKey {
    signer(REFERENCE_SEED).public_key()
}

fn receiver() -> TestEngine {
    Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive(engine: &mut TestEngine, op: &Operation, seed: [u8; 32]) -> Output {
    let frame: Frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn from_writer(engine: &mut TestEngine, op: &Operation) -> Output {
    receive(engine, op, REFERENCE_SEED)
}

fn revoke(engine: &mut TestEngine, key: &PublicKey, horizon: u64) -> Output {
    let op = revocation_op(key, horizon, 2_000 + horizon, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

fn id_of(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn update(entity: &str, hlc: u64, value: Vec<u8>) -> Action {
    Action::Publish(EntityUpdate {
        entity: name(entity),
        hlc: Hlc::from_raw(hlc),
        value,
    })
}

fn register_chain(engine: &mut TestEngine) -> (OpId, OpId) {
    let old = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 100,
        Vec::new(),
        b"old".to_vec(),
    );
    let old_id = id_of(&from_writer(engine, &old));
    let new = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    let new_id = id_of(&from_writer(engine, &new));
    (old_id, new_id)
}

#[test]
fn revoking_an_author_publishes_the_recomputed_state_of_its_entities_in_the_same_event() {
    let mut engine = receiver();
    register_chain(&mut engine);
    let output = revoke(&mut engine, &writer(), BASE + 200);
    assert_eq!(
        output.actions,
        vec![update(REGISTER, BASE + 100, b"old".to_vec())]
    );
}

fn set_op(parents: Vec<OpId>, hlc: u64, mutation: &Mutation) -> Operation {
    Operation::new(
        name(SET),
        parents,
        Hlc::from_raw(hlc),
        writer(),
        Priority::Routine,
        mutation.encode().expect("encodable"),
    )
    .expect("au plus 3 parents")
}

fn tags(items: &[&[u8]]) -> Vec<u8> {
    mx_core::Value::Array(
        items
            .iter()
            .map(|item| mx_core::Value::Bytes(item.to_vec()))
            .collect(),
    )
    .encode()
    .expect("encodable")
}

#[test]
fn a_revoked_removal_brings_the_element_back() {
    let mut engine = receiver();
    let added = set_op(Vec::new(), BASE + 100, &Mutation::Add(b"x".to_vec()));
    let added_id = id_of(&from_writer(&mut engine, &added));
    let removed = set_op(vec![added_id], BASE + 500, &Mutation::Remove(b"x".to_vec()));
    let output = from_writer(&mut engine, &removed);
    assert_eq!(output.actions, vec![update(SET, BASE + 500, tags(&[]))]);

    let output = revoke(&mut engine, &writer(), BASE + 200);
    assert_eq!(output.actions, vec![update(SET, BASE + 100, tags(&[b"x"]))]);
}

#[test]
fn a_revoked_obs_leaves_the_entity_without_a_value_until_the_next_admitted_obs() {
    let mut engine = receiver();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    assert_eq!(
        from_writer(&mut engine, &obs).actions,
        vec![update(OBS, BASE + 100, vec![1])]
    );

    let output = revoke(&mut engine, &writer(), BASE + 50);
    assert_eq!(output.actions, vec![Action::Retract(name(OBS))]);

    let next = obs_at(OTHER_SEED, OBS, BASE + 200, vec![2]);
    let output = receive(&mut engine, &next, OTHER_SEED);
    assert_eq!(output.actions, vec![update(OBS, BASE + 200, vec![2])]);
}

#[test]
fn an_obs_at_or_under_the_horizon_is_kept() {
    let mut engine = receiver();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    from_writer(&mut engine, &obs);
    let output = revoke(&mut engine, &writer(), BASE + 100);
    assert_eq!(output.actions, Vec::new());
}

#[test]
fn only_the_entities_of_the_revoked_author_are_recomputed() {
    let mut engine = receiver();
    let other = state_at(
        OTHER_SEED,
        "/t1/c42/state/track/0001",
        BASE + 900,
        Vec::new(),
        b"other".to_vec(),
    );
    receive(&mut engine, &other, OTHER_SEED);
    register_chain(&mut engine);
    let output = revoke(&mut engine, &writer(), 0);
    assert_eq!(output.actions, vec![Action::Retract(name(REGISTER))]);
}

#[test]
fn a_replayed_or_larger_revocation_changes_nothing_and_the_smallest_horizon_is_kept() {
    let mut engine = receiver();
    register_chain(&mut engine);
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 600).actions,
        Vec::new()
    );
    let lowered = revoke(&mut engine, &writer(), BASE + 50);
    assert_eq!(lowered.actions, vec![Action::Retract(name(REGISTER))]);
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 50).actions,
        Vec::new()
    );
    assert_eq!(
        revoke(&mut engine, &writer(), BASE + 400).actions,
        Vec::new()
    );
}

#[test]
fn a_local_revocation_publishes_the_recomputed_state_in_its_own_event() {
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[writer()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    register_chain(&mut engine);
    let op = revocation_op(&writer(), BASE + 200, 2_000, Vec::new());
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: op.id().clone(),
                priority: Priority::Flash,
                payload: op.payload().to_vec(),
            },
            now: host(NOW),
        })
        .expect("écriture");
    assert!(output
        .actions
        .contains(&update(REGISTER, BASE + 100, b"old".to_vec())));
}

#[test]
fn the_other_authors_keep_writing_after_a_revocation() {
    let mut engine = receiver();
    register_chain(&mut engine);
    revoke(&mut engine, &writer(), BASE + 200);
    let later = state_at(
        OTHER_SEED,
        REGISTER,
        BASE + 700,
        Vec::new(),
        b"other".to_vec(),
    );
    let output = receive(&mut engine, &later, OTHER_SEED);
    assert_eq!(
        output.actions,
        vec![update(REGISTER, BASE + 700, b"other".to_vec())]
    );
}

fn revoked_obs_then_revocation() -> TestEngine {
    let mut engine = receiver();
    from_writer(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]),
    );
    revoke(&mut engine, &writer(), BASE + 50);
    engine
}

fn kept_obs<S: Store>(store: &S, entity: &str) -> Option<Vec<u8>> {
    let held = store.latest_obs(&name(entity)).expect("journal");
    held.map(|op| op.op().payload().to_vec())
}

#[test]
fn a_revoked_obs_leaves_the_journal_in_the_revoking_event() {
    let engine = revoked_obs_then_revocation();
    assert_eq!(kept_obs(engine.store(), OBS), None);
    assert_eq!(stored(engine.store()), 1, "seule la révocation reste");
}

#[test]
fn an_honest_obs_older_than_the_revoked_one_is_stored_and_becomes_the_value() {
    let mut engine = revoked_obs_then_revocation();
    let older = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let output = receive(&mut engine, &older, OTHER_SEED);
    assert_eq!(output.actions, vec![update(OBS, BASE + 70, vec![2])]);
    id_of(&output);
    assert_eq!(kept_obs(engine.store(), OBS), Some(vec![2]));
    assert_eq!(stored(engine.store()), 2);
}

/// Renvoyée par un voisin qui ignore la révocation, l'observation enlevée reste refusée.
#[test]
fn a_removed_obs_is_refused_when_it_comes_back() {
    let mut engine = revoked_obs_then_revocation();
    let revoked = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    let output = from_writer(&mut engine, &revoked);
    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Refused(Refusal::Unauthorized { .. })]
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(output.actions, Vec::new());
    assert_eq!(kept_obs(engine.store(), OBS), None);
}

#[test]
fn an_obs_at_or_under_the_horizon_stays_in_the_journal() {
    let mut engine = receiver();
    from_writer(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]),
    );
    revoke(&mut engine, &writer(), BASE + 100);
    assert_eq!(kept_obs(engine.store(), OBS), Some(vec![1]));
}

/// La révocation retire la valeur d'un `state` sans rien enlever du journal : ni ses écritures,
/// ni l'opération de registre.
#[test]
fn a_revocation_removes_neither_a_state_write_nor_a_registry_operation() {
    let mut engine = receiver();
    let (old, new) = register_chain(&mut engine);
    revoke(&mut engine, &writer(), 0);
    for id in [old, new] {
        assert!(engine.store().get(&id).expect("journal").is_some());
    }
    assert_eq!(stored(engine.store()), 3);
}

/// Un auteur que le registre ignore n'est pas écarté par un horizon : son `obs`, rangée sous une
/// politique permissive, reste après la révocation de sa clé.
#[test]
fn the_obs_of_an_author_unknown_to_the_registry_is_never_removed() {
    let mut engine = receiver();
    let local = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(OBS),
                priority: Priority::Flash,
                payload: vec![7],
            },
            now: host(NOW),
        })
        .expect("écriture permissive");
    id_of(&local);
    revoke(&mut engine, &signer(RECEIVER_SEED).public_key(), 0);
    assert_eq!(kept_obs(engine.store(), OBS), Some(vec![7]));
}

/// Le retrait d'un administrateur écarte aussi les `obs` des nœuds qu'il avait enrôlés.
#[test]
fn revoking_an_administrator_removes_the_obs_of_the_nodes_it_enrolled() {
    let mut engine = receiver();
    from_writer(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]),
    );
    let admin = signer(ADMIN_SEED).public_key();
    let output = revoke(&mut engine, &admin, 0);
    assert_eq!(output.actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(kept_obs(engine.store(), OBS), None);
}

#[test]
fn honest_obs_after_a_revocation_converge_whatever_their_arrival_order() {
    let early = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let late = obs_at(OTHER_SEED, OBS, BASE + 80, vec![3]);
    for order in [[&early, &late], [&late, &early]] {
        let mut engine = revoked_obs_then_revocation();
        let mut view = None;
        for op in order {
            for action in receive(&mut engine, op, OTHER_SEED).actions {
                if let Action::Publish(update) = action {
                    view = Some(update);
                }
            }
        }
        assert_eq!(
            view,
            Some(match update(OBS, BASE + 80, vec![3]) {
                Action::Publish(update) => update,
                other => panic!("{other:?}"),
            })
        );
    }
}

type FlakyEngine = Engine<FlakyStore, Ed25519Signer, AllowAll>;

/// Moteur dont le retrait du journal échoue tant que le drapeau rendu vaut vrai, avec l'`obs` de
/// `writer` déjà rangée.
fn flaky_removal() -> (FlakyEngine, Rc<Cell<bool>>) {
    let store = FlakyStore::new(Rc::default());
    let fail_remove = store.fail_remove.clone();
    let mut engine = Engine::with_access(
        store,
        signer(RECEIVER_SEED),
        registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    engine
        .handle(received(&obs, REFERENCE_SEED))
        .expect("réception");
    (engine, fail_remove)
}

fn received(op: &Operation, seed: [u8; 32]) -> Event {
    Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: FROM,
        frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
        now: host(NOW),
    }
}

/// Le retrait en échec ne fait pas perdre le `Retract` déjà calculé ; l'erreur est rendue à
/// l'événement suivant, avant tout traitement, et le retrait repris jusqu'à réussir.
#[test]
fn a_failed_removal_keeps_the_retraction_and_is_retried_before_anything_else() {
    let (mut engine, fail_remove) = flaky_removal();
    fail_remove.set(true);
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());

    let output = engine
        .handle(received(&revocation, ADMIN_SEED))
        .expect("la révocation est prise en compte");
    assert_eq!(output.actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![1]));

    let older = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let refused = engine.handle(received(&older, OTHER_SEED));
    assert!(matches!(refused, Err(EngineError::Store(_))), "{refused:?}");
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![1]));

    fail_remove.set(false);
    let output = engine
        .handle(received(&older, OTHER_SEED))
        .expect("reprise");
    assert_eq!(output.actions, vec![update(OBS, BASE + 70, vec![2])]);
    id_of(&output);
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![2]));
}

/// Dans une même trame, l'`obs` plus ancienne suit la révocation : la retirée est enlevée avant
/// qu'elle soit insérée.
#[test]
fn an_older_obs_in_the_same_frame_as_the_revocation_is_stored() {
    let mut engine = receiver();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    from_writer(&mut engine, &obs);
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());
    let older = obs_at(OTHER_SEED, OBS, BASE + 70, vec![2]);
    let mut bytes = vec![0x02];
    for (op, seed) in [(&revocation, ADMIN_SEED), (&older, OTHER_SEED)] {
        let single = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        let (tag, body) = single.bytes.split_first().expect("trame");
        bytes.push(*tag);
        bytes.extend(
            u16::try_from(body.len())
                .expect("corps court")
                .to_be_bytes(),
        );
        bytes.extend(body);
    }

    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame: Frame { bytes },
            now: host(NOW),
        })
        .expect("réception");

    assert_eq!(
        output.actions,
        vec![Action::Retract(name(OBS)), update(OBS, BASE + 70, vec![2])]
    );
    assert!(
        matches!(
            output.ingestions.as_slice(),
            [Ingestion::Inserted(_), Ingestion::Inserted(_)]
        ),
        "{:?}",
        output.ingestions
    );
    assert_eq!(kept_obs(engine.store(), OBS), Some(vec![2]));
}

/// Moteur relancé sur un journal qui porte `ops`, son registre ayant rejoué `revocations`.
fn restarted(
    ops: &[(&Operation, [u8; 32])],
    revocations: &[&Operation],
    seed: [u8; 32],
) -> TestEngine {
    let mut store = MemStore::new();
    for (op, op_seed) in ops {
        store.insert(verified(op, *op_seed)).expect("insertion");
    }
    let mut registry = registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]);
    for revocation in revocations {
        store
            .insert(verified(revocation, ADMIN_SEED))
            .expect("insertion");
        registry
            .admit(&verified(revocation, ADMIN_SEED))
            .expect("révocation");
    }
    Engine::with_access(
        store,
        signer(seed),
        registry,
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn first_tick<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>) -> Output {
    engine
        .handle(Event::Tick { now: host(NOW) })
        .expect("premier événement")
}

/// Coupure entre la révocation rangée et le retrait, au milieu d'un étalement compris : le
/// premier événement achève tous les retraits, et ne republie que ce qui reste.
#[test]
fn a_restarted_node_finishes_the_removals_at_its_first_event() {
    // Plus d'une page de noms, pour l'auteur révoqué.
    let entities: Vec<String> = (0..20)
        .map(|index| format!("/t1/c42/obs/track/{index:04x}"))
        .collect();
    let revoked: Vec<Operation> = (0..)
        .zip(&entities)
        .map(|(rank, entity)| obs_at(REFERENCE_SEED, entity, BASE + 100 + rank, vec![1]))
        .collect();
    let kept = obs_at(OTHER_SEED, OBS, BASE + 100, vec![2]);
    let mut ops: Vec<_> = revoked.iter().map(|op| (op, REFERENCE_SEED)).collect();
    ops.push((&kept, OTHER_SEED));
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());
    let mut engine = restarted(&ops, &[&revocation], RECEIVER_SEED);

    let output = first_tick(&mut engine);

    assert_eq!(output.actions, vec![update(OBS, BASE + 100, vec![2])]);
    for entity in &entities {
        assert_eq!(kept_obs(engine.store(), entity), None, "{entity}");
    }
    assert_eq!(kept_obs(engine.store(), OBS), Some(vec![2]));
    // Un retrait attend la validation comme une `obs`.
    assert_eq!(engine.uncommitted(), Uncommitted::Obs);
}

#[test]
fn a_boot_that_removes_nothing_leaves_nothing_to_commit() {
    let kept = obs_at(OTHER_SEED, OBS, BASE + 100, vec![2]);
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());
    let mut engine = restarted(&[(&kept, OTHER_SEED)], &[&revocation], RECEIVER_SEED);
    first_tick(&mut engine);
    assert_eq!(engine.uncommitted(), Uncommitted::Nothing);
}

/// Étalé, le retrait tombe sur un `Tick` qui n'écrit rien d'autre.
#[test]
fn a_removal_made_by_a_later_tick_is_left_uncommitted() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[writer()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    for rank in 0..3 {
        let entity = format!("/t1/c42/obs/track/{rank}");
        from_writer(
            &mut engine,
            &obs_at(REFERENCE_SEED, &entity, BASE + 100 + rank, vec![1]),
        );
    }
    revoke(&mut engine, &writer(), BASE + 50);
    engine.commit().expect("validation");
    assert!(engine.awaiting_recalc() > 0, "retraits encore à faire");
    engine
        .handle(Event::Tick { now: host(NOW) })
        .expect("échéance");
    assert_eq!(engine.uncommitted(), Uncommitted::Obs);
}

#[test]
fn a_restarted_node_removes_the_obs_of_the_nodes_a_revoked_administrator_enrolled() {
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    let revocation = revocation_op(&signer(ADMIN_SEED).public_key(), 0, 2_000, Vec::new());
    let mut engine = restarted(&[(&obs, REFERENCE_SEED)], &[&revocation], RECEIVER_SEED);
    first_tick(&mut engine);
    assert_eq!(kept_obs(engine.store(), OBS), None);
}

/// L'horloge reprend au-dessus de la propre `obs` retirée du nœud, lue avant de l'enlever.
#[test]
fn a_revoked_node_restarts_its_clock_above_the_obs_it_removes() {
    let ahead = BASE + (10_000 << 16);
    let obs = obs_at(REFERENCE_SEED, OBS, ahead, vec![1]);
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());
    let mut engine = restarted(&[(&obs, REFERENCE_SEED)], &[&revocation], REFERENCE_SEED);

    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(OBS),
                priority: Priority::Routine,
                payload: vec![2],
            },
            now: host(NOW),
        })
        .expect("écriture permissive");

    id_of(&output);
    let written = engine
        .store()
        .latest_obs(&name(OBS))
        .expect("journal")
        .expect("écrite");
    assert!(written.op().hlc().to_raw() > ahead);
}

#[test]
fn a_removal_that_fails_at_boot_fails_the_event_and_is_retried() {
    let mut store = FlakyStore::new(Rc::default());
    let fail_remove = store.fail_remove.clone();
    let obs = obs_at(REFERENCE_SEED, OBS, BASE + 100, vec![1]);
    store
        .insert(verified(&obs, REFERENCE_SEED))
        .expect("insertion");
    let revocation = revocation_op(&writer(), BASE + 50, 2_000, Vec::new());
    let mut registry = registry_enrolling(&[writer()]);
    registry
        .admit(&verified(&revocation, ADMIN_SEED))
        .expect("révocation");
    let mut engine = Engine::with_access(
        store,
        signer(RECEIVER_SEED),
        registry,
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    fail_remove.set(true);
    for _ in 0..2 {
        let refused = engine.handle(Event::Tick { now: host(NOW) });
        assert!(matches!(refused, Err(EngineError::Store(_))), "{refused:?}");
    }
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![1]));

    fail_remove.set(false);
    first_tick(&mut engine);
    assert_eq!(kept_obs(engine.store().inner(), OBS), None);
}
