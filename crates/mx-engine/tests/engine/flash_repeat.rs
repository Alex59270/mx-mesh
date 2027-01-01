//! Renvoi borné d'une alerte `Flash` : deux fois, 3 s et 8 s après son premier envoi sur un lien,
//! sans accusé.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{EntityName, Hlc, Millis, NodeId, Operation, Priority};
use mx_crypto::Ed25519Signer;
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed, StaticPolicy};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, encode_registry_fingerprint_frame, Engine,
    EngineConfig, Event, FrameBudget, HostTime, Ingestion, LinkId, Output, ParentsRequest,
    ReleasedBytes,
};
use mx_ports::{AccessPolicy, AllowAll, CustodyPolicy, Frame, LocalWrite, Signer, Store};
use mx_registry::RegistryFingerprint;
use mx_store_mem::MemStore;

use crate::link_restored::{
    after, clock, deadline, frames, kinds, link_up, open, receive, send, tick, write, LINK,
    PEER_SEED,
};
use crate::support::{
    enrolment_op, name, registry_enrolling, revocation_op, sealed, set, signer, ADMIN_SEED,
    REFERENCE_HLC,
};

const NODE_SEED: [u8; 32] = [0x09; 32];
const OTHER: LinkId = LinkId(2);
const THIRD: LinkId = LinkId(3);
const ALERT: &str = "/t1/c42/obs/alert/mine";
const STATE_ALERT: &str = "/t1/c42/state/alert/mine";

type Node<A = AllowAll> = Engine<MemStore, Ed25519Signer, A>;

fn config() -> EngineConfig {
    let mut config = EngineConfig::default();
    config.link_credit_frames = None;
    config.reconcile = false;
    config
}

fn node_with<A: AccessPolicy, C: CustodyPolicy>(
    config: EngineConfig,
    custody: C,
    access: A,
) -> Engine<MemStore, Ed25519Signer, A, mx_sched::LinkScheduler, C> {
    Engine::with_access(
        MemStore::new(),
        signer(NODE_SEED),
        registry_enrolling(&[
            signer(NODE_SEED).public_key(),
            signer(PEER_SEED).public_key(),
        ]),
        config,
        custody,
        access,
    )
}

/// Lien `LINK` ouvert et libéré à `T0`, renvoi actif.
fn node(configure: impl FnOnce(&mut EngineConfig)) -> Node {
    let mut config = config();
    configure(&mut config);
    let mut engine = node_with(config, StaticPolicy::unsecured(), AllowAll);
    engine.set_link_flash_repeat(LINK, true);
    open(&mut engine);
    engine
}

/// Trames d'opérations émises : ni empreinte, ni réconciliation.
fn data(output: &Output) -> Vec<Frame> {
    frames(output)
        .into_iter()
        .zip(kinds(output))
        .filter_map(|(frame, kind)| (kind == "données").then_some(frame))
        .collect()
}

fn alert(engine: &mut Node, entity: &str, ms: u64) -> Output {
    write(engine, entity, Priority::Flash, ms)
}

fn ticked(engine: &mut Node, ms: u64) -> usize {
    data(&tick(engine, ms)).len()
}

/// Trame d'une alerte du voisin ; `n` distingue les opérations.
fn peer_alert(n: u64) -> Frame {
    let op = Operation::new(
        name("/t1/c42/obs/alert/p"),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC + n),
        signer(PEER_SEED).public_key(),
        Priority::Flash,
        vec![1],
    )
    .expect("obs sans parent");
    encode_envelope_frame(&sealed(&op, PEER_SEED), 1_200).expect("tient")
}

fn carries(engine: &mut Node, frame: Frame, ms: u64) -> Output {
    receive(engine, frame, ms)
}

#[test]
fn an_alert_is_sent_again_at_three_and_eight_seconds_and_no_more() {
    let mut engine = node(|_| {});
    let first = data(&alert(&mut engine, ALERT, 100));
    assert_eq!(first.len(), 1);
    assert_eq!(ticked(&mut engine, 3_099), 0);
    assert_eq!(data(&tick(&mut engine, 3_100)), first);
    assert_eq!(ticked(&mut engine, 8_099), 0);
    assert_eq!(data(&tick(&mut engine, 8_100)), first);
    for ms in [11_100, 16_100, 60_000] {
        assert_eq!(ticked(&mut engine, ms), 0, "à {ms} ms");
    }
}

