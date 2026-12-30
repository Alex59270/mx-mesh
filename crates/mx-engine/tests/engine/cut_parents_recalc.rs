//! Après une révocation, les avis ne se cherchent que pour les entités recalculées qui portent
//! plus de douze écritures retirées.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, OpId, Operation, Priority, UnixMillis};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, Event,
    LinkId, Output, ParentsRequest, ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::cut_parents::{
    inserted, key, parents, put, receive, revoke_at, sent_ids, write, TestEngine, BASE, CAPTURED,
    ENTITY, HONEST, HORIZON, NODE_SEED, NOW,
};
use crate::support::{
    enrolment_op_with_expiry, host, name, open_link, open_link_at, registry_enrolling,
    revocation_op, sealed, set, signer, state_at, stored_ops, verified, CountingStore, FlakyStore,
    ADMIN_SEED,
};

const SECOND_CAPTURED: [u8; 32] = [0x0d; 32];
const EXPIRED: [u8; 32] = [0x0f; 32];
const FROM: LinkId = LinkId(7);
const SECOND: LinkId = LinkId(8);
/// Une écriture du nœud, ailleurs, que rien ne bloque.
const ELSEWHERE: &str = "/t1/c42/state/track/9999";

fn registry() -> Registry {
    registry_enrolling(&[NODE_SEED, HONEST, CAPTURED, SECOND_CAPTURED].map(key))
}

fn node_on<S: Store>(
    store: S,
    registry: Registry,
    budget: Option<usize>,
    policy: StaticPolicy,
) -> TestEngine<S> {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = budget.and_then(NonZeroUsize::new);
    Engine::with_access(store, signer(NODE_SEED), registry, config, policy, AllowAll)
}

fn chain<S: Store>(
    engine: &mut TestEngine<S>,
    seed: [u8; 32],
    under: OpId,
    len: u64,
    offset: u64,
) -> OpId {
    (0..len).fold(under, |on, rank| put(engine, seed, offset + rank, &[on]))
}

fn notices(actions: &[Action], of: OpId) -> usize {
    actions
        .iter()
        .filter(|action| matches!(action, Action::WriteBlocked { op, .. } if *op == of))
        .count()
}

/// Listes d'écritures lues par la révocation sur une chaîne de douze retirées, `expired` ajoutant
/// à côté une écriture que la seule expiration exclut.
fn lists_over_twelve(expired: bool) -> usize {
    let mut registry = registry();
    let enrolment = enrolment_op_with_expiry(&key(EXPIRED), 1_000, BASE + 500);
    registry
        .admit(&verified(&enrolment, ADMIN_SEED))
        .expect("enrôlement");
    let mut store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    if expired {
        let late = state_at(EXPIRED, ENTITY, BASE + 600, Vec::new(), b"e".to_vec());
        store.insert(verified(&late, EXPIRED)).expect("insertion");
    }
    let mut engine = node_on(store, registry, None, StaticPolicy::unsecured());
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = chain(&mut engine, CAPTURED, valid, 12, 100);
    put(&mut engine, HONEST, 900, &[top]);
    reads.reset();

    revoke_at(&mut engine, CAPTURED, HORIZON, 2_000);

    reads.totals().2
}

/// Une liste pour le recalcul, aucune pour les avis.
#[test]
fn twelve_cut_writes_are_not_read_again_for_notices() {
    assert_eq!(lists_over_twelve(false), 1);
}

#[test]
fn an_expired_write_is_not_counted_with_the_cut_ones() {
    assert_eq!(lists_over_twelve(true), 1);
}

#[test]
fn the_cut_writes_of_two_revoked_keys_are_counted_together() {
    let mut engine = node_on(MemStore::new(), registry(), None, StaticPolicy::unsecured());
    let valid = put(&mut engine, HONEST, 10, &[]);
    let low = chain(&mut engine, CAPTURED, valid, 6, 100);
    let top = chain(&mut engine, SECOND_CAPTURED, low, 7, 200);
    let above = put(&mut engine, HONEST, 900, &[top]);
    revoke_at(&mut engine, CAPTURED, HORIZON, 2_000);
    let second = revocation_op(&key(SECOND_CAPTURED), HORIZON, 2_001, Vec::new());

    let output = receive(&mut engine, &second, ADMIN_SEED);

    assert_eq!(notices(&output.actions, above), 1);
}

// Recalcul étalé : la seconde révocation arrive dans le même événement, juste après le recalcul
// d'une entité qui portait six retirées et en porte alors treize.

