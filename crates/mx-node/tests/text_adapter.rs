//! L'adaptateur du mode texte, avec un vrai nœud en mémoire.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::mx_core::{
    EntityName, EntityPrefix, Hlc, Millis, NodeId, Operation, Priority, PublicKey, UnixMillis,
    Value,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, LocalWrite, Signer, Store, StoreError, Transport,
    TransportError,
};
use matrix::{Action, EngineError, HostTime, Node, NodeBuilder, NodeConfig, Notice};
use mx_node::text::{
    journal_origin, Data, LineReader, Refusal, Reply, TextAdapter, TextHandle, MAX_PENDING_REQUESTS,
};
use mx_store_mem::MemStore;

const START: u64 = 1_700_000_000_000;
const OWN: u8 = 1;
const OTHER: u8 = 2;
const ADMIN: u8 = 0xad;

struct Silent;

impl Transport for Silent {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        None
    }
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn key(seed: u8) -> PublicKey {
    signer(seed).public_key()
}

fn name(text: &str) -> EntityName {
    text.parse().expect("nom")
}

fn signed(
    entity: EntityName,
    payload: Vec<u8>,
    hlc: Hlc,
    priority: Priority,
    seed: u8,
) -> matrix::mx_core::VerifiedOp {
    let op =
        Operation::new(entity, Vec::new(), hlc, key(seed), priority, payload).expect("opération");
    open(seal(&op, &signer(seed)).expect("scellement")).expect("ouverture")
}

/// Registre `t1` : `OWN` et `OTHER` écrivent tout, `OWN` jusqu'à `expires` s'il est donné.
fn registry(expires: Option<Hlc>) -> Registry {
    let mut registry = Registry::new("t1", [key(ADMIN)]).expect("registre");
    let everything: EntityPrefix = "".parse().expect("préfixe");
    for seed in [OWN, OTHER] {
        let enrolment = match expires.filter(|_| seed == OWN) {
            Some(at) => mx_registry::enrolment_with_expiry("t1", &key(seed), at),
            None => mx_registry::enrolment("t1", &key(seed)),
        }
        .expect("enrôlement");
        let grant = mx_registry::acl_grant("t1", &key(seed), &everything).expect("octroi");
        for (entity, payload) in [enrolment, grant] {
            let op = signed(
                entity,
                payload,
                Hlc::from_raw(1_000),
                Priority::Flash,
                ADMIN,
            );
            registry.admit(&op).expect("admission");
        }
    }
    registry
}

/// Un hôte qui donne une écriture telle quelle, sans passer par la lecture.
struct One(Option<LocalWrite>);

impl Adapter for One {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        self.0.take()
    }

    fn publish(&mut self, _update: EntityUpdate) {}
}

fn node<A: Adapter>(adapter: A, store: MemStore, registry: Registry) -> Node<A, Silent> {
    NodeBuilder::new(config())
        .adapter(adapter)
        .transport(Silent)
        .store(store)
        .registry(registry)
        .build()
        .expect("nœud")
}

fn config() -> NodeConfig {
    static FILES: AtomicUsize = AtomicUsize::new(0);
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "text-adapter-{}-{}.key",
        std::process::id(),
        FILES.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&file, [OWN; 32]).expect("identité");
    NodeConfig::from_toml(&format!(
        "[node]\nidentity = {file:?}\n[transport]\nframe_bytes = 1207\n"
    ))
    .expect("configuration")
}

struct Rig {
    node: Node<TextAdapter, Silent>,
    text: TextHandle,
    now: u64,
}

impl Rig {
    fn over(store: MemStore, registry: Registry) -> Self {
        let adapter = TextAdapter::new();
        let text = adapter.handle();
        let node = node(adapter, store, registry);
        Self { node, text, now: 0 }
    }

    fn new() -> Self {
        Self::over(MemStore::new(), registry(None))
    }

