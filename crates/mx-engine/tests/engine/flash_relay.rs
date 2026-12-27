//! Relais à la réception d'une opération `Flash` ordinaire, réglé lien par lien.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{Hlc, NodeId, Operation, Priority, UnixMillis};
use mx_crypto::{op_id, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_envelope_frame, Action, Engine, EngineConfig, EngineError, Event,
    FrameBody, FrameBudget, Ingestion, LinkId, Output,
};
use mx_ports::{AllowAll, Frame, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    acl_grant_op, host, name, open_link, read_sent_all, registry_enrolling, revocation_op, sealed,
    set, signer, FlakyStore, Observer, ADMIN_SEED, REFERENCE_HLC,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const NODE_SEED: [u8; 32] = [0x09; 32];
const AUTHOR_SEED: [u8; 32] = [0x0b; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(1);
const OTHER: LinkId = LinkId(2);
const THIRD: LinkId = LinkId(3);
const STATE: &str = "/t1/c42/state/alert/1";
const OBS: &str = "/t1/c42/obs/alert/1";

fn engine_with(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    engine_on(MemStore::new(), configure)
}

fn engine_on<S: Store>(
    store: S,
    configure: impl FnOnce(&mut EngineConfig),
) -> Engine<S, Ed25519Signer, AllowAll> {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    // Aucun `LinkReady` dans ces tests : un crédit s'épuiserait.
    config.link_credit_frames = None;
    configure(&mut config);
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry_enrolling(&[signer(AUTHOR_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// Un nœud à trois liens ouverts.
fn linked(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut engine = engine_with(configure);
    for link in [FROM, OTHER, THIRD] {
        open_link(&mut engine, link);
    }
    engine
}

fn written(entity: &str, priority: Priority, hlc: u64) -> Operation {
    Operation::new(
        name(entity),
        Vec::new(),
        Hlc::from_raw(hlc),
        signer(AUTHOR_SEED).public_key(),
        priority,
        set(b"incendie"),
    )
    .expect("sans parent")
}

fn flash() -> Operation {
    written(STATE, Priority::Flash, REFERENCE_HLC)
}

fn receive(engine: &mut TestEngine, from: LinkId, op: &Operation) -> Output {
    try_receive(engine, from, op, AUTHOR_SEED).expect("réception")
}

fn try_receive<S: Store>(
    engine: &mut Engine<S, Ed25519Signer, AllowAll>,
    from: LinkId,
    op: &Operation,
    seed: [u8; 32],
) -> Result<Output, EngineError> {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine.handle(Event::FrameReceived {
        from,
        peer: NodeId([0; 32]),
        frame,
        now: host(NOW),
    })
}

/// Liens sur lesquels `output` porte l'opération `op`.
fn carried_to(engine: &TestEngine, output: &Output, op: &Operation) -> Vec<LinkId> {
    carried_from(engine.store(), output, op)
}

fn carried_from(store: &MemStore, output: &Output, op: &Operation) -> Vec<LinkId> {
    let observer = Observer {
        keys: vec![
            signer(ADMIN_SEED).public_key(),
            signer(AUTHOR_SEED).public_key(),
        ],
        names: vec![name(STATE), name(OBS)],
        store,
    };
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { to, frame }
                if !matches!(
                    decode_frame(frame),
                    Ok(FrameBody::RegistryFingerprint(_) | FrameBody::ParentsRequest(_))
                ) =>
            {
                read_sent_all(frame, &observer)
                    .iter()
                    .any(|sent| op_id(sent.op()) == op_id(op))
                    .then_some(*to)
            }
            _ => None,
        })
        .collect()
}

fn inserted(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)])
}

#[test]
fn a_new_flash_operation_leaves_at_once_on_the_links_that_relay_it() {
    let mut engine = linked(|_| {});
    engine.set_link_flash_relay(OTHER, true);

    let output = receive(&mut engine, FROM, &flash());

    assert!(inserted(&output));
    assert_eq!(carried_to(&engine, &output, &flash()), [OTHER]);
}

/// Un nœud à trois liens ouverts qui relaient tous `Flash`.
fn relaying(configure: impl FnOnce(&mut EngineConfig)) -> TestEngine {
    let mut engine = linked(configure);
    for link in [FROM, OTHER, THIRD] {
        engine.set_link_flash_relay(link, true);
    }
    engine
}

#[test]
fn nothing_is_relayed_on_a_link_left_alone() {
    let mut engine = linked(|_| {});

    let output = receive(&mut engine, FROM, &flash());

    assert!(inserted(&output));
    assert!(carried_to(&engine, &output, &flash()).is_empty());
    for link in [FROM, OTHER, THIRD] {
        assert!(!engine.link_flash_relay(link));
    }
}

#[test]
fn nothing_goes_back_to_the_link_it_came_from() {
    let mut engine = relaying(|_| {});

    let output = receive(&mut engine, OTHER, &flash());

    assert_eq!(carried_to(&engine, &output, &flash()), [FROM, THIRD]);
}

#[test]
fn the_setting_survives_link_down_and_can_be_turned_off() {
    let mut engine = linked(|_| {});
    engine.set_link_flash_relay(OTHER, true);
    engine
        .handle(Event::LinkDown { link: OTHER })
        .expect("LinkDown");
    open_link(&mut engine, OTHER);
    assert!(engine.link_flash_relay(OTHER));
    assert!(!engine.link_flash_relay(THIRD));
    let output = receive(&mut engine, FROM, &flash());
    assert_eq!(carried_to(&engine, &output, &flash()), [OTHER]);

    engine.set_link_flash_relay(OTHER, false);

    assert!(!engine.link_flash_relay(OTHER));
    let next = written("/t1/c42/state/alert/1", Priority::Flash, REFERENCE_HLC + 1);
    let output = receive(&mut engine, FROM, &next);
    assert!(inserted(&output));
    assert!(carried_to(&engine, &output, &next).is_empty());
}

#[test]
fn immediate_and_routine_operations_are_never_relayed() {
    for entity in [STATE, OBS] {
        for priority in [Priority::Immediate, Priority::Routine] {
            let mut engine = relaying(|_| {});
            let op = written(entity, priority, REFERENCE_HLC);

            let mut output = receive(&mut engine, FROM, &op);
            assert!(inserted(&output));
            // Un `Tick` vide les files : rien n'y attend non plus.
            let ticked = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
            output.actions.extend(ticked.actions);

            assert!(
                carried_to(&engine, &output, &op).is_empty(),
                "{entity} {priority:?}"
            );
        }
    }
}

#[test]
fn a_flash_observation_is_relayed_and_an_older_one_is_not() {
    let mut engine = relaying(|_| {});
    let latest = written(OBS, Priority::Flash, REFERENCE_HLC + 1);
    let output = receive(&mut engine, FROM, &latest);
    assert_eq!(carried_to(&engine, &output, &latest), [OTHER, THIRD]);

    let older = written(OBS, Priority::Flash, REFERENCE_HLC);
    let output = receive(&mut engine, OTHER, &older);

    assert!(!inserted(&output));
    assert!(carried_to(&engine, &output, &older).is_empty());
}

#[test]
fn an_operation_already_stored_is_not_relayed_again() {
    let mut engine = relaying(|_| {});
    receive(&mut engine, FROM, &flash());

    let again = receive(&mut engine, OTHER, &flash());

    assert!(matches!(
        again.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert!(carried_to(&engine, &again, &flash()).is_empty());
}

#[test]
fn a_leaf_relays_no_flash_operation() {
    let mut engine = relaying(|config| config.leaf = true);

    let output = receive(&mut engine, FROM, &flash());

    assert!(inserted(&output));
    assert!(carried_to(&engine, &output, &flash()).is_empty());
}

fn revoke_author(engine: &mut TestEngine) {
    let author = signer(AUTHOR_SEED).public_key();
    let op = revocation_op(&author, REFERENCE_HLC - 1, REFERENCE_HLC, Vec::new());
    let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
    let output = engine
        .handle(Event::FrameReceived {
            from: FROM,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("révocation");
    assert!(inserted(&output));
}

#[test]
fn a_revoked_write_is_not_relayed() {
    let mut engine = relaying(|_| {});
    revoke_author(&mut engine);

    let output = receive(&mut engine, FROM, &flash());

    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Refused(_)]
    ));
    assert!(carried_to(&engine, &output, &flash()).is_empty());
}

/// La file d'un lien n'est pas refiltrée : ce qui y attend avant la révocation part ensuite.
#[test]
fn a_relay_already_queued_leaves_even_if_its_author_is_revoked_meanwhile() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    let fingerprint = link_up(&mut engine, OTHER);
    engine.set_link_flash_relay(OTHER, true);
    let held = receive(&mut engine, FROM, &flash());
    assert!(carried_to(&engine, &held, &flash()).is_empty());
    revoke_author(&mut engine);

    let released = hear(&mut engine, OTHER, fingerprint);

    assert_eq!(carried_to(&engine, &released, &flash()), [OTHER]);
}

fn link_up(engine: &mut TestEngine, link: LinkId) -> Frame {
    let output = engine
        .handle(Event::LinkUp {
            link,
            now: host(NOW),
        })
        .expect("LinkUp");
    let [Action::Send { frame, .. }] = output.actions.as_slice() else {
        panic!("empreinte attendue, obtenu {:?}", output.actions);
    };
    frame.clone()
}

fn hear(engine: &mut TestEngine, from: LinkId, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

#[test]
fn a_relayed_operation_waits_for_the_bootstrap_of_its_link() {
    let mut engine = engine_with(|_| {});
    open_link(&mut engine, FROM);
    let fingerprint = link_up(&mut engine, OTHER);
    engine.set_link_flash_relay(OTHER, true);

    let held = receive(&mut engine, FROM, &flash());
    assert!(carried_to(&engine, &held, &flash()).is_empty());

    let released = hear(&mut engine, OTHER, fingerprint);
    assert_eq!(carried_to(&engine, &released, &flash()), [OTHER]);
}

#[test]
fn a_link_too_narrow_for_the_operation_is_skipped_without_error() {
    let mut engine = relaying(|_| {});
    engine.set_link_frame_budget(OTHER, FrameBudget(40));

    let output = receive(&mut engine, FROM, &flash());

    assert_eq!(carried_to(&engine, &output, &flash()), [THIRD]);
}

#[test]
fn a_flash_operation_admitted_after_waiting_for_its_parent_is_relayed() {
    let mut engine = relaying(|_| {});
    let parent = written(STATE, Priority::Routine, REFERENCE_HLC);
    let child = Operation::new(
        name(STATE),
        vec![op_id(&parent)],
        Hlc::from_raw(REFERENCE_HLC + 1),
        parent.author(),
        Priority::Flash,
        set(b"eteint"),
    )
    .expect("un parent");
    let waiting = receive(&mut engine, OTHER, &child);
    assert!(carried_to(&engine, &waiting, &child).is_empty());

    let output = receive(&mut engine, FROM, &parent);

    assert_eq!(
        carried_to(&engine, &output, &child),
        [FROM, THIRD],
        "le lien d'origine de l'enfant est OTHER"
    );
    assert!(carried_to(&engine, &output, &parent).is_empty());
}

type FlakyEngine = Engine<FlakyStore, Ed25519Signer, AllowAll>;

/// Trois liens ouverts sur un journal qu'on peut mettre en panne, `OTHER` relayant `Flash`.
fn flaky() -> (FlakyEngine, Rc<Cell<bool>>, Rc<Cell<bool>>) {
    let fail_insert = Rc::new(Cell::new(false));
    let store = FlakyStore::new(Rc::clone(&fail_insert));
    let fail_get = Rc::clone(&store.fail_get);
    let mut engine = engine_on(store, |_| {});
    for link in [FROM, OTHER, THIRD] {
        open_link(&mut engine, link);
    }
    engine.set_link_flash_relay(OTHER, true);
    (engine, fail_insert, fail_get)
}

fn published(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)))
        .count()
}

