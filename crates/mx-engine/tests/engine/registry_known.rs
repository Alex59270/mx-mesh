//! Une opération `_mx` déjà au journal est reconnue à son `OpId`, sans vérifier de signature.

use std::cell::RefCell;
use std::rc::Rc;

use mx_core::{Hlc, Millis, NodeId, OpId, OpMeta, Operation, Priority, UnixMillis};
use mx_crypto::{compress, compress_proof, compress_short, op_id, seal_batch_proof, Ed25519Signer};
use mx_custody::{GuardFactor, StaticPolicy};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, Action, Engine, EngineConfig,
    Event, FrameBody, FrameBudget, Ingestion, LinkId, Output, ReleasedBytes,
};
use mx_ports::{AllowAll, CustodyPolicy, Frame, Signer, Store};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use crate::support::{
    enrolment_op, host, obs_at, open_link, registry_enrolling, sealed, signer, verif_budget,
    verified, ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

/// Garde qui ne fait que noter les opérations qu'on lui confie.
#[derive(Debug, Default)]
struct Custody(Rc<RefCell<Vec<OpId>>>);

impl CustodyPolicy for Custody {
    fn take_custody(&mut self, op: &OpMeta, _from: &NodeId, _now: Millis) -> bool {
        self.0.borrow_mut().push(op.id);
        false
    }
    fn on_ack(&mut self, _op: &OpId, _by: &NodeId) {}
    fn is_secured(&self, _op: &OpId) -> bool {
        false
    }
    fn on_custody_ack(&mut self, _op: &OpId, _guardian: &NodeId, _hlc: Hlc) {}
    fn on_guardian_revoked(&mut self, _guardian: &NodeId, _horizon: Hlc) -> Vec<OpId> {
        Vec::new()
    }
    fn due_for_retransmit(&mut self, _now: Millis) -> Vec<OpId> {
        Vec::new()
    }
    fn pending_guardians(&self, _op: &OpId) -> Vec<NodeId> {
        Vec::new()
    }
    fn on_link_up(&mut self, _neighbor: &NodeId, _now: Millis) {}
}

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll, mx_sched::LinkScheduler, Custody>;

const A: LinkId = LinkId(1);
const B: LinkId = LinkId(2);
const T0: u64 = REFERENCE_HLC >> 16;

fn build(
    store: MemStore,
    registry: Registry,
    budget: Option<(u32, u32)>,
    custody: Custody,
) -> TestEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    config.link_credit_frames = None;
    config.admission.verif_budget = budget.and_then(|(burst, rate)| verif_budget(burst, rate));
    let mut engine = Engine::with_access(
        store,
        signer([0x09; 32]),
        registry,
        config,
        custody,
        AllowAll,
    );
    for link in [A, B] {
        open_link(&mut engine, link);
    }
    engine
}

fn engine() -> TestEngine {
    build(
        MemStore::new(),
        registry_enrolling(&[]),
        None,
        Custody::default(),
    )
}

fn enrolment(rank: u8) -> Operation {
    enrolment_op(
        &signer([rank; 32]).public_key(),
        REFERENCE_HLC + u64::from(rank),
    )
}

fn canonical(op: &Operation) -> Frame {
    encode_envelope_frame(&sealed(op, ADMIN_SEED), 400).expect("tient")
}

fn raw(body: &[u8]) -> Frame {
    Frame {
        bytes: [&[0x00][..], body].concat(),
    }
}