    /// Un pas réussi, suivi de ses réponses ; rend toutes les lignes en attente.
    fn step(&mut self) -> Vec<Reply> {
        let now = HostTime::new(UnixMillis(START + self.now), Millis(self.now));
        self.now += 10;
        let notices = self.node.step(now).expect("pas");
        let store = self.node.store();
        self.text
            .stepped(&notices, |entity, hlc| journal_origin(store, entity, hlc));
        lines(&self.text)
    }

    fn write(&self, id: &str, entity: &str, priority: &str, content: &[u8]) {
        let hex: String = content.iter().map(|byte| format!("{byte:02x}")).collect();
        send(&self.text, &request(id, entity, priority, &hex));
    }
}

fn request(id: &str, entity: &str, priority: &str, hex: &str) -> String {
    format!(
        "{{\"v\":1,\"op\":\"write\",\"id\":\"{id}\",\"entity\":\"{entity}\",\
         \"priority\":\"{priority}\",\"hex\":\"{hex}\"}}\n"
    )
}

fn send(text: &TextHandle, line: &str) {
    let mut reader = LineReader::new(line.as_bytes());
    let read = reader.read_request().expect("lecture").expect("ligne");
    text.accept(read).expect("place");
}

fn lines(text: &TextHandle) -> Vec<Reply> {
    let mut lines = Vec::new();
    while let Some(line) = text.next_line() {
        assert!(lines.len() < 1_000, "la file ne se vide pas");
        lines.push(line);
    }
    lines
}

fn published(lines: &[Reply]) -> Vec<&Data> {
    lines
        .iter()
        .filter_map(|line| match line {
            Reply::Data(data) => Some(data),
            _ => None,
        })
        .collect()
}

fn data_of<'a>(lines: &'a [Reply], entity: &str) -> &'a Data {
    published(lines)
        .into_iter()
        .find(|data| data.entity == name(entity))
        .expect("valeur publiée")
}

/// `written <id> <durable>` ou `refused <id> <raison>`, dans l'ordre.
fn answers(lines: &[Reply]) -> Vec<String> {
    lines
        .iter()
        .filter_map(|line| match line {
            Reply::Written { id, durable } => Some(format!("written {} {durable}", id.as_str())),
            Reply::Refused { id, reason, .. } => {
                Some(format!("refused {} {reason:?}", id.as_str()))
            }
            _ => None,
        })
        .collect()
}

const OBS: &str = "/t1/c1/obs/pos/a";
const ALERT: &str = "/t1/c1/obs/alert/a";
const STATE: &str = "/t1/c1/state/mode/a";

#[test]
fn writes_are_answered_in_order_and_durable_says_what_is_committed() {
    let mut rig = Rig::new();
    rig.write("o", OBS, "routine", b"48.85");
    rig.write("f", ALERT, "flash", b"feu");
    rig.write("i", "/t1/c1/obs/pos/b", "immediate", b"1");
    rig.write("s", STATE, "routine", b"patrouille");
    let out = rig.step();
    assert_eq!(
        answers(&out),
        [
            "written o false",
            "written f true",
            "written i false",
            "written s true"
        ]
    );
    assert!(matches!(out[0], Reply::Written { .. }), "réponses d'abord");

    let alert = data_of(&out, ALERT);
    assert_eq!(alert.content, b"feu");
    let origin = alert.origin.expect("origine");
    assert_eq!(
        (origin.priority, origin.author),
        (Priority::Flash, key(OWN))
    );
    assert_eq!(
        data_of(&out, OBS).origin.map(|o| o.priority),
        Some(Priority::Routine)
    );
    let state = data_of(&out, STATE);
    assert_eq!(state.origin, None);
    assert!(state.replay, "premier pas");

    rig.write("o2", OBS, "routine", b"2");
    let out = rig.step();
    assert!(!data_of(&out, OBS).replay);
}

