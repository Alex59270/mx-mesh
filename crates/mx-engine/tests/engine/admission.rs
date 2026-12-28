use mx_ports::AllowAll;
use proptest::prelude::*;
use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Millis, OpId, Operation, UnixMillis};
use mx_crypto::{author_fingerprint, op_id, Ed25519Signer, ResolveError};
use mx_engine::{
    encode_compressed_frame, encode_envelope_frame, encode_name_hint_frame,
    encode_parents_request_frame, Action, ClockDriftMs, ClockPullMs, Engine, EngineConfig, Event,
    FrameBudget, HostTime, Ingestion, LinkId, NameHint, Output, ParentsRequest, Refusal,
    ResolutionTries, RetryLimit,
};
use mx_ports::{Frame, Signer};
use mx_store_mem::MemStore;

use crate::support::{
    host, obs_at, open_link, refilled_each_ms, registry_enrolling, sealed, signer, state_at,
    stored, verif_budget, FlakyStore, REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const STATE: &str = "/t1/c42/state/track/7f3a";
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const DELAY: u64 = 100;

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.parents_retry_delay = Millis(DELAY);
    configure(&mut config);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    for link in [LinkId(1), LinkId(2)] {
        open_link(&mut engine, link);
    }
    engine
}

fn obs_op(offset: u64) -> Operation {
    let entity = format!("/t1/c42/obs/track/t{offset}");
    obs_at(
        REFERENCE_SEED,
        &entity,
        REFERENCE_HLC + offset,
        vec![0x22; 8],
    )
}

fn obs_id(offset: u64) -> OpId {
    op_id(&obs_op(offset))
}

fn obs_frame(offset: u64) -> Frame {
    encode_envelope_frame(&sealed(&obs_op(offset), REFERENCE_SEED), 400).expect("tient")
}

fn state(offset: u64, parents: Vec<OpId>) -> Operation {
    state_at(
        REFERENCE_SEED,
        STATE,
        REFERENCE_HLC + offset,
        parents,
        vec![offset.to_le_bytes()[0]],
    )
}

fn form_0(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, REFERENCE_SEED), 400).expect("tient")
}

fn form_3(op: &Operation) -> Frame {
    let unit = mx_crypto::compress(&sealed(op, REFERENCE_SEED)).expect("compressible");
    encode_compressed_frame(&unit, 400).expect("tient")
}

fn deliver_from(engine: &mut TestEngine, from: LinkId, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn tick(engine: &mut TestEngine, at: u64) -> Output {
    engine
        .handle(Event::Tick {
            now: HostTime::new(UnixMillis(at), Millis(at)),
        })
        .expect("tic")
}

fn inserted(output: &Output) -> usize {
    output
        .ingestions
        .iter()
        .filter(|ingestion| matches!(ingestion, Ingestion::Inserted(_)))
        .count()
}

fn deferred(output: &Output) -> usize {
    output
        .ingestions
        .iter()
        .filter(|ingestion| matches!(ingestion, Ingestion::Deferred))
        .count()
}

#[test]
fn a_burst_over_the_verification_budget_waits_for_the_next_ticks_and_is_all_verified() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(4);
    });
    let (mut now_inserted, mut now_deferred) = (0, 0);
    for offset in 0..5 {
        let output = deliver_from(&mut engine, LinkId(1), obs_frame(offset));
        now_inserted += inserted(&output);
        now_deferred += deferred(&output);
    }
    assert_eq!((now_inserted, now_deferred), (2, 3));
    assert_eq!(stored(engine.store()), 2);
    assert_eq!(engine.next_deadline(), Some(UnixMillis(NOW.0 + 1)));

    let first = tick(&mut engine, NOW.0 + 1);
    assert_eq!((inserted(&first), deferred(&first)), (2, 0));
    let second = tick(&mut engine, NOW.0 + 2);
    assert_eq!(inserted(&second), 1);
    let third = tick(&mut engine, NOW.0 + 3);
    assert_eq!(inserted(&third), 0);
    assert_eq!(stored(engine.store()), 5);
    assert_eq!(engine.next_deadline(), None);
}