/// `op` sous chacune des formes qu'un envoi du registre peut prendre.
fn forms(op: &Operation) -> [(&'static str, Frame); 5] {
    let unit = sealed(op, ADMIN_SEED);
    let proof = seal_batch_proof(std::slice::from_ref(op), 0, &signer(ADMIN_SEED)).expect("preuve");
    let full = compress(&unit).expect("compressible");
    let short = compress_short(&unit).expect("compressible");
    [
        ("unité", canonical(op)),
        (
            "unité compressée",
            encode_compressed_frame(&full, 400).expect("tient"),
        ),
        (
            "nom court",
            encode_compressed_frame(&short, 400).expect("tient"),
        ),
        ("preuve de lot", raw(&proof.encode())),
        (
            "preuve compressée",
            raw(&compress_proof(&proof).expect("compressible").encode()),
        ),
    ]
}

fn deliver(engine: &mut TestEngine, from: LinkId, frame: Frame, millis: u64) -> Output {
    engine
        .handle(Event::FrameReceived {
            from,
            peer: NodeId([0; 32]),
            frame,
            now: host(UnixMillis(T0 + millis)),
        })
        .expect("réception")
}

fn verifs(engine: &TestEngine) -> u64 {
    engine.metrics().energy().verify_strict
}

fn sends(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Send { .. }))
        .count()
}

fn forge(mut frame: Frame) -> Frame {
    let last = frame.bytes.len() - 1;
    frame.bytes[last] ^= 1;
    frame
}

#[test]
fn a_registry_operation_already_stored_costs_no_verification_in_any_form() {
    let op = enrolment(1);
    let id = op_id(&op);
    for (form, frame) in forms(&op) {
        let mut engine = engine();
        deliver(&mut engine, A, canonical(&op), 0);
        let before = verifs(&engine);

        let output = deliver(&mut engine, A, frame, 10);

        assert_eq!(output.ingestions, [Ingestion::AlreadyPresent(id)], "{form}");
        assert_eq!(verifs(&engine), before, "{form}");
        assert_eq!(sends(&output), 0, "{form} : rien n'est relayé");
    }
}

#[test]
fn a_false_signature_on_a_stored_operation_replaces_nothing_and_is_not_relayed() {
    let op = enrolment(1);
    let id = op_id(&op);
    for (form, frame) in forms(&op) {
        let mut engine = engine();
        deliver(&mut engine, A, canonical(&op), 0);
        let kept = engine
            .store()
            .get(&id)
            .expect("lecture")
            .expect("au journal");

        let output = deliver(&mut engine, A, forge(frame), 10);

        assert_eq!(output.ingestions, [Ingestion::AlreadyPresent(id)], "{form}");
        assert_eq!(sends(&output), 0, "{form}");
        assert_eq!(
            engine.store().get(&id).expect("lecture"),
            Some(kept),
            "{form}"
        );
    }
}

#[test]
fn a_recognised_operation_is_still_handed_to_custody() {
    let calls = Rc::new(RefCell::new(Vec::new()));
    let mut engine = build(
        MemStore::new(),
        registry_enrolling(&[]),
        None,
        Custody(Rc::clone(&calls)),
    );
    let op = enrolment(1);
    deliver(&mut engine, A, canonical(&op), 0);

    deliver(&mut engine, B, canonical(&op), 10);

    assert_eq!(*calls.borrow(), [op_id(&op), op_id(&op)]);
}

#[test]
fn a_stored_operation_the_registry_lacks_is_still_verified_and_applied() {
    let writer = signer(REFERENCE_SEED).public_key();
    let op = enrolment_op(&writer, REFERENCE_HLC);
    let mut store = MemStore::new();
    store.insert(verified(&op, ADMIN_SEED)).expect("insertion");
    let mut engine = build(store, registry_enrolling(&[]), None, Custody::default());

    deliver(&mut engine, A, canonical(&op), 0);

    assert_eq!(verifs(&engine), 1);
    let obs = obs_at(
        REFERENCE_SEED,
        "/t1/c42/obs/track/a",
        REFERENCE_HLC + 1,
        vec![1],
    );
    let output = deliver(
        &mut engine,
        A,
        encode_envelope_frame(&sealed(&obs, REFERENCE_SEED), 400).expect("tient"),
        10,
    );
    assert_eq!(output.ingestions, [Ingestion::Inserted(op_id(&obs))]);
}

/// Seau de `burst` jetons que rien ne remplit : le temps monotone n'avance pas.
fn dry_after(burst: u32, known: &Operation) -> TestEngine {
    let mut engine = build(
        MemStore::new(),
        registry_enrolling(&[]),
        Some((burst, 1)),
        Custody::default(),
    );
    deliver(&mut engine, A, canonical(known), 0);
    engine
}