#[test]
fn a_state_value_is_published_as_written_whatever_its_bytes() {
    let mut rig = Rig::new();
    for value in [&b""[..], &[0xff, 0x00, 0x80], &[b'x'; 900]] {
        rig.write("s", STATE, "routine", value);
        let out = rig.step();
        assert_eq!(answers(&out), ["written s true"]);
        assert_eq!(data_of(&out, STATE).content, value);
    }
}

#[test]
fn the_engine_refusals_keep_their_reason() {
    let mut rig = Rig::new();
    rig.write("big", OBS, "routine", &[b'x'; 2_000]);
    rig.write("small", OBS, "routine", b"x");
    let out = rig.step();
    assert_eq!(
        answers(&out),
        ["refused big TooLarge", "written small false"]
    );

    let mut closed = Rig::over(
        MemStore::new(),
        Registry::new("t1", [key(ADMIN)]).expect("registre"),
    );
    closed.write("no", OBS, "routine", b"x");
    let out = closed.step();
    assert_eq!(answers(&out), ["refused no Access"]);
    assert!(matches!(&out[0], Reply::Refused { message, .. }
        if message == "pas le droit d'écrire ce nom"));
}

#[test]
fn of_two_identical_writes_the_second_is_judged_at_the_next_step() {
    // Le droit expire à l'HLC de la première écriture : la seconde vient après.
    let expires = Hlc::from_raw(START << 16);
    let mut rig = Rig::over(MemStore::new(), registry(Some(expires)));
    rig.write("first", STATE, "routine", b"v");
    rig.write("second", STATE, "routine", b"v");
    assert_eq!(answers(&rig.step()), ["written first true"]);
    assert_eq!(answers(&rig.step()), ["refused second Access"]);
}

#[test]
fn a_line_not_understood_is_answered_at_once() {
    let rig = Rig::new();
    send(&rig.text, "pas du JSON\n");
    send(&rig.text, &request("c", "/t1/c1/order/x/a", "routine", ""));
    let out = lines(&rig.text);
    assert!(matches!(out[0], Reply::Error { .. }), "{out:?}");
    assert_eq!(answers(&out), ["refused c Class"]);
}

#[test]
fn no_more_than_256_lines_wait_for_their_reply_to_be_read() {
    let mut rig = Rig::new();
    send(&rig.text, "x\n");
    for n in 1..MAX_PENDING_REQUESTS {
        assert!(rig.text.has_room(), "{n}");
        rig.write(&n.to_string(), OBS, "routine", &n.to_be_bytes());
    }
    assert!(!rig.text.has_room());
    let mut reader = LineReader::new(&b"y\n"[..]);
    let read = reader.read_request().expect("lecture").expect("ligne");
    let refused = rig.text.accept(read.clone()).expect_err("plein");
    assert_eq!(*refused.0, read);

    // Lire une réponse libère une place.
    assert!(rig.text.next_line().is_some());
    assert!(rig.text.has_room());
    send(&rig.text, "y\n");
    assert!(!rig.text.has_room());

    // Un pas ne prend que 64 écritures ; les lire libère autant de places.
    let out = rig.step();
    assert_eq!(answers(&out).len(), 64);
    assert!(rig.text.has_room());
}

#[test]
fn a_failed_step_answers_nothing_and_the_next_one_answers_all() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    send(&text, &request("a", OBS, "routine", "01"));
    assert!(adapter.poll_write().is_some());
    adapter.publish(EntityUpdate {
        entity: name(OBS),
        hlc: Hlc::from_raw(5),
        value: vec![1],
    });
    assert_eq!(text.next_line(), None);
    text.step_failed(|_, _| None);
    let out = lines(&text);
    assert!(
        matches!(&out[..], [Reply::Data(data)] if data.replay),
        "{out:?}"
    );
    text.stepped(&[], |_, _| None);
    assert_eq!(answers(&lines(&text)), ["written a false"]);
}

