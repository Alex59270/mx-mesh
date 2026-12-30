//! Juger la seule écriture reçue : ce que le nœud n'envoie pas pendant un recalcul, et la borne de
//! la liste des écritures bloquées.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Hlc, OpId, Operation, ParentPrefix, Priority, UnixMillis};
use mx_engine::{
    encode_parents_request_frame, Action, Engine, EngineConfig, Event, Ingestion, ParentsRequest,
};
use mx_ports::{AllowAll, Store};
use mx_store_mem::MemStore;

use crate::cut_parents::{
    blocked, copy_of, engine_on, evict, flash, inserted, key, one_place, parents, pile, put,
    receive, received, relaying, restarted, revocation, scene, sent_ids, tick, write, TestEngine,
    BASE, CAPTURED, FROM, HONEST, HORIZON, NODE_SEED, NOW, SECOND,
};
use crate::cut_parents_retained::{engine_with, ENTITIES};
use crate::support::{
    enrolment_op_by, host, name, open_link, registry_enrolling, revocation_op, sealed, set, signer,
    state_at, CountingStore, FlakyStore, ADMIN_SEED,
};

/// Recalcul étalé : une entité par `Tick`.
fn spread() -> TestEngine {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    Engine::with_access(
        MemStore::new(),
        signer(NODE_SEED),
        registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

/// Ce que le nœud émet pour une demande de parents. La réponse est choisie à la réception, avant
/// tout recalcul d'un `Tick` ; elle part au `Tick`.
fn asked<S: Store>(engine: &mut TestEngine<S>, ids: &[OpId]) -> Vec<Action> {
    let prefixes: Vec<ParentPrefix> = ids.iter().map(|id| id.prefix()).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("demande");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    let mut actions = received(engine, frame).actions;
    actions.extend(tick(engine).actions);
    actions
}

#[test]
fn no_blocked_write_leaves_before_its_entity_is_recalculated() {
    let mut engine = spread();
    open_link(&mut engine, FROM);
    let (valid, above) = scene(&mut engine, 13);
    revocation(&mut engine, HORIZON, 2_000);

    let actions = asked(&mut engine, &[valid, above]);
    let sent = sent_ids(&actions, FROM, engine.store());

    assert!(sent.contains(&valid), "la demande est bien servie");
    assert!(!sent.contains(&above));
}

#[test]
fn a_flash_child_of_a_blocked_write_is_not_relayed_before_the_recalculation() {
    let mut engine = spread();
    relaying(&mut engine);
    let (_, above) = scene(&mut engine, 13);
    revocation(&mut engine, HORIZON, 2_000);

    let output = receive(&mut engine, &flash(901, &[above]), HONEST);

    assert_eq!(
        sent_ids(&output.actions, SECOND, engine.store()),
        Vec::new()
    );
}

/// La révocation arrive sur un disque qui ne sert que `served` lectures.
#[test]
fn no_blocked_write_leaves_after_a_revocation_that_the_journal_cut_short() {
    for served in 0..96 {
        let store = FlakyStore::new(Rc::new(Cell::new(false)));
        let gets_left = Rc::clone(&store.gets_left);
        let mut engine = engine_on(store);
        open_link(&mut engine, FROM);
        let (valid, above) = scene(&mut engine, 13);
        let op = revocation_op(&key(CAPTURED), HORIZON, 2_000, Vec::new());
        gets_left.set(served);
        let frame = mx_engine::encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient");
        let _ = engine.handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(UnixMillis(NOW.0)),
        });
        gets_left.set(usize::MAX);
        let actions = asked(&mut engine, &[valid, above]);
        let sent = sent_ids(&actions, FROM, engine.store().inner()).contains(&above);

        // Envoyée : seulement si la révocation n'est pas appliquée, donc si elle est encore citée.
        if sent {
            let written = write(&mut engine);
            assert_eq!(parents(&engine, written), vec![above], "{served} lectures");
        }
    }
}

/// Une place d'entité : la liste des bloquées porte au plus 16 identifiants.
const LIMIT: u64 = 16;