fn stored_in(engine: &FlakyEngine, op: &Operation) -> bool {
    engine
        .store()
        .inner()
        .get(&op_id(op))
        .expect("lecture")
        .is_some()
}

#[test]
fn a_failing_read_after_the_insertion_loses_neither_the_update_nor_the_relay() {
    let (mut engine, _, fail_get) = flaky();
    let op = written(OBS, Priority::Flash, REFERENCE_HLC);

    fail_get.set(true);
    let first = try_receive(&mut engine, FROM, &op, AUTHOR_SEED).map(|output| {
        (
            inserted(&output),
            published(&output),
            carried_from(engine.store().inner(), &output, &op),
        )
    });
    let stored = stored_in(&engine, &op);
    fail_get.set(false);
    let again = try_receive(&mut engine, THIRD, &op, AUTHOR_SEED).expect("réception");
    let again = (
        matches!(again.ingestions.as_slice(), [Ingestion::AlreadyPresent(_)]),
        published(&again),
    );

    assert_eq!(
        (format!("{first:?}"), stored, again),
        (
            format!("{:?}", Ok::<_, EngineError>((true, 1, vec![OTHER]))),
            true,
            (true, 0)
        )
    );
}

#[test]
fn a_failing_read_does_not_stop_the_relay_of_a_registry_operation() {
    let (mut engine, _, fail_get) = flaky();
    // Sous `AllowAll`, un octroi n'entraîne aucun recalcul : seul le relais aurait à relire.
    let op = acl_grant_op(&signer(AUTHOR_SEED).public_key(), "c42/obs", REFERENCE_HLC);

    fail_get.set(true);
    let output = try_receive(&mut engine, FROM, &op, ADMIN_SEED).expect("réception");

    assert!(inserted(&output));
    assert_eq!(
        carried_from(engine.store().inner(), &output, &op),
        [OTHER, THIRD]
    );
}