#[test]
fn the_host_is_told_when_the_next_resend_is_due() {
    let mut engine = node(|config| config.sync_period = Millis(3_600_000));
    alert(&mut engine, ALERT, 100);
    assert_eq!(deadline(&engine), Some(3_100));
    tick(&mut engine, 3_100);
    assert_eq!(deadline(&engine), Some(8_100));
    tick(&mut engine, 8_100);
    assert!(deadline(&engine).is_none_or(|at| at > 8_100));
}

#[test]
fn the_delay_is_counted_on_the_monotonic_clock() {
    let mut engine = node(|_| {});
    let now = clock(100, 100);
    send(&mut engine, write_event(ALERT, now));
    // L'horloge murale a avancé d'une minute, le temps monotone de 100 ms.
    let early = send(
        &mut engine,
        Event::Tick {
            now: clock(60_000, 200),
        },
    );
    assert_eq!(data(&early), Vec::<Frame>::new());
    let due = send(
        &mut engine,
        Event::Tick {
            now: clock(62_900, 3_100),
        },
    );
    assert_eq!(data(&due).len(), 1);
}

fn write_event(entity: &str, now: HostTime) -> Event {
    let write = LocalWrite {
        entity: name(entity),
        priority: Priority::Flash,
        payload: vec![7; 40],
    };
    Event::LocalWrite { write, now }
}

#[test]
fn the_delay_starts_when_the_alert_first_leaves() {
    let mut engine = node_with(config(), StaticPolicy::unsecured(), AllowAll);
    engine.set_link_flash_repeat(LINK, true);
    let fingerprint = frames(&link_up(&mut engine, 0)).remove(0);
    // Le lien attend l'empreinte du voisin : l'alerte ne part pas encore.
    assert_eq!(data(&alert(&mut engine, ALERT, 100)), Vec::<Frame>::new());
    assert_eq!(data(&receive(&mut engine, fingerprint, 2_000)).len(), 1);
    assert_eq!(ticked(&mut engine, 4_999), 0);
    assert_eq!(ticked(&mut engine, 5_000), 1);
}

#[test]
fn the_setting_is_off_by_default_and_can_be_turned_off() {
    let mut engine = node_with(config(), StaticPolicy::unsecured(), AllowAll);
    open(&mut engine);
    assert!(!engine.link_flash_repeat(LINK));
    alert(&mut engine, ALERT, 100);
    assert_eq!(ticked(&mut engine, 8_100), 0);

    engine.set_link_flash_repeat(LINK, true);
    assert!(engine.link_flash_repeat(LINK));
    alert(&mut engine, ALERT, 9_000);
    engine.set_link_flash_repeat(LINK, false);
    assert!(!engine.link_flash_repeat(LINK));
    assert_eq!(ticked(&mut engine, 20_000), 0);
}

#[test]
fn a_routine_or_immediate_write_is_not_sent_again() {
    let mut engine = node(|_| {});
    for (n, priority) in [Priority::Routine, Priority::Immediate]
        .into_iter()
        .enumerate()
    {
        write(
            &mut engine,
            &format!("/t1/c42/obs/track/{n}"),
            priority,
            100,
        );
    }
    tick(&mut engine, 1_000);
    assert_eq!(ticked(&mut engine, 4_000), 0);
    assert_eq!(ticked(&mut engine, 9_100), 0);
}

/// Trois liens ouverts ; `LINK` porte les réceptions, `OTHER` relaie et renvoie, `THIRD` relaie.
fn relaying(configure: impl FnOnce(&mut EngineConfig)) -> Node {
    let mut config = config();
    configure(&mut config);
    let mut engine = node_with(config, StaticPolicy::unsecured(), AllowAll);
    for link in [LINK, OTHER, THIRD] {
        let up = Event::LinkUp {
            link,
            now: after(0),
        };
        let fingerprint = frames(&send(&mut engine, up)).remove(0);
        let heard = Event::FrameReceived {
            from: link,
            peer: crate::link_restored::peer(),
            frame: fingerprint,
            now: after(0),
        };
        send(&mut engine, heard);
    }
    for link in [OTHER, THIRD] {
        engine.set_link_flash_relay(link, true);
    }
    engine.set_link_flash_repeat(OTHER, true);
    engine
}