struct Scene<S: Store> {
    engine: TestEngine<S>,
    valid: OpId,
    /// L'écriture que la seconde révocation bloque.
    above: OpId,
}

/// `fillers` entités de la seconde clé, avant [`ENTITY`] dans l'ordre des noms. Puis `V`, 6
/// écritures de la première clé, 7 de la seconde, et `X`, d'une clé honnête ou, avec `mine`, du
/// nœud, qui la garde chez un voisin. `links` : deux liens, `Flash` relayé sur le second. Puis la
/// première révocation : rien n'est encore recalculé.
fn scene<S: Store>(store: S, fillers: u64, budget: usize, mine: bool, links: bool) -> Scene<S> {
    let policy = if mine {
        StaticPolicy::with_retransmit(
            key(NODE_SEED),
            [key(HONEST)],
            GuardFactor::new(1),
            RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
        )
        .expect("politique de garde valide")
    } else {
        StaticPolicy::unsecured()
    };
    let mut engine = node_on(store, registry(), Some(budget), policy);
    if mine {
        open_link_at(&mut engine, SECOND, NodeId(key(HONEST).0), NOW);
    } else if links {
        open_link(&mut engine, FROM);
        open_link(&mut engine, SECOND);
        engine.set_link_flash_relay(SECOND, true);
    }
    for rank in 0..fillers {
        let entity = format!("/t1/c42/state/track/{rank:04x}");
        let value = b"f".to_vec();
        let op = state_at(
            SECOND_CAPTURED,
            &entity,
            BASE + 300 + rank,
            Vec::new(),
            value,
        );
        receive(&mut engine, &op, SECOND_CAPTURED);
    }
    let valid = put(&mut engine, HONEST, 10, &[]);
    let low = chain(&mut engine, CAPTURED, valid, 6, 100);
    let top = chain(&mut engine, SECOND_CAPTURED, low, 7, 200);
    let above = if mine {
        write(&mut engine)
    } else {
        put(&mut engine, HONEST, 900, &[top])
    };
    revoke_at(&mut engine, CAPTURED, HORIZON, 2_000);
    Scene {
        engine,
        valid,
        above,
    }
}

/// Une trame composite : une copie de `V`, déjà tenue, qui fait recalculer son entité sans la
/// noter comme une réception neuve, puis la seconde révocation.
fn composite(valid: OpId) -> Frame {
    let value = 10u64.to_be_bytes().to_vec();
    let copy = state_at(HONEST, ENTITY, BASE + 10, Vec::new(), value);
    assert_eq!(verified(&copy, HONEST).id(), valid);
    let second = revocation_op(&key(SECOND_CAPTURED), HORIZON, 2_001, Vec::new());
    let mut bytes = vec![0x02];
    for (op, seed) in [(&copy, HONEST), (&second, ADMIN_SEED)] {
        let single = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
        let (tag, body) = single.bytes.split_first().expect("étiquette");
        bytes.push(*tag);
        bytes.extend_from_slice(&u16::try_from(body.len()).expect("court").to_be_bytes());
        bytes.extend_from_slice(body);
    }
    Frame { bytes }
}

fn frame_event(frame: Frame) -> Event {
    Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame,
        now: host(NOW),
    }
}

fn tick_at(millis: u64) -> Event {
    Event::Tick {
        now: host(UnixMillis(NOW.0 + millis)),
    }
}

/// La trame composite, et les avis de `X` qu'elle rend.
fn second_revocation<S: Store>(scene: &mut Scene<S>) -> usize {
    let frame = composite(scene.valid);
    let output = scene.engine.handle(frame_event(frame)).expect("composite");
    assert_eq!(output.ingestions.len(), 2, "{:?}", output.ingestions);
    notices(&output.actions, scene.above)
}

/// L'avis vient au tic qui recalcule l'entité : au plus tard le `⌈(fillers + 1) / budget⌉`-ième,
/// les entités de la seconde clé étant recalculées `budget` par tic dans l'ordre des noms.
#[test]
fn the_notice_comes_once_at_the_tick_that_recalculates_the_entity() {
    for (fillers, budget, tick) in [(0, 1, 1), (5, 1, 6), (5, 2, 3)] {
        let mut s = scene(MemStore::new(), fillers, budget, false, false);
        assert_eq!(second_revocation(&mut s), 0);

        let ticks: Vec<usize> = (1..=20)
            .map(|turn| {
                let output = s.engine.handle(tick_at(turn)).expect("tic");
                notices(&output.actions, s.above)
            })
            .collect();

        let mut expected = vec![0; 20];
        expected[tick - 1] = 1;
        assert_eq!(ticks, expected, "{fillers} entités, budget {budget}");
        // Une réception ensuite fait relire l'entité : l'avis ne repart pas.
        let op = state_at(HONEST, ENTITY, BASE + 903, vec![s.valid], b"z".to_vec());
        let output = receive(&mut s.engine, &op, HONEST);
        assert_eq!(notices(&output.actions, s.above), 0);
    }
}