/// Ce que donne une entité qui compte `before` bloquées à la révocation, puis en reçoit deux, le
/// nœud ne retenant qu'une entité. Vérifie que chaque bloquée est annoncée une fois et qu'aucune
/// ne part ; rend le nombre de lectures d'historique au relais d'une écriture saine ailleurs.
fn at_the_bound(before: u64) -> usize {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let registry = registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]);
    let mut engine = engine_with(store, registry, config);
    relaying(&mut engine);
    let other = state_at(HONEST, ENTITIES[1], BASE + 20, Vec::new(), set(b"w"));
    let other = inserted(&receive(&mut engine, &other, HONEST));
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 13, 100);
    let mut chain = Vec::new();
    for rank in 0..before {
        let under = *chain.last().unwrap_or(&top);
        chain.push(put(&mut engine, HONEST, 900 + rank, &[under]));
    }

    let mut noticed = blocked(&revocation(&mut engine, HORIZON, 2_000).actions);
    noticed.sort_unstable();
    let mut wanted = chain.clone();
    wanted.sort_unstable();
    assert_eq!(noticed, wanted, "les avis de la révocation");

    let child = |engine: &mut TestEngine<CountingStore>, under: OpId, offset: u64| {
        let output = receive(engine, &flash(offset, &[under]), HONEST);
        let id = inserted(&output);
        assert_eq!(blocked(&output.actions), vec![id], "avis à la réception");
        let sent = sent_ids(&output.actions, SECOND, &copy_of(engine.store()));
        assert_eq!(sent, Vec::new(), "relais");
        id
    };
    let first = child(&mut engine, *chain.last().expect("chaîne"), 950);

    reads.reset();
    let sane = Operation::new(
        name(ENTITIES[1]),
        vec![other],
        Hlc::from_raw(BASE + 960),
        key(HONEST),
        Priority::Flash,
        set(b"x"),
    )
    .expect("opération");
    let output = receive(&mut engine, &sane, HONEST);
    let read = reads.totals().2;
    let sent = sent_ids(&output.actions, SECOND, &copy_of(engine.store()));
    assert_eq!(sent, vec![inserted(&output)], "la saine part");

    let second = child(&mut engine, first, 970);
    let actions = asked(&mut engine, &[valid, chain[0], first, second]);
    let sent = sent_ids(&actions, FROM, &copy_of(engine.store()));
    assert!(sent.contains(&valid), "la demande est bien servie");
    for id in [chain[0], first, second] {
        assert!(!sent.contains(&id), "demande de parents");
    }
    read
}

/// La borne atteinte sans être dépassée : rien n'est relu ailleurs que pour l'état fusionné, que la
/// place unique ne garde pas, comme avec deux bloquées seulement.
#[test]
fn a_list_that_reaches_its_bound_reads_no_history_elsewhere() {
    assert_eq!(at_the_bound(LIMIT - 1), at_the_bound(1));
}

/// La réception qui dépasse la borne : aucun avis perdu, rien envoyé, et le journal est relu.
#[test]
fn a_reception_past_the_bound_loses_no_notice_and_sends_no_blocked_write() {
    assert!(at_the_bound(LIMIT) > at_the_bound(1));
}

/// La révocation qui dépasse la borne à elle seule.
#[test]
fn a_recalculation_past_the_bound_loses_no_notice_and_sends_no_blocked_write() {
    assert!(at_the_bound(LIMIT + 1) > at_the_bound(1));
}

/// Reçoit une écriture `Flash` posée sur `under` ; vérifie qu'elle est annoncée et ne part pas.
fn refused<S: Store>(engine: &mut TestEngine<S>, under: OpId) {
    let output = receive(engine, &flash(990, &[under]), HONEST);
    let id = inserted(&output);
    assert_eq!(blocked(&output.actions), vec![id], "avis");
    let sent = sent_ids(&output.actions, SECOND, &copy_of(engine.store()));
    assert_eq!(sent, Vec::new(), "relais");
    let actions = asked(engine, &[id]);
    let sent = sent_ids(&actions, FROM, &copy_of(engine.store()));
    assert!(!sent.contains(&id), "demande de parents");
}