fn parent_and_child(offset: u64) -> (Operation, Operation) {
    let parent = state(offset, Vec::new());
    let child = state(offset + 100, vec![op_id(&parent)]);
    (parent, child)
}

fn inserted_ids(output: &Output) -> Vec<OpId> {
    output
        .ingestions
        .iter()
        .filter_map(|ingestion| match ingestion {
            Ingestion::Inserted(id) => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn a_neighbour_flooding_the_unverified_buffer_only_evicts_its_own_frames() {
    let mut engine = engine_with(|config| {
        config.unverified_wait_capacity = NonZeroUsize::new(4).expect("non nul");
    });
    let (quiet, flooding) = (LinkId(2), LinkId(1));
    let (quiet_parent, quiet_child) = parent_and_child(1);
    deliver_from(&mut engine, quiet, form_3(&quiet_child));
    let floods: Vec<(Operation, Operation)> = (2..8).map(parent_and_child).collect();
    for (_, child) in &floods {
        deliver_from(&mut engine, flooding, form_3(child));
    }
    assert_eq!(engine.evicted(), 3);

    let quiet_reply = deliver_from(&mut engine, LinkId(3), form_0(&quiet_parent));
    assert_eq!(
        inserted_ids(&quiet_reply),
        vec![op_id(&quiet_parent), op_id(&quiet_child)]
    );
    let (oldest_parent, _) = &floods[0];
    let flood_reply = deliver_from(&mut engine, LinkId(3), form_0(oldest_parent));
    assert_eq!(inserted_ids(&flood_reply), vec![op_id(oldest_parent)]);
    let (newest_parent, newest_child) = &floods[5];
    let kept = deliver_from(&mut engine, LinkId(3), form_0(newest_parent));
    assert_eq!(
        inserted_ids(&kept),
        vec![op_id(newest_parent), op_id(newest_child)]
    );
}

/// Remplit le tampon de `capacity` places de `fillers` (pair, décalage), puis `arrival` y
/// ajoute une trame ; rend les décalages dont l'enfant est encore en attente.
fn survivors(capacity: usize, fillers: &[(u64, u64)], arrival: (u64, u64)) -> Vec<u64> {
    let mut engine = engine_with(|config| {
        config.unverified_wait_capacity = NonZeroUsize::new(capacity).expect("non nul");
    });
    let sent: Vec<(u64, u64)> = fillers.iter().copied().chain([arrival]).collect();
    let families: Vec<(u64, (Operation, Operation))> = sent
        .iter()
        .map(|&(_, offset)| (offset, parent_and_child(offset)))
        .collect();
    for (&(link, _), (_, (_, child))) in sent.iter().zip(&families) {
        let link = LinkId(u32::try_from(link).expect("petit"));
        deliver_from(&mut engine, link, form_3(child));
    }
    let mut kept = Vec::new();
    for (offset, (parent, child)) in &families {
        let reply = deliver_from(&mut engine, LinkId(9), form_0(parent));
        if inserted_ids(&reply).contains(&op_id(child)) {
            kept.push(*offset);
        }
    }
    kept
}

#[test]
fn on_a_tie_the_arriving_neighbour_evicts_itself_first() {
    assert_eq!(
        survivors(3, &[(2, 1), (1, 2), (2, 3)], (1, 4)),
        vec![1, 3, 4]
    );
}

#[test]
fn a_new_neighbour_evicts_the_oldest_frame_of_the_tied_heaviest() {
    let fill = [(2, 1), (1, 2), (2, 3), (1, 4)];
    assert_eq!(survivors(4, &fill, (3, 5)), vec![2, 3, 4, 5]);
}

#[test]
fn a_new_neighbour_among_single_holders_still_evicts_the_oldest_frame() {
    let fill = [(1, 1), (2, 2), (3, 3), (4, 4)];
    assert_eq!(survivors(4, &fill, (5, 5)), vec![2, 3, 4, 5]);
}

fn colliding_seed(counter: u32) -> [u8; 32] {
    let mut seed = [0; 32];
    seed[..4].copy_from_slice(&counter.to_le_bytes());
    seed[31] = 0xee;
    seed
}

/// Deux auteurs enrôlés dont l'empreinte de 4 octets est la même : une trame compressée de
/// l'un a deux candidats d'auteur.
fn ambiguous_authors() -> ([u8; 32], [u8; 32]) {
    let (first, second) = (colliding_seed(19_191), colliding_seed(45_846));
    let fingerprint = |seed: [u8; 32]| author_fingerprint(&signer(seed).public_key());
    assert_eq!(fingerprint(first), fingerprint(second));
    (first, second)
}

fn ambiguous_engine(configure: impl FnOnce(&mut EngineConfig)) -> (TestEngine, Frame) {
    let (first, second) = ambiguous_authors();
    let keys = [signer(first).public_key(), signer(second).public_key()];
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    configure(&mut config);
    let engine = Engine::with_access(
        MemStore::new(),
        signer([0x09; 32]),
        registry_enrolling(&keys),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let op = state_at(first, STATE, REFERENCE_HLC, Vec::new(), vec![1]);
    let unit = mx_crypto::compress(&sealed(&op, first)).expect("compressible");
    (engine, encode_compressed_frame(&unit, 400).expect("tient"))
}

#[test]
fn a_compressed_frame_over_the_local_resolution_limit_is_refused_with_its_reason() {
    let (mut engine, frame) = ambiguous_engine(|config| {
        config.admission.max_resolution_tries = ResolutionTries::new(1).expect("dans la borne");
    });
    let output = deliver_from(&mut engine, LinkId(1), frame);
    assert_eq!(
        output.ingestions,
        vec![Ingestion::Refused(Refusal::Resolve(
            ResolveError::TooManyCandidates { combinations: 2 }
        ))]
    );
    assert_eq!(stored(engine.store()), 0);
}

#[test]
fn the_same_frame_opens_under_the_default_and_at_the_exact_limit() {
    for limit in [None, Some(2)] {
        let (mut engine, frame) = ambiguous_engine(|config| {
            if let Some(tries) = limit {
                config.admission.max_resolution_tries =
                    ResolutionTries::new(tries).expect("dans la borne");
            }
        });
        let output = deliver_from(&mut engine, LinkId(1), frame);
        assert_eq!(inserted(&output), 1, "limite {limit:?}");
    }
}

#[test]
fn a_resolution_limit_above_the_protocol_ceiling_is_not_a_setting() {
    assert_eq!(
        ResolutionTries::new(mx_crypto::MAX_RESOLUTION_TRIES + 1),
        None
    );
    assert_eq!(ResolutionTries::new(0), None);
    assert_eq!(
        ResolutionTries::new(mx_crypto::MAX_RESOLUTION_TRIES).map(ResolutionTries::get),
        Some(mx_crypto::MAX_RESOLUTION_TRIES)
    );
}

#[test]
fn the_class_0_profile_has_the_documented_values_and_the_default_is_class_2() {
    let profile = EngineConfig::class_0();
    assert_eq!(profile.name_dictionary_capacity.get(), 64);
    assert_eq!(profile.max_clock_drift, ClockDriftMs(600_000));
    assert_eq!(profile.max_clock_pull, ClockPullMs(5_000));
    assert_eq!(profile.parents_wait_capacity.get(), 16);
    assert_eq!(profile.unverified_wait_capacity.get(), 16);
    assert_eq!(profile.parents_answer_capacity.get(), 8);
    assert_eq!(profile.parents_retry_limit, RetryLimit(3));
    assert_eq!(profile.admission.verif_budget, verif_budget(3, 33));
    assert_eq!(
        profile.admission.max_resolution_tries,
        ResolutionTries::new(4).expect("dans la borne")
    );

    assert_eq!(profile.state_cache_capacity.map(NonZeroUsize::get), Some(8));

    let default = EngineConfig::default();
    assert_eq!(default.state_cache_capacity, None);
    assert_eq!(default.parents_answer_capacity.get(), 64);
    assert_eq!(default.admission.verif_budget, verif_budget(256, 10_000));
    assert_eq!(
        default.admission.max_resolution_tries.get(),
        mx_crypto::MAX_RESOLUTION_TRIES
    );
}

#[test]
fn unresolved_frames_cost_no_verification_and_reopening_waits_for_the_budget() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(4);
    });
    let parent = state(1, Vec::new());
    let children = [
        state(2, vec![op_id(&parent)]),
        state(3, vec![op_id(&parent)]),
    ];
    for child in &children {
        let output = deliver_from(&mut engine, LinkId(1), form_3(child));
        assert!(matches!(
            output.ingestions.as_slice(),
            [Ingestion::AwaitingReferences { .. }]
        ));
    }
    let output = deliver_from(&mut engine, LinkId(1), form_0(&parent));
    assert_eq!(
        inserted_ids(&output),
        vec![op_id(&parent), op_id(&children[0])]
    );
    assert!(engine.next_deadline().is_some());

    let next = tick(&mut engine, NOW.0 + 1);
    assert_eq!(inserted_ids(&next), vec![op_id(&children[1])]);
    assert_eq!(stored(engine.store()), 3);
}

#[test]
fn a_parents_request_is_answered_without_spending_the_budget() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(2);
    });
    let held = state(1, Vec::new());
    deliver_from(&mut engine, LinkId(1), form_0(&held));
    let request = ParentsRequest::new(vec![op_id(&held).prefix()], Vec::new()).expect("références");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let output = deliver_from(&mut engine, LinkId(2), frame);
    assert!(output.ingestions.is_empty());
    assert!(matches!(output.actions.as_slice(), [Action::Send { .. }]));
}