fn already(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::AlreadyPresent(_)])
}

fn deferred(output: &Output) -> bool {
    matches!(output.ingestions.as_slice(), [Ingestion::Deferred])
}

#[test]
fn a_third_of_a_token_pays_each_recognition_and_an_empty_share_waits() {
    let op = enrolment(1);
    // Deux jetons par lien : le premier paie la vérification d'origine.
    let mut engine = dry_after(4, &op);

    let passed = (0..40)
        .take_while(|_| already(&deliver(&mut engine, A, canonical(&op), 0)))
        .count();

    assert_eq!(passed, 3);
    assert!(deferred(&deliver(&mut engine, A, canonical(&op), 0)));
    assert!(
        already(&deliver(&mut engine, B, canonical(&op), 0)),
        "l'autre lien a sa part"
    );
}

#[test]
fn a_known_operation_passes_ahead_of_a_frame_waiting_for_a_whole_token() {
    let op = enrolment(1);
    let mut engine = dry_after(4, &op);
    // Sous un jeton entier, au-dessus du tiers.
    assert!(already(&deliver(&mut engine, A, canonical(&op), 0)));

    assert!(deferred(&deliver(
        &mut engine,
        A,
        canonical(&enrolment(3)),
        0
    )));
    assert!(already(&deliver(&mut engine, A, canonical(&op), 0)));
}

/// Réglage de classe 0 : trois vérifications d'emblée, puis 33 par seconde, partagées.
fn class_0_budget(known: &[Operation]) -> TestEngine {
    let mut engine = build(
        MemStore::new(),
        registry_enrolling(&[signer(REFERENCE_SEED).public_key()]),
        Some((3, 33)),
        Custody::default(),
    );
    for (rank, op) in (0_u64..).zip(known) {
        deliver(&mut engine, B, canonical(op), rank * 100);
    }
    engine
}

fn alert(millis: u64) -> (OpId, Frame) {
    let op = Operation::new(
        "/t1/c42/obs/alert/x".parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(REFERENCE_HLC + millis),
        signer(REFERENCE_SEED).public_key(),
        Priority::Flash,
        vec![1],
    )
    .expect("obs sans parent");
    let frame = encode_envelope_frame(&sealed(&op, REFERENCE_SEED), 400).expect("tient");
    (op_id(&op), frame)
}

/// Deux secondes, une trame de `A` par milliseconde et un `Tick` tous les 10 ms. À 500 ms, `B`
/// apporte une révocation inconnue et une alerte. Rend les instants où elles entrent, les
/// vérifications faites et les envois de l'ensemble.
fn under_flood(
    engine: &mut TestEngine,
    mut from_a: impl FnMut(u64) -> Frame,
) -> (Option<u64>, Option<u64>, u64, usize) {
    let revocation = enrolment(200);
    let (alert_id, alert_frame) = alert(500);
    let (before, start) = (verifs(engine), 10_000);
    let (mut registry_at, mut alert_at, mut sent) = (None, None, 0);
    for step in 0..2_000 {
        let millis = start + step;
        let mut outputs = vec![deliver(engine, A, from_a(step), millis)];
        if step == 500 {
            outputs.push(deliver(engine, B, canonical(&revocation), millis));
            outputs.push(deliver(engine, B, alert_frame.clone(), millis));
        }
        if step % 10 == 0 {
            let now = host(UnixMillis(T0 + millis));
            outputs.push(engine.handle(Event::Tick { now }).expect("Tick"));
        }
        for output in outputs {
            // Le relais d'une opération nouvelle vers `A` est attendu.
            sent += sends(&output);
            for ingestion in output.ingestions {
                if ingestion == Ingestion::Inserted(op_id(&revocation)) {
                    registry_at = Some(step);
                }
                if ingestion == Ingestion::Inserted(alert_id) {
                    alert_at = Some(step);
                }
            }
        }
    }
    (registry_at, alert_at, verifs(engine) - before, sent)
}