#[test]
fn a_child_of_a_blocked_write_that_is_no_longer_retained_is_refused() {
    let mut engine = one_place(MemStore::new());
    relaying(&mut engine);
    let (_, above) = scene(&mut engine, 13);
    revocation(&mut engine, HORIZON, 2_000);
    evict(&mut engine);

    refused(&mut engine, above);
}

/// `cut` retirées posées sur une bloquée, puis la nouvelle écriture sur la dernière.
fn refused_over_cut_writes_over_a_blocked_one(cut: u64) {
    let mut engine = engine_on(MemStore::new());
    relaying(&mut engine);
    let (_, above) = scene(&mut engine, 13);
    let top = pile(&mut engine, above, cut, 910);
    revocation(&mut engine, HORIZON, 2_000);

    refused(&mut engine, top);
}

#[test]
fn a_write_over_one_cut_write_over_a_blocked_one_is_refused() {
    refused_over_cut_writes_over_a_blocked_one(1);
}

#[test]
fn a_write_over_twelve_cut_writes_over_a_blocked_one_is_refused() {
    refused_over_cut_writes_over_a_blocked_one(12);
}

#[test]
fn a_write_over_thirteen_cut_writes_over_a_blocked_one_is_refused() {
    refused_over_cut_writes_over_a_blocked_one(13);
}

#[test]
fn a_child_of_a_blocked_write_is_refused_after_a_restart() {
    let mut engine = engine_on(MemStore::new());
    let (_, above) = scene(&mut engine, 13);
    revocation(&mut engine, HORIZON, 2_000);
    let mut engine = restarted(engine.store());
    assert_eq!(
        blocked(&tick(&mut engine).actions),
        vec![above],
        "avis au démarrage"
    );
    relaying(&mut engine);

    refused(&mut engine, above);
}

/// La fille puis son parent bloqué attendent ensemble, la révocation arrivant entre les deux.
#[test]
fn a_write_that_waits_across_the_revocation_is_announced_and_not_sent() {
    let mut engine = engine_on(MemStore::new());
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 13, 100);
    let above = flash(900, &[top]);
    let above_id = crate::support::verified(&above, HONEST).id();
    let child = flash(901, &[above_id]);
    let child_id = crate::support::verified(&child, HONEST).id();
    let waiting = receive(&mut engine, &child, HONEST);
    assert!(
        !matches!(waiting.ingestions.as_slice(), [Ingestion::Inserted(_)]),
        "la fille attend son parent"
    );
    revocation(&mut engine, HORIZON, 2_000);

    let output = receive(&mut engine, &above, HONEST);

    let mut noticed = blocked(&output.actions);
    noticed.sort_unstable();
    let mut wanted = [above_id, child_id];
    wanted.sort_unstable();
    assert_eq!(noticed, wanted, "les deux avis");
    assert_eq!(
        sent_ids(&output.actions, SECOND, engine.store()),
        Vec::new()
    );
}

/// Le journal ne sert que `served` lectures à la réception d'une écriture posée sur treize
/// retirées : la juger les lit une à une.
#[test]
fn a_blocked_write_is_announced_and_never_sent_whatever_the_read_that_fails() {
    for served in 0..64 {
        let store = FlakyStore::new(Rc::new(Cell::new(false)));
        let gets_left = Rc::clone(&store.gets_left);
        let mut engine = one_place(store);
        relaying(&mut engine);
        let valid = put(&mut engine, HONEST, 10, &[]);
        let top = pile(&mut engine, valid, 13, 100);
        revocation(&mut engine, HORIZON, 2_000);
        evict(&mut engine);
        let child = flash(990, &[top]);
        let id = crate::support::verified(&child, HONEST).id();
        let frame = mx_engine::encode_envelope_frame(&sealed(&child, HONEST), 400).expect("tient");

        gets_left.set(served);
        let failed = engine.handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(NOW),
        });
        gets_left.set(usize::MAX);
        let mut actions = failed.map(|output| output.actions).unwrap_or_default();
        actions.extend(tick(&mut engine).actions);
        actions.extend(receive(&mut engine, &child, HONEST).actions);
        actions.extend(tick(&mut engine).actions);

        assert_eq!(blocked(&actions), vec![id], "{served} lectures");
        let sent = sent_ids(&actions, SECOND, engine.store().inner());
        assert_eq!(sent, Vec::new(), "{served} lectures");
    }
}