#[test]
fn a_failing_insertion_is_an_error_and_the_next_reception_publishes_and_relays() {
    let (mut engine, fail_insert, _) = flaky();
    let op = written(OBS, Priority::Flash, REFERENCE_HLC);

    fail_insert.set(true);
    let failed = try_receive(&mut engine, FROM, &op, AUTHOR_SEED);
    assert!(matches!(failed, Err(EngineError::Store(_))), "{failed:?}");
    assert!(!stored_in(&engine, &op));
    fail_insert.set(false);
    let output = try_receive(&mut engine, THIRD, &op, AUTHOR_SEED).expect("réception");

    assert!(inserted(&output));
    assert_eq!(published(&output), 1);
    assert_eq!(
        carried_from(engine.store().inner(), &output, &op),
        [OTHER],
        "rien de la réception en échec ne reste en file"
    );
}

/// Limite connue : la lecture échoue après la mise en file, donc le relais part plus tard alors
/// que le `Publish` est perdu. Une correction doit changer ce test sciemment.
#[test]
fn known_limit_a_read_failing_after_the_queueing_loses_the_publish_but_still_relays() {
    let (mut engine, _, fail_get) = flaky();
    let waiting = Operation::new(
        name(STATE),
        vec![op_id(&written(STATE, Priority::Routine, REFERENCE_HLC))],
        Hlc::from_raw(REFERENCE_HLC + 1),
        signer(AUTHOR_SEED).public_key(),
        Priority::Routine,
        set(b"eteint"),
    )
    .expect("un parent");
    let parked = try_receive(&mut engine, THIRD, &waiting, AUTHOR_SEED).expect("réception");
    assert!(matches!(
        parked.ingestions.as_slice(),
        [Ingestion::AwaitingParents { .. }]
    ));
    let op = written(OBS, Priority::Flash, REFERENCE_HLC);

    fail_get.set(true);
    let failed = try_receive(&mut engine, FROM, &op, AUTHOR_SEED);
    assert!(matches!(failed, Err(EngineError::Store(_))), "{failed:?}");
    assert!(stored_in(&engine, &op));
    fail_get.set(false);

    let again = try_receive(&mut engine, THIRD, &op, AUTHOR_SEED).expect("réception");
    assert!(matches!(
        again.ingestions.as_slice(),
        [Ingestion::AlreadyPresent(_)]
    ));
    assert_eq!(published(&again), 0);
    assert!(carried_from(engine.store().inner(), &again, &op).is_empty());

    let ticked = engine.handle(Event::Tick { now: host(NOW) }).expect("Tick");
    assert_eq!(published(&ticked), 0);
    assert_eq!(carried_from(engine.store().inner(), &ticked, &op), [OTHER]);
}