fn targets(output: &Output) -> Vec<LinkId> {
    output
        .actions
        .iter()
        .zip(kinds_by_action(output))
        .filter_map(|(action, data)| match action {
            mx_engine::Action::Send { to, .. } if data => Some(*to),
            _ => None,
        })
        .collect()
}

/// Pour chaque action, vrai si elle émet des opérations.
fn kinds_by_action(output: &Output) -> Vec<bool> {
    let mut kinds = kinds(output).into_iter();
    output
        .actions
        .iter()
        .map(|action| {
            matches!(action, mx_engine::Action::Send { .. }) && kinds.next() == Some("données")
        })
        .collect()
}

#[test]
fn a_relayed_alert_is_sent_again_on_the_links_that_repeat() {
    let mut engine = relaying(|_| {});
    let relayed = carries(&mut engine, peer_alert(0), 100);
    assert_eq!(targets(&relayed), [OTHER, THIRD]);
    assert_eq!(targets(&tick(&mut engine, 3_100)), [OTHER]);
    assert_eq!(targets(&tick(&mut engine, 8_100)), [OTHER]);
    assert_eq!(targets(&tick(&mut engine, 16_100)), Vec::<LinkId>::new());
}

#[test]
fn a_registry_operation_is_never_sent_again() {
    let mut engine = relaying(|_| {});
    let other = signer([0x0b; 32]).public_key();
    let op = revocation_op(&other, REFERENCE_HLC - 1, REFERENCE_HLC, Vec::new());
    let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 1_200).expect("tient");
    assert_eq!(targets(&receive(&mut engine, frame, 100)), [OTHER, THIRD]);
    assert_eq!(targets(&tick(&mut engine, 3_100)), Vec::<LinkId>::new());
    assert_eq!(targets(&tick(&mut engine, 8_100)), Vec::<LinkId>::new());
}

#[test]
fn a_leaf_sends_again_only_its_own_alerts() {
    let mut engine = relaying(|config| config.leaf = true);
    assert_eq!(targets(&carries(&mut engine, peer_alert(0), 100)), []);
    assert_eq!(targets(&tick(&mut engine, 8_100)), Vec::<LinkId>::new());
    alert(&mut engine, ALERT, 9_000);
    assert_eq!(targets(&tick(&mut engine, 12_000)), [OTHER]);
}

#[test]
fn the_thirty_third_alert_is_not_sent_again_and_is_counted() {
    let mut engine = node(|_| {});
    for n in 0..32 {
        alert(&mut engine, &format!("/t1/c42/obs/alert/a{n}"), 100);
    }
    assert_eq!(engine.flash_repeats_capped(), 0);
    let beyond = alert(&mut engine, "/t1/c42/obs/alert/a32", 100);
    assert_eq!(data(&beyond).len(), 1, "son premier envoi part");
    assert_eq!(engine.flash_repeats_capped(), 1);
    assert_eq!(engine.metrics().levels().flash_repeats_capped, 1);
    assert_eq!(ticked(&mut engine, 3_100), 32);
    assert_eq!(ticked(&mut engine, 8_100), 32);
    // La file vidée, une alerte trouve de nouveau sa place.
    alert(&mut engine, "/t1/c42/obs/alert/a33", 9_000);
    assert_eq!(engine.flash_repeats_capped(), 1);
    assert_eq!(ticked(&mut engine, 12_000), 1);
}

#[test]
fn a_replaced_alert_does_not_hold_a_place() {
    let mut engine = node(|_| {});
    for n in 0..40 {
        alert(&mut engine, ALERT, 100 + n);
    }
    assert_eq!(engine.flash_repeats_capped(), 0);
    assert_eq!(ticked(&mut engine, 3_200), 1);
}

/// Un seul envoi à la fois : un `LinkReady` rend une trame.
fn credited() -> Node {
    node(|config| config.link_credit_frames = Some(NonZeroUsize::MIN))
}

fn ready(engine: &mut Node, ms: u64) -> Vec<Frame> {
    let output = send(
        engine,
        Event::LinkReady {
            link: LINK,
            bytes: ReleasedBytes(1_200),
            now: after(ms),
        },
    );
    data(&output)
}

#[test]
fn a_resend_waits_for_the_credit_of_the_link() {
    let mut engine = credited();
    ready(&mut engine, 0);
    let first = data(&alert(&mut engine, ALERT, 100));
    assert_eq!(first.len(), 1);
    assert_eq!(ticked(&mut engine, 3_100), 0, "aucun crédit");
    assert!(
        deadline(&engine).is_none_or(|at| at > 3_100),
        "rien à rappeler avant le crédit : {:?}",
        deadline(&engine)
    );
    assert_eq!(ready(&mut engine, 4_000), first);
}