/// L'écriture que l'adaptateur rend pour la demande `id`, refusée par `error`.
fn rejected(adapter: &mut TextAdapter, id: &str, error: EngineError) -> Notice {
    send(&adapter.handle(), &request(id, OBS, "routine", "01"));
    let write: LocalWrite = adapter.poll_write().expect("écriture");
    Notice::WriteRejected { write, error }
}

#[test]
fn each_engine_error_has_its_word() {
    use matrix::mx_core::{DataClass, HlcError};
    use matrix::ports::ReconcileError;
    use EngineError as E;
    use Refusal as R;

    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    let full = || StoreError::Backend("disque plein".to_owned());
    let sealing = matrix::mx_crypto::SealError::BatchSize(0);
    for (error, word) in [
        (E::UnsupportedClass(DataClass::Order), R::Class),
        (E::Clock(HlcError::Exhausted), R::Clock),
        (E::Store(full()), R::Storage),
        (E::Reconcile(ReconcileError::Store(full())), R::Storage),
        (E::Seal(sealing), R::Internal),
    ] {
        let notice = rejected(&mut adapter, "e", error);
        text.stepped(&[notice], |_, _| None);
        assert_eq!(answers(&lines(&text)), [format!("refused e {word:?}")]);
    }
}

#[test]
fn a_storage_stop_answers_every_request_and_keeps_the_other_notices() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    send(&text, &request("taken", OBS, "flash", "02"));
    adapter.poll_write().expect("écriture");
    let full = EngineError::Store(StoreError::Backend("disque plein".to_owned()));
    let named = rejected(&mut adapter, "named", full);
    send(&text, &request("queued", OBS, "routine", "03"));
    let op = signed(
        name(STATE),
        Vec::new(),
        Hlc::from_raw(1),
        Priority::Routine,
        OTHER,
    );
    let notices = [
        named,
        Notice::Action(Action::Retract(name(ALERT))),
        Notice::Action(Action::WriteBlocked {
            entity: name(STATE),
            op: op.id(),
            author: key(OTHER),
        }),
        Notice::UnknownPeer(NodeId([0; 32])),
    ];
    text.halted(&notices, |_, _| None);
    let out = lines(&text);
    assert_eq!(
        answers(&out),
        [
            "refused taken Storage",
            "refused named Storage",
            "refused queued Storage"
        ]
    );
    let others = [
        Reply::Retracted {
            entity: name(ALERT),
        },
        Reply::Blocked {
            entity: name(STATE),
            author: key(OTHER),
        },
    ];
    assert_eq!(out[3..], others);
}

/// Valeurs que le journal garde d'avant le lancement, écrites par un autre programme.
fn replayed(operations: &[(&str, Vec<u8>, u64, u8)]) -> Vec<Reply> {
    let mut store = MemStore::new();
    for (entity, payload, at, seed) in operations {
        let hlc = Hlc::from_raw((START - 1_000 + at) << 16);
        let op = signed(name(entity), payload.clone(), hlc, Priority::Routine, *seed);
        store.insert(op).expect("journal");
    }
    Rig::over(store, registry(None)).step()
}

fn mutation(tag: u64, value: &[u8]) -> Vec<u8> {
    Value::Array(vec![Value::Unsigned(tag), Value::Bytes(value.to_vec())])
        .encode()
        .expect("CBOR")
}

#[test]
fn of_concurrent_state_values_only_the_winner_is_published() {
    let out = replayed(&[
        (STATE, mutation(0, b"tard"), 2, OWN),
        (STATE, mutation(0, b"tot"), 1, OTHER),
    ]);
    let values = published(&out);
    assert_eq!(values.len(), 1);
    assert_eq!(values[0].content, b"tard");
    assert!(values[0].replay);
}