#[test]
fn a_burst_beyond_the_unverified_capacity_loses_the_oldest_deferred_frames() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(2);
        config.unverified_wait_capacity = NonZeroUsize::new(4).expect("non nul");
    });
    let ids: Vec<OpId> = (0..7).map(obs_id).collect();
    for offset in 0..7 {
        deliver_from(&mut engine, LinkId(1), obs_frame(offset));
    }
    assert_eq!(engine.evicted(), 2);
    let mut verified = Vec::new();
    for at in 1..=5 {
        verified.extend(inserted_ids(&tick(&mut engine, NOW.0 + at)));
    }
    assert_eq!(verified, ids[3..7].to_vec());
    assert_eq!(stored(engine.store()), 5);
}

fn verifs(engine: &TestEngine) -> u64 {
    engine.metrics().energy().verify_strict
}

fn composite(frames: &[Frame]) -> Frame {
    let mut bytes = vec![0x02];
    for frame in frames {
        let (tag, body) = frame.bytes.split_first().expect("trame non vide");
        bytes.push(*tag);
        bytes.extend(u16::try_from(body.len()).expect("courte").to_be_bytes());
        bytes.extend(body);
    }
    Frame { bytes }
}

/// Envoie `frame` puis enchaîne les `Tick` tant que le prochain jeton est annoncé ; rend les
/// sorties et les vérifications faites entre deux `Tick`.
fn drain(engine: &mut TestEngine, frame: Frame) -> (Vec<OpId>, Vec<u64>) {
    let mut before = verifs(engine);
    let mut admitted = inserted_ids(&deliver_from(engine, LinkId(1), frame));
    let mut spent = vec![verifs(engine) - before];
    for at in 1..=16 {
        if engine.next_deadline() != Some(UnixMillis(NOW.0 + at)) {
            break;
        }
        before = verifs(engine);
        admitted.extend(inserted_ids(&tick(engine, NOW.0 + at)));
        spent.push(verifs(engine) - before);
    }
    (admitted, spent)
}