#[test]
fn flash_and_immediate_data_leave_before_a_due_resend() {
    let mut engine = credited();
    ready(&mut engine, 0);
    let due = data(&alert(&mut engine, ALERT, 100));
    // Le crédit dépensé, une `Immediate` puis une alerte attendent.
    let urgent = write(
        &mut engine,
        "/t1/c42/obs/track/now",
        Priority::Immediate,
        3_100,
    );
    assert_eq!(data(&urgent), Vec::<Frame>::new());
    let fresh = alert(&mut engine, "/t1/c42/obs/alert/fresh", 3_100);
    assert_eq!(data(&fresh), Vec::<Frame>::new());
    let order: Vec<Frame> = (0..3).flat_map(|n| ready(&mut engine, 3_200 + n)).collect();
    // L'alerte neuve et l'`Immediate`, ensemble ou non, précèdent le renvoi, qui sort le dernier.
    assert_eq!(order.last(), due.first(), "{order:?}");
    assert_eq!(order.iter().filter(|f| Some(*f) == due.first()).count(), 1);
    assert!(order.len() >= 2);
}

#[test]
fn a_resend_is_not_queued_behind_waiting_flash_data() {
    let mut engine = credited();
    ready(&mut engine, 0);
    let due = data(&alert(&mut engine, ALERT, 100));
    let waiting = alert(&mut engine, "/t1/c42/obs/alert/waiting", 3_100);
    assert_eq!(data(&waiting), Vec::<Frame>::new());
    assert_eq!(ready(&mut engine, 3_200).len(), 1);
    // Écrite après le départ de la `Flash` : le renvoi, pas encore en file, passe après elle.
    let urgent = write(
        &mut engine,
        "/t1/c42/obs/track/later",
        Priority::Immediate,
        3_300,
    );
    assert_eq!(data(&urgent), Vec::<Frame>::new());
    let next = ready(&mut engine, 3_400);
    assert_eq!(next.len(), 1);
    assert_ne!(next, due);
    assert_eq!(ready(&mut engine, 3_500), due);
}

/// Lien à crédit d'une trame de 200 o, une `Routine` en file à qui la réserve doit le tour
/// suivant, et le renvoi d'`ALERT` dû. Rend la trame de cette alerte.
fn reserve_owes_a_routine() -> (Node, Vec<Frame>) {
    let mut engine = credited();
    engine.set_link_frame_budget(LINK, FrameBudget(200));
    ready(&mut engine, 0);
    write(&mut engine, "/t1/c42/obs/track/r1", Priority::Routine, 50);
    let due = data(&alert(&mut engine, ALERT, 100));
    assert_eq!(due.len(), 1, "l'alerte part, la `Routine` attend : {due:?}");
    assert_eq!(ticked(&mut engine, 3_200), 0, "aucun crédit");
    (engine, due)
}

#[test]
fn an_immediate_written_behind_the_routine_reserve_passes_before_a_due_resend() {
    let (mut engine, due) = reserve_owes_a_routine();
    let routine = ready(&mut engine, 3_300);
    assert_ne!(routine, due, "le tour de la réserve `Routine`");
    let urgent = write(
        &mut engine,
        "/t1/c42/obs/track/now",
        Priority::Immediate,
        3_400,
    );
    assert_eq!(data(&urgent), Vec::<Frame>::new());
    let next = ready(&mut engine, 3_500);
    assert_eq!(next.len(), 1);
    assert_ne!(next, due, "l'`Immediate` d'abord");
    assert_eq!(ready(&mut engine, 3_600), due);
}

#[test]
fn a_fresh_flash_passes_before_a_resend_the_routine_reserve_held_back() {
    let (mut engine, due) = reserve_owes_a_routine();
    ready(&mut engine, 3_300);
    let fresh = alert(&mut engine, "/t1/c42/obs/alert/fresh", 3_400);
    assert_eq!(data(&fresh), Vec::<Frame>::new());
    assert_ne!(ready(&mut engine, 3_500), due, "la `Flash` d'abord");
    assert_eq!(ready(&mut engine, 3_600), due);
}