#[test]
fn a_set_comes_out_in_hexadecimal() {
    let set = "/t1/c1/state/set-vu/a";
    let out = replayed(&[(set, mutation(1, b"abc"), 1, OTHER)]);
    let line = Reply::Data(data_of(&out, set).clone())
        .to_line()
        .expect("ligne");
    // Un tableau CBOR d'un élément, `abc` : jamais de l'UTF-8.
    assert!(line.contains("\"hex\":\"8143616263\""), "{line}");
}

#[test]
fn the_journal_gives_nothing_for_a_value_it_no_longer_holds() {
    let mut store = MemStore::new();
    let hlc = Hlc::from_raw(START << 16);
    let op = signed(name(OBS), b"neuf".to_vec(), hlc, Priority::Immediate, OTHER);
    store.insert(op).expect("journal");
    let older = Hlc::from_raw(hlc.to_raw() - 1);
    assert_eq!(journal_origin(&store, &name(OBS), older), None);
    assert_eq!(journal_origin(&store, &name(ALERT), hlc), None);
}

#[test]
fn a_name_of_the_reserved_cell_never_reaches_the_engine() {
    let mut rig = Rig::new();
    let names = [
        "/t1/_mx/obs/pos/a",
        "/t1/_mx/state/acl/a",
        "/t1/_mx/state/key/a",
    ];
    for entity in names {
        rig.write("mx", entity, "flash", b"x");
        let out = rig.step();
        assert_eq!(answers(&out), ["refused mx Name"], "{entity}");
        assert!(published(&out).is_empty(), "{out:?}");
        let store = rig.node.store();
        assert_eq!(store.heads(&name(entity)), Ok(Vec::new()), "{entity}");
        assert_eq!(store.latest_obs(&name(entity)), Ok(None), "{entity}");
    }
}

/// La lecture refuse `set-`, `map-` et `mapset-` d'après le seul nom : le moteur doit refuser la
/// valeur simple de ces noms-là, et d'aucun autre.
#[test]
fn the_reader_refuses_exactly_the_types_the_engine_cannot_set() {
    let mut rig = Rig::new();
    let mut refused = 0;
    for kind in [
        "mode", "set", "setx", "x-set-a", "map", "mapa", "mapset", "mapsetx", "set-a", "map-a",
        "mapset-a",
    ] {
        let entity = format!("/t1/c1/state/{kind}/a");
        let line = request("w", &entity, "routine", "01");
        let mut reader = LineReader::new(line.as_bytes());
        match reader.read_request().expect("lecture").expect("ligne") {
            Ok(read) => {
                rig.text.accept(Ok(read)).expect("place");
                assert_eq!(answers(&rig.step()), ["written w true"], "{entity}");
            }
            Err(rejection) => {
                assert!(matches!(
                    Reply::from(rejection),
                    Reply::Refused {
                        reason: Refusal::Unsupported,
                        ..
                    }
                ));
                refused += 1;
                // La même écriture, portée au moteur sans passer par la lecture.
                let write = LocalWrite {
                    entity: name(&entity),
                    priority: Priority::Routine,
                    payload: mutation(0, &[1]),
                };
                let now = HostTime::new(UnixMillis(START + rig.now), Millis(rig.now));
                let mut direct = node(One(Some(write)), MemStore::new(), registry(None));
                let notices = direct.step(now).expect("pas");
                assert!(
                    matches!(&notices[..], [Notice::WriteRejected { error, .. }]
                        if format!("{error:?}") == "Mutation(WrongType)"),
                    "{entity} : {notices:?}"
                );
            }
        }
    }
    assert_eq!(refused, 3);
}

/// Un `state` à deux valeurs concurrentes : la première écriture cite deux parents, qu'elle
/// fusionne ; les suivantes n'en citent qu'un.
fn two_heads() -> Rig {
    let mut store = MemStore::new();
    for (at, seed) in [(1, OWN), (2, OTHER)] {
        let hlc = Hlc::from_raw((START - 1_000 + at) << 16);
        let payload = mutation(0, b"x");
        let op = signed(name(STATE), payload, hlc, Priority::Routine, seed);
        store.insert(op).expect("journal");
    }
    Rig::over(store, registry(None))
}