fn copy_of<S: Store>(held: &S) -> MemStore {
    let mut all = MemStore::new();
    for op in stored_ops(held) {
        all.insert(op).expect("insertion");
    }
    all
}

#[test]
fn a_write_that_waits_for_its_notice_is_not_given_on_request() {
    let mut s = scene(MemStore::new(), 5, 1, false, true);
    second_revocation(&mut s);
    let ready = || Event::LinkReady {
        link: FROM,
        bytes: ReleasedBytes(1 << 20),
        now: host(NOW),
    };
    s.engine.handle(ready()).expect("LinkReady");
    let mut given = |id: OpId| {
        let request = ParentsRequest::new(vec![id.prefix()], Vec::new()).expect("demande");
        let frame = encode_parents_request_frame(&request, 200).expect("tient");
        let mut actions = s
            .engine
            .handle(frame_event(frame))
            .expect("demande")
            .actions;
        actions.extend(s.engine.handle(ready()).expect("LinkReady").actions);
        sent_ids(&actions, FROM, &copy_of(s.engine.store())).contains(&id)
    };

    // `X` d'abord ; `V` ensuite montre que la voie sert.
    assert_eq!((given(s.above), given(s.valid)), (false, true));
    assert!(s.engine.awaiting_recalc() > 0);
}

#[test]
fn a_write_that_waits_for_its_notice_is_not_cited() {
    let mut s = scene(MemStore::new(), 5, 1, false, false);
    second_revocation(&mut s);

    let written = write(&mut s.engine);

    assert_eq!(parents(&s.engine, written), vec![s.valid]);
}

fn flash(offset: u64, on: OpId) -> Operation {
    Operation::new(
        name(ENTITY),
        vec![on],
        Hlc::from_raw(BASE + offset),
        key(HONEST),
        Priority::Flash,
        set(b"x"),
    )
    .expect("opération")
}

#[test]
fn nothing_over_a_write_that_waits_for_its_notice_is_relayed() {
    let mut s = scene(MemStore::new(), 5, 1, false, true);
    second_revocation(&mut s);
    let mut relayed = |op: Operation| {
        let output = receive(&mut s.engine, &op, HONEST);
        let sent = sent_ids(&output.actions, SECOND, &copy_of(s.engine.store()));
        (sent.contains(&inserted(&output)), sent.contains(&s.above))
    };

    assert_eq!(relayed(flash(901, s.above)), (false, false));
    // Le relais marche : posée sur `V`, la suivante part.
    assert_eq!(relayed(flash(902, s.valid)), (true, false));
}

/// Un voisin vide qui connaît les deux révocations reçoit `V` et pas `X`.
#[test]
fn reconciliation_does_not_send_a_write_that_waits_for_its_notice() {
    let mut s = scene(MemStore::new(), 5, 1, false, false);
    second_revocation(&mut s);
    let mut peer = node_on(MemStore::new(), registry(), None, StaticPolicy::unsecured());
    revoke_at(&mut peer, CAPTURED, HORIZON, 2_000);
    revoke_at(&mut peer, SECOND_CAPTURED, HORIZON, 2_001);
    let up = || Event::LinkUp {
        link: FROM,
        now: host(NOW),
    };
    let mut from_node = s.engine.handle(up()).expect("lien").actions;
    let mut from_peer = peer.handle(up()).expect("lien").actions;
    let mut sent = Vec::new();
    for _ in 0..200 {
        sent.extend(sent_ids(&from_node, FROM, &copy_of(s.engine.store())));
        let (mut next_node, mut next_peer) = (Vec::new(), Vec::new());
        for (actions, mine) in [(from_node, true), (from_peer, false)] {
            for action in actions {
                let Action::Send { frame, .. } = action else {
                    continue;
                };
                let ready = Event::LinkReady {
                    link: FROM,
                    bytes: ReleasedBytes(frame.bytes.len()),
                    now: host(NOW),
                };
                if mine {
                    next_node.extend(s.engine.handle(ready).expect("LinkReady").actions);
                    next_peer.extend(peer.handle(frame_event(frame)).expect("pair").actions);
                } else {
                    next_peer.extend(peer.handle(ready).expect("LinkReady").actions);
                    next_node.extend(s.engine.handle(frame_event(frame)).expect("nœud").actions);
                }
            }
        }
        (from_node, from_peer) = (next_node, next_peer);
    }

    assert!(s.engine.awaiting_recalc() > 0);
    assert!(sent.contains(&s.valid) && !sent.contains(&s.above));
}