#[test]
fn a_link_down_leaves_no_deadline_behind() {
    let mut engine = node(|_| {});
    alert(&mut engine, ALERT, 100);
    send(&mut engine, Event::LinkDown { link: LINK });
    assert!(
        deadline(&engine).is_none_or(|at| at > 8_100),
        "{:?}",
        deadline(&engine)
    );
}

#[test]
fn a_link_up_again_forgets_what_the_former_session_still_owed() {
    let mut engine = node(|_| {});
    alert(&mut engine, ALERT, 100);
    let fingerprint = frames(&link_up(&mut engine, 1_000)).remove(0);
    receive(&mut engine, fingerprint, 1_000);
    assert_eq!(ticked(&mut engine, 3_100), 0);
    assert_eq!(ticked(&mut engine, 8_100), 0);
}

#[test]
fn urgent_answers_waiting_for_their_share_pass_before_a_due_resend() {
    let mut engine = node(|_| {});
    engine.set_link_frame_budget(LINK, FrameBudget(200));
    let mut wanted = Vec::new();
    for n in 0..4 {
        let entity = format!("/t1/c42/obs/track/asked{n}");
        write(&mut engine, &entity, Priority::Immediate, 50);
        let held = engine.store().latest_obs(&name(&entity)).expect("lu");
        wanted.push(held.expect("écrite").id().prefix());
    }
    let due = data(&alert(&mut engine, ALERT, 100));
    let request = ParentsRequest::new(wanted, Vec::new()).expect("demande valide");
    let request = encode_parents_request_frame(&request, 200).expect("tient");
    // La part d'une fenêtre ne porte qu'une réponse : les autres attendent hors de la file.
    assert_eq!(data(&receive(&mut engine, request, 3_050)).len(), 1);
    for ms in [3_100, 3_200] {
        let answer = data(&tick(&mut engine, ms));
        assert_eq!(answer.len(), 1, "à {ms} ms");
        assert_ne!(answer, due, "à {ms} ms");
    }
    let last = data(&tick(&mut engine, 3_300));
    assert_eq!(
        last.len(),
        2,
        "la dernière réponse, puis le renvoi : {last:?}"
    );
    assert_eq!(last.last(), due.first());
}

/// Trames qui portent `ALERT`.
fn of_the_alert(output: &Output) -> usize {
    data(output)
        .iter()
        .filter(|f| f.bytes.windows(10).any(|w| w == b"alert/mine"))
        .count()
}

/// Lien ouvert dont le journal tient cinq enrôlements, et un envoi du registre qui en part un par
/// `Tick`.
fn registry_to_send() -> (Node, Frame) {
    let mut engine = node(|config| config.parents_answer_capacity = NonZeroUsize::MIN);
    for n in 0..5 {
        let key = signer([0x31 + n; 32]).public_key();
        let op = enrolment_op(&key, 1_000 + u64::from(n));
        let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 1_200).expect("tient");
        receive(&mut engine, frame, 0);
    }
    let other = RegistryFingerprint::new([9; 32]);
    let differs = encode_registry_fingerprint_frame(&other, 1_200).expect("tient");
    (engine, differs)
}

#[test]
fn a_resend_waits_while_the_registry_is_being_sent() {
    let (mut engine, differs) = registry_to_send();
    receive(&mut engine, differs, 100);
    assert_eq!(of_the_alert(&alert(&mut engine, ALERT, 200)), 1);
    assert_eq!(of_the_alert(&tick(&mut engine, 3_200)), 0, "envoi en cours");
    let later: usize = (1..=10)
        .map(|n| of_the_alert(&tick(&mut engine, 3_200 + n)))
        .sum();
    assert_eq!(later, 1);
}

#[test]
fn an_alert_held_during_the_registry_send_keeps_its_resends() {
    let (mut engine, differs) = registry_to_send();
    send(&mut engine, Event::LinkDown { link: LINK });
    link_up(&mut engine, 100);
    assert_eq!(of_the_alert(&alert(&mut engine, ALERT, 200)), 0, "retenue");
    let mut sent = of_the_alert(&receive(&mut engine, differs, 300));
    for n in 1..=10 {
        sent += of_the_alert(&tick(&mut engine, 300 + n));
    }
    assert_eq!(sent, 1, "son premier envoi");
    assert_eq!(of_the_alert(&tick(&mut engine, 3_400)), 1, "puis le renvoi");
}