/// Rafale, puis le débit pendant les deux secondes de l'essai et le remplissage du montage.
const VERIFS_ALLOWED: u64 = 3 + 2 * 33 + 1;

#[test]
fn a_flood_of_false_signatures_neither_delays_another_link_nor_buys_a_verification() {
    let mut engine = class_0_budget(&[]);

    let (registry_at, alert_at, spent, _) = under_flood(&mut engine, |step| {
        forge(canonical(&enrolment(
            u8::try_from(step % 150).expect("petit"),
        )))
    });

    assert!(registry_at.is_some_and(|at| at <= 600), "{registry_at:?}");
    assert!(alert_at.is_some_and(|at| at <= 600), "{alert_at:?}");
    assert!(spent <= VERIFS_ALLOWED, "{spent}");
}

#[test]
fn a_replay_of_known_operations_and_of_false_copies_is_bounded_and_changes_nothing() {
    let known: Vec<Operation> = (1..=8).map(enrolment).collect();
    let mut engine = class_0_budget(&known);
    let held: Vec<_> = known
        .iter()
        .map(|op| engine.store().get(&op_id(op)).expect("lecture"))
        .collect();

    let (registry_at, alert_at, spent, sent) = under_flood(&mut engine, |step| {
        let frame = canonical(&known[usize::try_from(step % 8).expect("petit")]);
        if step % 2 == 0 {
            frame
        } else {
            forge(frame)
        }
    });

    assert!(registry_at.is_some_and(|at| at <= 600), "{registry_at:?}");
    assert!(alert_at.is_some_and(|at| at <= 600), "{alert_at:?}");
    assert_eq!(spent, 2, "seules les nouveautés de `B` sont vérifiées");
    assert!(sent <= 2, "seul le relais de la révocation : {sent}");
    let after: Vec<_> = known
        .iter()
        .map(|op| engine.store().get(&op_id(op)).expect("lecture"))
        .collect();
    assert_eq!(after, held);
}

#[test]
fn a_neighbor_mixing_known_and_false_operations_gets_no_more_verifications() {
    let known = [enrolment(1)];
    let mut engine = class_0_budget(&known);

    let (registry_at, _, spent, _) = under_flood(&mut engine, |step| {
        if step % 2 == 0 {
            canonical(&known[0])
        } else {
            forge(canonical(&enrolment(
                u8::try_from(2 + step % 150).expect("petit"),
            )))
        }
    });

    assert!(registry_at.is_some_and(|at| at <= 600), "{registry_at:?}");
    assert!(spent <= VERIFS_ALLOWED, "{spent}");
}

/// Gardien déclaré, non feuille : ses accusés sont réellement signés.
type GuardianEngine =
    Engine<MemStore, Ed25519Signer, AllowAll, mx_sched::LinkScheduler, StaticPolicy>;

const GUARDIAN_SEED: [u8; 32] = [0x11; 32];

/// `budget` jetons d'avance et un par seconde, partagés entre `A` et `B`.
fn guardian(budget: (u32, u32)) -> GuardianEngine {
    let mut config = EngineConfig::default();
    config.frame_budget = FrameBudget(400);
    config.reconcile = false;
    config.link_credit_frames = None;
    config.admission.verif_budget = verif_budget(budget.0, budget.1);
    let guardians = [GUARDIAN_SEED, [0x12; 32], [0x13; 32]].map(|seed| signer(seed).public_key());
    let policy = StaticPolicy::with_factor(guardians[0], guardians, GuardFactor::new(2))
        .expect("politique de garde valide");
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(GUARDIAN_SEED),
        registry_enrolling(&[]),
        config,
        policy,
        AllowAll,
    );
    for link in [A, B] {
        open_link(&mut engine, link);
    }
    engine
}