/// Une seconde clé, dont la révocation ajoute une retirée.
const OTHER: [u8; 32] = [0x0e; 32];

/// Recalcul étalé : 12 retirées après la première révocation, 13 après la seconde. L'entité n'est
/// pas signalée à 12 ; rien ne doit partir avant le `Tick` qui la recalcule à 13.
#[test]
fn a_write_that_a_second_revocation_blocks_is_not_sent_before_its_recalculation() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let registry = registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED), key(OTHER)]);
    let mut engine = engine_with(MemStore::new(), registry, config);
    open_link(&mut engine, FROM);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let first = put(&mut engine, OTHER, 60, &[valid]);
    let top = pile(&mut engine, first, 12, 100);
    let above = put(&mut engine, HONEST, 900, &[top]);
    let mut notices = blocked(&revocation(&mut engine, HORIZON, 2_000).actions);
    let actions = asked(&mut engine, &[above]);
    notices.extend(blocked(&actions));
    assert!(
        sent_ids(&actions, FROM, engine.store()).contains(&above),
        "à 12, elle part"
    );
    notices.extend(blocked(&tick(&mut engine).actions));
    assert_eq!(notices, Vec::new(), "à 12, aucun avis");

    let second = revocation_op(&key(OTHER), HORIZON, 3_000, Vec::new());
    notices.extend(blocked(&receive(&mut engine, &second, ADMIN_SEED).actions));
    assert_eq!(notices, Vec::new(), "le recalcul attend le `Tick`");
    let actions = asked(&mut engine, &[above]);

    assert!(!sent_ids(&actions, FROM, engine.store()).contains(&above));
    notices.extend(blocked(&actions));
    for _ in 0..4 {
        notices.extend(blocked(&tick(&mut engine).actions));
    }
    assert_eq!(notices, vec![above], "un avis, une fois");
}

/// Une clé enrôlée par un second administrateur, révoqué puis remplacé : ses écritures ne sont plus
/// retirées, et ce qu'elles bloquaient repart.
#[test]
fn a_write_that_a_new_enrolment_unblocks_is_sent_again() {
    const SECOND_ADMIN: [u8; 32] = [0xa2; 32];
    let admins = [key(ADMIN_SEED), key(SECOND_ADMIN)];
    let mut registry = mx_registry::Registry::new("t1", admins).expect("théâtre");
    for (admin, target) in [
        (ADMIN_SEED, NODE_SEED),
        (ADMIN_SEED, HONEST),
        (SECOND_ADMIN, CAPTURED),
    ] {
        let op = enrolment_op_by(admin, &key(target), 1_000);
        registry
            .admit(&crate::support::verified(&op, admin))
            .expect("enrôlement");
    }
    let mut engine = engine_with(MemStore::new(), registry, EngineConfig::default());
    open_link(&mut engine, FROM);
    let (_, above) = scene(&mut engine, 13);
    let revoked = revocation_op(&key(SECOND_ADMIN), 500, 2_000, Vec::new());
    let output = receive(&mut engine, &revoked, ADMIN_SEED);
    assert_eq!(blocked(&output.actions), vec![above], "bloquée d'abord");

    receive(
        &mut engine,
        &enrolment_op_by(ADMIN_SEED, &key(CAPTURED), 4_000),
        ADMIN_SEED,
    );

    let actions = asked(&mut engine, &[above]);
    assert!(sent_ids(&actions, FROM, engine.store()).contains(&above));
    let child = receive(&mut engine, &flash(990, &[above]), HONEST);
    inserted(&child);
    assert_eq!(blocked(&child.actions), Vec::new(), "aucun avis à tort");
}

const OBSERVED: &str = "/t1/c42/obs/track/7f3a";