#[test]
fn a_relayed_alert_the_custody_does_not_send_itself_is_repeated_to_a_guardian() {
    let guardian = signer([0x0c; 32]).public_key();
    let custody = StaticPolicy::with_retransmit(
        signer(NODE_SEED).public_key(),
        [guardian],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(60_000), Millis(60_000), RetransmitSeed(1)),
    )
    .expect("politique de garde");
    let mut engine = node_with(config(), custody, AllowAll);
    for (link, peer) in [
        (LINK, crate::link_restored::peer()),
        (OTHER, NodeId(guardian.0)),
    ] {
        let up = Event::LinkUp {
            link,
            now: after(0),
        };
        let fingerprint = frames(&engine.handle(up).expect("LinkUp")).remove(0);
        let heard = Event::FrameReceived {
            from: link,
            peer,
            frame: fingerprint,
            now: after(0),
        };
        engine.handle(heard).expect("empreinte");
    }
    engine.set_link_flash_relay(OTHER, true);
    engine.set_link_flash_repeat(OTHER, true);
    let op = Operation::new(
        name("/t1/c42/state/alert/theirs"),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC),
        signer(PEER_SEED).public_key(),
        Priority::Flash,
        set(b"v"),
    )
    .expect("state sans parent");
    let received = Event::FrameReceived {
        from: LINK,
        peer: crate::link_restored::peer(),
        frame: encode_envelope_frame(&sealed(&op, PEER_SEED), 1_200).expect("tient"),
        now: after(100),
    };
    assert_eq!(targets(&engine.handle(received).expect("reçue")), [OTHER]);
    let due = engine.handle(Event::Tick { now: after(3_100) });
    assert_eq!(targets(&due.expect("Tick")), [OTHER]);
}

#[test]
fn an_alert_the_custody_has_given_up_on_is_repeated() {
    let absent = signer([0x0c; 32]).public_key();
    let custody = StaticPolicy::with_retransmit(
        signer(NODE_SEED).public_key(),
        [signer(PEER_SEED).public_key(), absent],
        GuardFactor::new(2),
        RetransmitConfig::new(Millis(60_000), Millis(60_000), RetransmitSeed(1)),
    )
    .expect("politique de garde");
    let mut engine = node_with(config(), custody, AllowAll);
    engine.set_link_flash_repeat(LINK, true);
    let up = Event::LinkUp {
        link: LINK,
        now: after(0),
    };
    let fingerprint = frames(&engine.handle(up).expect("LinkUp")).remove(0);
    let heard = Event::FrameReceived {
        from: LINK,
        peer: crate::link_restored::peer(),
        frame: fingerprint,
        now: after(0),
    };
    engine.handle(heard).expect("empreinte");
    // Un des deux gardiens révoqué : `k = 2` est hors de portée, la garde n'émettra plus rien.
    let enrolled = enrolment_op(&absent, REFERENCE_HLC - 2);
    let enrolled = Event::FrameReceived {
        from: LINK,
        peer: crate::link_restored::peer(),
        frame: encode_envelope_frame(&sealed(&enrolled, ADMIN_SEED), 1_200).expect("tient"),
        now: after(40),
    };
    engine.handle(enrolled).expect("enrôlement");
    let op = revocation_op(&absent, REFERENCE_HLC - 1, REFERENCE_HLC, Vec::new());
    let revoked = Event::FrameReceived {
        from: LINK,
        peer: crate::link_restored::peer(),
        frame: encode_envelope_frame(&sealed(&op, ADMIN_SEED), 1_200).expect("tient"),
        now: after(50),
    };
    engine.handle(revoked).expect("révocation");
    let write = LocalWrite {
        entity: name(STATE_ALERT),
        priority: Priority::Flash,
        payload: set(b"v"),
    };
    let now = after(100);
    engine
        .handle(Event::LocalWrite { write, now })
        .expect("écriture");
    let later = Event::Tick { now: after(3_100) };
    assert_eq!(data(&engine.handle(later).expect("Tick")).len(), 1);
}