fn chain(len: u64) -> Vec<Operation> {
    let mut ops: Vec<Operation> = Vec::new();
    for offset in 1..=len {
        let parents = ops.last().map(op_id).into_iter().collect();
        ops.push(state(offset, parents));
    }
    ops
}

#[test]
fn a_composite_over_the_budget_is_verified_over_several_ticks_each_op_once_and_in_order() {
    for capacity in [1, 16] {
        let mut engine = engine_with(|config| {
            config.admission.verif_budget = refilled_each_ms(4);
            config.unverified_wait_capacity = NonZeroUsize::new(capacity).expect("non nul");
        });
        let ops = chain(5);
        let frames: Vec<Frame> = ops.iter().map(form_0).collect();

        let (admitted, spent) = drain(&mut engine, composite(&frames));

        assert_eq!(admitted, ops.iter().map(op_id).collect::<Vec<_>>());
        assert_eq!(spent, vec![2, 2, 1], "capacité {capacity}");
        assert_eq!(stored(engine.store()), 5);
        assert_eq!(engine.evicted(), 0);
    }
}

#[test]
fn frames_arriving_while_a_composite_waits_are_processed_after_its_rest() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(2);
    });
    let ops = chain(3);
    let (late, behind_hint) = (obs_op(1), obs_op(2));
    let frames: Vec<Frame> = ops.iter().map(form_0).collect();
    let name: mx_core::EntityName = STATE.parse().expect("nom conforme");
    let hint = NameHint::new(mx_crypto::name_short_id(&name), name).expect("cohérent");
    let hint = encode_name_hint_frame(&hint, 200).expect("tient");

    let mut admitted = inserted_ids(&deliver_from(&mut engine, LinkId(1), composite(&frames)));
    deliver_from(&mut engine, LinkId(1), form_0(&late));
    let cut = deliver_from(
        &mut engine,
        LinkId(1),
        composite(&[hint, form_0(&behind_hint)]),
    );
    assert_eq!(cut.ingestions, vec![Ingestion::Deferred]);
    for at in 1..=4 {
        admitted.extend(inserted_ids(&tick(&mut engine, NOW.0 + at)));
    }

    let mut expected: Vec<OpId> = ops.iter().map(op_id).collect();
    expected.extend([op_id(&late), op_id(&behind_hint)]);
    assert_eq!(admitted, expected);
}