/// Recalcul étalé, une entité par `Tick` : la clé révoquée a écrit sur deux entités, chacune
/// portant ensuite une écriture saine. Rend le nœud, son compteur, les deux saines dans l'ordre des
/// noms et une observation.
fn spread_over_two_entities() -> (
    TestEngine<CountingStore>,
    Rc<crate::support::Reads>,
    [OpId; 2],
    OpId,
) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let registry = registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]);
    let mut engine = engine_with(store, registry, config);
    open_link(&mut engine, FROM);
    let mut entities = [ENTITIES[0], ENTITIES[1]];
    entities.sort_by_key(|entity| name(entity));
    let sane = entities.map(|entity| {
        let mut add = |seed, offset: u64, on: Vec<OpId>| {
            let op = state_at(seed, entity, BASE + offset, on, set(b"w"));
            inserted(&receive(&mut engine, &op, seed))
        };
        let valid = add(HONEST, 10, Vec::new());
        let cut = add(CAPTURED, 100, vec![valid]);
        add(HONEST, 900, vec![cut])
    });
    let observed = state_at(HONEST, OBSERVED, BASE + 950, Vec::new(), set(b"o"));
    let observed = inserted(&receive(&mut engine, &observed, HONEST));
    revocation(&mut engine, HORIZON, 2_000);
    (engine, reads, sane, observed)
}

/// Demande `id` sans `Tick` : rend les historiques lus à la réception, après avoir vérifié que
/// l'écriture part.
fn history_reads_to_send(
    engine: &mut TestEngine<CountingStore>,
    reads: &crate::support::Reads,
    id: OpId,
) -> usize {
    let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    reads.reset();
    let mut actions = received(engine, frame).actions;
    let read = reads.totals().2;
    actions.extend(tick(engine).actions);
    assert!(sent_ids(&actions, FROM, &copy_of(engine.store())).contains(&id));
    read
}

/// Une observation n'est jamais bloquée : un recalcul pas fini ne la fait pas relire.
#[test]
fn an_observation_sent_during_a_spread_recalculation_reads_no_history() {
    let (mut engine, reads, _, observed) = spread_over_two_entities();

    assert_eq!(history_reads_to_send(&mut engine, &reads, observed), 0);
}

/// L'entité que le recalcul a passée et relue n'est plus à relire.
#[test]
fn a_send_from_an_entity_already_recalculated_reads_no_history() {
    let (mut engine, reads, [first, _], _) = spread_over_two_entities();
    tick(&mut engine);
    assert!(engine.awaiting_recalc() > 0, "le recalcul n'est pas fini");

    assert_eq!(history_reads_to_send(&mut engine, &reads, first), 0);
}

/// Les historiques lus à la réception d'une observation, après `blocked` écritures bloquées sur une
/// autre entité.
fn history_reads_of_an_observation(blocked_writes: u64) -> usize {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    let registry = registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]);
    let mut engine = engine_with(store, registry, config);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let mut under = pile(&mut engine, valid, 13, 100);
    for rank in 0..blocked_writes {
        under = put(&mut engine, HONEST, 900 + rank, &[under]);
    }
    revocation(&mut engine, HORIZON, 2_000);
    let op = state_at(HONEST, OBSERVED, BASE + 960, Vec::new(), set(b"o"));
    reads.reset();

    inserted(&receive(&mut engine, &op, HONEST));

    reads.totals().2
}

/// La liste des bloquées pleine fait relire une entité qui peut en porter, pas une observation.
#[test]
fn an_observation_received_with_a_full_list_reads_no_history() {
    assert_eq!(history_reads_of_an_observation(LIMIT + 1), 0);
}

/// Les opérations lues à la réception d'une écriture posée sur une écriture saine, `revoked`
/// disant si le nœud connaît une révocation.
fn gets_of_a_reception(revoked: bool) -> usize {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let valid = put(&mut engine, HONEST, 10, &[]);
    if revoked {
        revocation(&mut engine, HORIZON, 2_000);
    }
    reads.reset();

    put(&mut engine, HONEST, 900, &[valid]);

    reads.totals().0
}

/// Aucun parent retiré : la liste juge l'écriture reçue, sans relire ses parents.
#[test]
fn a_write_over_no_cut_write_is_judged_without_reading_its_parents_again() {
    assert_eq!(gets_of_a_reception(true), gets_of_a_reception(false));
}