#[test]
fn a_write_identical_to_an_unanswered_one_waits_and_nothing_passes_it() {
    // Tient dans une trame avec un parent, pas avec deux.
    let big = [7; 1_078];
    let mut rig = two_heads();
    rig.write("b1", STATE, "routine", &big);
    rig.write("small", STATE, "routine", b"s");
    rig.write("b2", STATE, "routine", &big);
    rig.write("after", OBS, "routine", b"a");
    assert_eq!(
        answers(&rig.step()),
        ["refused b1 TooLarge", "written small true"]
    );
    assert!(rig.text.has_queued());
    assert_eq!(
        answers(&rig.step()),
        ["written b2 true", "written after false"]
    );
    assert!(!rig.text.has_queued());
}

#[test]
fn an_identical_write_also_waits_across_a_failed_step() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    send(&text, &request("a1", OBS, "routine", "01"));
    assert!(adapter.poll_write().is_some());
    send(&text, &request("a2", OBS, "routine", "01"));
    assert_eq!(adapter.poll_write(), None);
    text.step_failed(|_, _| None);
    assert_eq!(adapter.poll_write(), None);
    text.stepped(&[], |_, _| None);
    assert_eq!(answers(&lines(&text)), ["written a1 false"]);
    assert!(adapter.poll_write().is_some());
    text.stepped(&[], |_, _| None);
    assert_eq!(answers(&lines(&text)), ["written a2 false"]);
}

#[test]
fn writes_taken_by_a_failed_step_still_count_among_the_256() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    for n in 0..MAX_PENDING_REQUESTS {
        send(&text, &request("r", OBS, "routine", &format!("{n:04x}")));
    }
    for _ in 0..3 {
        adapter.poll_write().expect("écriture");
    }
    text.step_failed(|_, _| None);
    assert!(!text.has_room());
}

#[test]
fn after_a_storage_stop_a_new_request_is_refused_at_once() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    text.halted(&[], |_, _| None);
    send(&text, &request("late", OBS, "routine", "01"));
    assert_eq!(answers(&lines(&text)), ["refused late Storage"]);
    assert_eq!(adapter.poll_write(), None);
}

#[test]
fn the_origin_lookup_may_call_the_handle_back() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    adapter.publish(EntityUpdate {
        entity: name(OBS),
        hlc: Hlc::from_raw(5),
        value: vec![1],
    });
    let (done, finished) = std::sync::mpsc::channel();
    // Dans un fil à part : un verrou tenu pendant `origin` bloquerait sans fin.
    std::thread::spawn(move || {
        let handle = text.clone();
        text.stepped(&[], |_, _| {
            assert!(handle.has_room());
            None
        });
        done.send(published(&lines(&text)).len())
    });
    let published = finished.recv_timeout(std::time::Duration::from_secs(10));
    assert_eq!(published, Ok(1));
}

#[test]
fn closing_refuses_what_waits_and_what_comes_as_stopping() {
    let mut adapter = TextAdapter::new();
    let text = adapter.handle();
    send(&text, &request("waiting", OBS, "routine", "01"));
    text.close();
    send(&text, &request("late", OBS, "routine", "02"));
    assert_eq!(adapter.poll_write(), None);
    let said: Vec<String> = std::iter::from_fn(|| text.next_line())
        .map(|line| line.to_line().expect("ligne"))
        .collect();
    assert_eq!(said.len(), 2, "{said:?}");
    for (line, id) in said.iter().zip(["waiting", "late"]) {
        for part in [
            format!(r#""type":"refused","id":"{id}","reason":"stopping""#),
            "nœud en cours d'arrêt : refaire la demande à la relance".to_owned(),
        ] {
            assert!(line.contains(&part), "{line}");
        }
    }
}