#[test]
fn a_composite_cut_after_a_failed_tick_queues_behind_the_frames_already_waiting() {
    // La composite neuve attend derrière les trames de son lien, sans passer devant.
    let cases = [(16, 0, 3, vec![4, 5, 6, 7]), (2, 1, 2, vec![5, 6, 7])];
    for (capacity, evictions, waiting, expected) in cases {
        let fail = Rc::new(Cell::new(false));
        let mut config = EngineConfig::default();
        config.frame_budget = FrameBudget(400);
        config.admission.verif_budget = refilled_each_ms(2);
        config.unverified_wait_capacity = NonZeroUsize::new(capacity).expect("non nul");
        let mut engine = Engine::with_access(
            FlakyStore::new(Rc::clone(&fail)),
            signer([0x09; 32]),
            registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
            config,
            mx_custody::StaticPolicy::unsecured(),
            AllowAll,
        );
        open_link(&mut engine, LinkId(1));
        let receive = |frame: Frame| Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: LinkId(1),
            frame,
            now: host(NOW),
        };
        let tick = |at: u64| Event::Tick {
            now: HostTime::new(UnixMillis(at), Millis(at)),
        };
        for offset in 1..=5 {
            engine
                .handle(receive(obs_frame(offset)))
                .expect("réception");
        }
        fail.set(true);
        assert!(engine.handle(tick(NOW.0 + 1)).is_err());
        fail.set(false);

        engine
            .handle(receive(composite(&[obs_frame(6), obs_frame(7)])))
            .expect("réception");

        assert_eq!(
            engine.metrics().levels().deferred_frames,
            waiting,
            "capacité {capacity}"
        );
        assert_eq!(engine.evicted(), evictions, "capacité {capacity}");
        let mut admitted = inserted_ids(&engine.handle(tick(NOW.0 + 2)).expect("tic"));
        admitted.extend(inserted_ids(&engine.handle(tick(NOW.0 + 3)).expect("tic")));
        assert_eq!(
            admitted,
            expected.into_iter().map(obs_id).collect::<Vec<_>>(),
            "capacité {capacity}"
        );
    }
}