#[test]
fn the_departure_of_another_body_of_the_same_length_does_not_start_the_delay() {
    let mut engine = credited();
    ready(&mut engine, 0);
    write(
        &mut engine,
        "/t1/c42/obs/track/spent",
        Priority::Routine,
        40,
    );
    alert(&mut engine, "/t1/c42/obs/alert/spent", 50);
    // `a0` part avant que le renvoi soit allumé, `a1`, de même longueur, après.
    engine.set_link_flash_repeat(LINK, false);
    assert_eq!(data(&alert(&mut engine, "/t1/c42/obs/alert/a0", 100)), []);
    engine.set_link_flash_repeat(LINK, true);
    assert_eq!(data(&alert(&mut engine, "/t1/c42/obs/alert/a1", 100)), []);
    let mut sent = Vec::new();
    for ms in [1_000, 2_000, 3_000] {
        sent = ready(&mut engine, ms);
    }
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].bytes.windows(8).any(|w| w == b"alert/a1"),
        "{sent:?}"
    );
    assert_eq!(ready(&mut engine, 5_999), []);
    assert_eq!(ready(&mut engine, 6_000), sent);
}

#[test]
fn a_first_send_the_queue_drops_frees_its_place() {
    let mut engine = credited();
    ready(&mut engine, 0);
    write(
        &mut engine,
        "/t1/c42/obs/track/spent",
        Priority::Routine,
        50,
    );
    for n in 0..32 {
        alert(&mut engine, &format!("/t1/c42/obs/alert/a{n}"), 100);
    }
    engine.set_link_frame_budget(LINK, FrameBudget(100));
    assert_eq!(ready(&mut engine, 200), Vec::<Frame>::new());
    engine.set_link_frame_budget(LINK, FrameBudget(1_200));
    alert(&mut engine, ALERT, 300);
    assert_eq!(engine.flash_repeats_capped(), 0);
}

#[test]
fn one_resend_at_a_time_is_queued() {
    let mut engine = credited();
    ready(&mut engine, 0);
    let first = data(&alert(&mut engine, "/t1/c42/obs/alert/a0", 100));
    ready(&mut engine, 100);
    let second = data(&alert(&mut engine, "/t1/c42/obs/alert/a1", 100));
    // Les deux sont dues, le crédit est nul : rien ne part, puis une par crédit rendu.
    assert_eq!(ticked(&mut engine, 3_100), 0);
    assert_eq!(ready(&mut engine, 3_200).len(), 1);
    assert_eq!(ready(&mut engine, 3_300).len(), 1);
    assert_eq!(ready(&mut engine, 3_400), Vec::<Frame>::new());
    assert_ne!(first, second);
}

#[test]
fn a_resend_the_budget_no_longer_carries_is_dropped() {
    let mut engine = node(|_| {});
    alert(&mut engine, ALERT, 100);
    engine.set_link_frame_budget(LINK, FrameBudget(100));
    assert_eq!(ticked(&mut engine, 3_100), 0);
    engine.set_link_frame_budget(LINK, FrameBudget(1_200));
    assert_eq!(ticked(&mut engine, 8_100), 0);
    assert!(deadline(&engine).is_none_or(|at| at > 8_100));
}

#[test]
fn a_link_down_empties_what_waits_for_a_resend() {
    let mut engine = node(|_| {});
    alert(&mut engine, ALERT, 100);
    send(&mut engine, Event::LinkDown { link: LINK });
    link_up(&mut engine, 200);
    assert!(engine.link_flash_repeat(LINK), "le réglage survit");
    assert_eq!(ticked(&mut engine, 3_100), 0);
    assert_eq!(ticked(&mut engine, 8_100), 0);
}

#[test]
fn a_newer_version_of_the_same_object_stops_the_resends() {
    for (entity, payload) in [(ALERT, vec![7; 40]), (STATE_ALERT, set(b"v"))] {
        let mut engine = node(|_| {});
        for (priority, ms) in [(Priority::Flash, 100), (Priority::Routine, 1_000)] {
            let write = LocalWrite {
                entity: name(entity),
                priority,
                payload: payload.clone(),
            };
            let now = after(ms);
            send(&mut engine, Event::LocalWrite { write, now });
        }
        tick(&mut engine, 2_000);
        assert_eq!(ticked(&mut engine, 3_100), 0, "{entity}");
        assert_eq!(ticked(&mut engine, 8_100), 0, "{entity}");
    }
}

#[test]
fn a_revoked_alert_is_not_sent_again() {
    let mut engine = relaying(|_| {});
    carries(&mut engine, peer_alert(1), 100);
    let author = signer(PEER_SEED).public_key();
    let op = revocation_op(&author, REFERENCE_HLC, REFERENCE_HLC + 2, Vec::new());
    let frame = encode_envelope_frame(&sealed(&op, ADMIN_SEED), 1_200).expect("tient");
    receive(&mut engine, frame, 200);
    assert_eq!(targets(&tick(&mut engine, 3_100)), Vec::<LinkId>::new());
}