/// Reçoit `frame` de `A` puis fait un `Tick` au même instant. Rend les ingestions de la réception
/// et les accusés émis.
fn receive_and_tick(
    engine: &mut GuardianEngine,
    frame: Frame,
    millis: u64,
) -> (Vec<Ingestion>, usize) {
    let now = host(UnixMillis(T0 + millis));
    let received = engine
        .handle(Event::FrameReceived {
            from: A,
            peer: NodeId([0; 32]),
            frame,
            now,
        })
        .expect("réception");
    let ticked = engine.handle(Event::Tick { now }).expect("Tick");
    let mut acks = 0;
    for action in received.actions.iter().chain(&ticked.actions) {
        if let Action::Send { to, frame } = action {
            if matches!(decode_frame(frame), Ok(FrameBody::CustodyAck(_))) {
                acks += 1;
            }
            let bytes = ReleasedBytes(frame.bytes.len());
            engine
                .handle(Event::LinkReady {
                    link: *to,
                    bytes,
                    now,
                })
                .expect("LinkReady");
        }
    }
    (received.ingestions, acks)
}

/// Rend les signatures et les accusés émis pour quarante réceptions de `copy` après la première,
/// sans que le temps avance : la part de `A` compte deux jetons.
fn acks_for_forty_copies(copy: impl Fn(&Operation) -> Frame) -> (u64, usize) {
    let mut engine = guardian((4, 1));
    let op = enrolment(1);
    let (_, mut acks) = receive_and_tick(&mut engine, canonical(&op), 0);
    for _ in 0..40 {
        acks += receive_and_tick(&mut engine, copy(&op), 0).1;
    }
    (engine.metrics().energy().ed25519_signs, acks)
}

#[test]
fn a_replayed_operation_never_buys_more_acks_than_the_share_has_tokens() {
    let (signs, acks) = acks_for_forty_copies(canonical);

    assert_eq!((signs, acks), (2, 2));
}

#[test]
fn a_false_copy_never_buys_more_acks_than_the_share_has_tokens() {
    let (signs, acks) = acks_for_forty_copies(|op| forge(canonical(op)));

    assert_eq!((signs, acks), (2, 2));
}

#[test]
fn a_lost_ack_asked_again_leaves_again() {
    let mut engine = guardian((4, 1));
    let op = enrolment(1);
    assert_eq!(receive_and_tick(&mut engine, canonical(&op), 0).1, 1);

    let (ingestions, acks) = receive_and_tick(&mut engine, canonical(&op), 0);

    assert_eq!(ingestions, [Ingestion::AlreadyPresent(op_id(&op))]);
    assert_eq!(acks, 1);
}

#[test]
fn an_ack_asked_again_without_a_whole_token_waits_for_one() {
    let mut engine = guardian((4, 1));
    let op = enrolment(1);
    receive_and_tick(&mut engine, canonical(&op), 0);
    receive_and_tick(&mut engine, canonical(&op), 0);

    let (ingestions, acks) = receive_and_tick(&mut engine, canonical(&op), 0);

    assert_eq!(
        (ingestions.as_slice(), acks),
        (&[Ingestion::Deferred][..], 0)
    );
    // Un jeton par seconde, partagé entre deux liens.
    let now = host(UnixMillis(T0 + 2_000));
    let output = engine.handle(Event::Tick { now }).expect("Tick");
    assert_eq!(output.ingestions, [Ingestion::AlreadyPresent(op_id(&op))]);
}

#[test]
fn an_ack_does_not_pass_ahead_of_a_frame_waiting_on_its_link() {
    let mut engine = guardian((4, 1));
    let op = enrolment(1);
    receive_and_tick(&mut engine, canonical(&op), 0);
    receive_and_tick(&mut engine, canonical(&op), 0);
    let (waiting, _) = receive_and_tick(&mut engine, canonical(&enrolment(3)), 0);
    assert_eq!(waiting, [Ingestion::Deferred]);
    // Un jeton est revenu, qu'aucun `Tick` n'a encore donné à la trame en file.
    let now = host(UnixMillis(T0 + 2_000));
    let output = engine
        .handle(Event::FrameReceived {
            from: A,
            peer: NodeId([0; 32]),
            frame: canonical(&op),
            now,
        })
        .expect("réception");

    assert_eq!(output.ingestions, [Ingestion::Deferred]);
}