#[test]
fn the_ops_a_cut_composite_already_processed_release_their_waiting_child_at_once() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(2);
    });
    let (parent, child) = parent_and_child(1);
    deliver_from(&mut engine, LinkId(1), form_0(&child));
    tick(&mut engine, NOW.0 + 1);

    let output = deliver_from(
        &mut engine,
        LinkId(1),
        composite(&[form_0(&parent), obs_frame(1)]),
    );

    assert_eq!(inserted_ids(&output), vec![op_id(&parent), op_id(&child)]);
    assert_eq!(deferred(&output), 1);
}

#[test]
fn a_neighbour_flooding_composites_over_the_budget_does_not_evict_another_neighbours_rest() {
    let mut engine = engine_with(|config| {
        config.admission.verif_budget = refilled_each_ms(2);
        config.unverified_wait_capacity = NonZeroUsize::new(3).expect("non nul");
    });
    let mut admitted = inserted_ids(&deliver_from(
        &mut engine,
        LinkId(2),
        composite(&[obs_frame(1), obs_frame(2)]),
    ));
    for offset in 10..30 {
        let flood = composite(&[obs_frame(offset), obs_frame(offset + 100)]);
        deliver_from(&mut engine, LinkId(1), flood);
    }
    assert_eq!(engine.evicted(), 18);
    assert_eq!(engine.metrics().levels().deferred_frames, 3);

    admitted.extend(inserted_ids(&tick(&mut engine, NOW.0 + 1)));

    // Le voisin qui inonde n'a que sa part : une vérification, sur sa plus ancienne trame gardée.
    assert_eq!(admitted, vec![obs_id(1), obs_id(2), obs_id(28)]);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn any_split_into_composites_admits_every_op_once_within_the_budget(
        sizes in prop::collection::vec(1_usize..=4, 1..4),
        budget in 1_usize..5,
    ) {
        let mut engine = engine_with(|config| {
            config.admission.verif_budget =
                refilled_each_ms(u32::try_from(2 * budget).expect("petit"));
        });
        let ops = chain(u64::try_from(sizes.iter().sum::<usize>()).expect("petit"));
        let mut frames = ops.iter().map(form_0);
        let mut admitted = Vec::new();
        let mut before = 0;
        let mut spent = 0;
        for size in sizes {
            let frame = composite(&frames.by_ref().take(size).collect::<Vec<_>>());
            admitted.extend(inserted_ids(&deliver_from(&mut engine, LinkId(1), frame)));
            spent = verifs(&engine) - before;
        }
        prop_assert!(spent <= u64::try_from(budget).expect("petit"));
        before = verifs(&engine);
        for at in 1..=ops.len() {
            admitted.extend(inserted_ids(&tick(&mut engine, NOW.0 + u64::try_from(at).expect("petit"))));
            prop_assert!(verifs(&engine) - before <= u64::try_from(budget).expect("petit"));
            before = verifs(&engine);
        }
        prop_assert_eq!(admitted, ops.iter().map(op_id).collect::<Vec<_>>());
    }
}