struct Switch(Rc<Cell<bool>>);

impl AccessPolicy for Switch {
    fn can_write(&self, _: &mx_core::PublicKey, _: &EntityName, _: Hlc) -> bool {
        self.0.get()
    }
}

#[test]
fn a_forbidden_alert_is_not_sent_again() {
    let allowed = Rc::new(Cell::new(true));
    let access = Switch(Rc::clone(&allowed));
    let mut engine = node_with(config(), StaticPolicy::unsecured(), access);
    engine.set_link_flash_repeat(LINK, true);
    let fingerprint = frames(
        &engine
            .handle(Event::LinkUp {
                link: LINK,
                now: after(0),
            })
            .expect("LinkUp"),
    )
    .remove(0);
    let mut run = |event| data(&engine.handle(event).expect("événement"));
    run(Event::FrameReceived {
        from: LINK,
        peer: crate::link_restored::peer(),
        frame: fingerprint,
        now: after(0),
    });
    assert_eq!(run(write_event(ALERT, after(100))).len(), 1);
    allowed.set(false);
    assert_eq!(run(Event::Tick { now: after(3_100) }), Vec::<Frame>::new());
    // Écartée pour de bon.
    allowed.set(true);
    assert_eq!(run(Event::Tick { now: after(8_100) }), Vec::<Frame>::new());
}

#[test]
fn an_alert_the_custody_already_sends_to_this_neighbor_is_not_repeated() {
    for guarded in [true, false] {
        let guardians = guarded.then(|| signer(PEER_SEED).public_key());
        let custody = StaticPolicy::with_retransmit(
            signer(NODE_SEED).public_key(),
            guardians,
            GuardFactor::new(u32::from(guarded)),
            RetransmitConfig::new(Millis(60_000), Millis(60_000), RetransmitSeed(1)),
        )
        .expect("politique de garde");
        let mut engine = node_with(config(), custody, AllowAll);
        engine.set_link_flash_repeat(LINK, true);
        let up = Event::LinkUp {
            link: LINK,
            now: after(0),
        };
        let fingerprint = frames(&engine.handle(up).expect("LinkUp")).remove(0);
        let heard = Event::FrameReceived {
            from: LINK,
            peer: crate::link_restored::peer(),
            frame: fingerprint,
            now: after(0),
        };
        engine.handle(heard).expect("empreinte");
        let write = LocalWrite {
            entity: name(STATE_ALERT),
            priority: Priority::Flash,
            payload: set(b"v"),
        };
        let now = after(100);
        engine
            .handle(Event::LocalWrite { write, now })
            .expect("écriture");
        let later = Event::Tick { now: after(3_100) };
        let resent = data(&engine.handle(later).expect("Tick")).len();
        assert_eq!(resent, usize::from(!guarded), "gardien : {guarded}");
    }
}

#[test]
fn the_neighbor_publishes_a_repeated_alert_once() {
    let mut engine = node(|_| {});
    let first = data(&alert(&mut engine, ALERT, 100));
    let again = data(&tick(&mut engine, 3_100));
    let mut peer_engine = node_with(config(), StaticPolicy::unsecured(), AllowAll);
    open(&mut peer_engine);
    for (frames, inserted) in [(first, true), (again, false)] {
        for frame in frames {
            let output = receive_from_node(&mut peer_engine, frame);
            let published = output
                .actions
                .iter()
                .any(|action| matches!(action, mx_engine::Action::Publish(_)));
            assert_eq!(published, inserted);
            assert_eq!(
                matches!(output.ingestions.as_slice(), [Ingestion::Inserted(_)]),
                inserted,
                "{:?}",
                output.ingestions
            );
        }
    }
}

fn receive_from_node(engine: &mut Node, frame: Frame) -> Output {
    let now = after(4_000);
    send(
        engine,
        Event::FrameReceived {
            from: LINK,
            peer: NodeId(signer(NODE_SEED).public_key().0),
            frame,
            now,
        },
    )
}

#[test]
fn an_alert_received_and_not_relayed_is_not_sent_again() {
    let mut engine = node(|_| {});
    carries(&mut engine, peer_alert(0), 100);
    assert_eq!(ticked(&mut engine, 3_100), 0);
    assert_eq!(ticked(&mut engine, 8_100), 0);
}