#[test]
fn a_write_that_waits_for_its_notice_is_not_retransmitted() {
    let mut s = scene(MemStore::new(), 5, 1, true, false);
    let other = mx_ports::LocalWrite {
        entity: name(ELSEWHERE),
        priority: Priority::Routine,
        payload: set(b"o"),
    };
    let other = Event::LocalWrite {
        write: other,
        now: host(NOW),
    };
    let control = inserted(&s.engine.handle(other).expect("écriture"));
    second_revocation(&mut s);
    // Ce que le montage a envoyé est parti : le lien est libre.
    let ready = Event::LinkReady {
        link: SECOND,
        bytes: ReleasedBytes(1 << 20),
        now: host(NOW),
    };
    let mut actions = s.engine.handle(ready).expect("LinkReady").actions;
    for round in 1..=20u64 {
        let millis = round * 5_000;
        let output: Output = s.engine.handle(tick_at(millis)).expect("tic");
        for action in &output.actions {
            if let Action::Send { frame, .. } = action {
                let ready = Event::LinkReady {
                    link: SECOND,
                    bytes: ReleasedBytes(frame.bytes.len()),
                    now: host(UnixMillis(NOW.0 + millis)),
                };
                actions.extend(s.engine.handle(ready).expect("LinkReady").actions);
            }
        }
        actions.extend(output.actions);
    }

    let sent = sent_ids(&actions, SECOND, &copy_of(s.engine.store()));

    assert!(sent.contains(&control) && !sent.contains(&s.above));
}

/// Les avis de `X` au premier tic d'un nœud redémarré sur le journal, et au suivant.
fn after_a_restart(held: &MemStore, above: OpId) -> [usize; 2] {
    let mut registry = registry();
    for (seed, hlc) in [(CAPTURED, 2_000), (SECOND_CAPTURED, 2_001)] {
        let op = revocation_op(&key(seed), HORIZON, hlc, Vec::new());
        registry
            .admit(&verified(&op, ADMIN_SEED))
            .expect("révocation");
    }
    let mut engine = node_on(copy_of(held), registry, None, StaticPolicy::unsecured());
    [100, 101].map(|millis| {
        let output = engine.handle(tick_at(millis)).expect("tic");
        notices(&output.actions, above)
    })
}

/// Le disque tombe après `served` lectures pendant la trame composite (`at` nul) ou pendant le tic
/// `at`. Rend si l'événement a échoué, les avis de `X` une fois le disque sain, puis ceux d'un
/// nœud redémarré juste après la panne.
fn with_a_failing_disk(at: u64, served: usize) -> (bool, usize, [usize; 2]) {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let gets = Rc::clone(&store.gets_left);
    let mut s = scene(store, 5, 1, false, false);
    let above = s.above;
    let frame = composite(s.valid);
    let mut events = vec![frame_event(frame.clone())];
    events.extend((1..=at).map(tick_at));
    let failing = events.pop().expect("au moins la trame");
    let mut total = 0;
    for event in events {
        total += notices(&s.engine.handle(event).expect("sain").actions, above);
    }
    gets.set(served);
    let output = s.engine.handle(failing);
    gets.set(usize::MAX);
    let failed = output.is_err();
    total += output.map_or(0, |output| notices(&output.actions, above));
    let restarted = after_a_restart(s.engine.store().inner(), above);
    // Le voisin renvoie la trame, puis les tics finissent le recalcul.
    let mut rest = vec![frame_event(frame)];
    rest.extend((30..50).map(tick_at));
    for event in rest {
        total += notices(&s.engine.handle(event).expect("sain").actions, above);
    }
    (failed, total, restarted)
}

#[test]
fn a_journal_that_fails_while_the_notice_waits_neither_loses_nor_repeats_it() {
    for at in [0, 1, 5, 6] {
        let mut failures = 0;
        for served in 0..96 {
            let (failed, total, restarted) = with_a_failing_disk(at, served);
            failures += usize::from(failed);
            assert_eq!(
                (total, restarted),
                (1, [1, 0]),
                "tic {at}, {served} lectures"
            );
        }
        assert!(failures > 0, "tic {at}");
    }
}
