//! Écritures posées sur des écritures qu'un horizon de révocation retire : ce qu'une écriture
//! locale cite.

use std::rc::Rc;

use mx_core::{NodeId, OpId, Operation, Priority, PublicKey, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, Ingestion, LinkId, Output};
use mx_ports::{AllowAll, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::support::{
    host, name, registry_enrolling, revocation_op, sealed, set, signer, state_at, CountingStore,
    ADMIN_SEED, REFERENCE_HLC, REFERENCE_SEED,
};

const ENTITY: &str = "/t1/c42/state/track/7f3a";
const NODE_SEED: [u8; 32] = [0x09; 32];
/// La clé capturée, révoquée à [`HORIZON`].
const CAPTURED: [u8; 32] = [0x0c; 32];
const HONEST: [u8; 32] = REFERENCE_SEED;
const BASE: u64 = REFERENCE_HLC;
const HORIZON: u64 = BASE + 50;
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);

type TestEngine<S = MemStore> = Engine<S, Ed25519Signer, AllowAll>;

fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

fn engine_on<S: Store>(store: S) -> TestEngine<S> {
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn node() -> TestEngine {
    engine_on(MemStore::new())
}

fn receive<S: Store>(engine: &mut TestEngine<S>, op: &Operation, seed: [u8; 32]) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception")
}

fn inserted(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

/// Reçoit une écriture `state` de `seed`, datée `BASE + offset`, sur `parents`.
fn put<S: Store>(
    engine: &mut TestEngine<S>,
    seed: [u8; 32],
    offset: u64,
    parents: &[OpId],
) -> OpId {
    let value = offset.to_be_bytes().to_vec();
    let op = state_at(seed, ENTITY, BASE + offset, parents.to_vec(), value);
    inserted(&receive(engine, &op, seed))
}

/// Empile sur `under` une chaîne de `len` écritures de la clé capturée, d'après l'horizon, datées
/// à partir de `BASE + offset`, et rend la dernière.
fn pile<S: Store>(engine: &mut TestEngine<S>, under: OpId, len: u64, offset: u64) -> OpId {
    (0..len).fold(under, |parent, rank| {
        put(engine, CAPTURED, offset + rank, &[parent])
    })
}

/// `V` valide, `len` écritures retirées dessus, puis `X` d'une clé honnête ; rend `(V, X)`.
fn scene<S: Store>(engine: &mut TestEngine<S>, len: u64) -> (OpId, OpId) {
    let valid = put(engine, HONEST, 10, &[]);
    let top = pile(engine, valid, len, 100);
    let above = put(engine, HONEST, 900, &[top]);
    (valid, above)
}

fn revoke_at<S: Store>(engine: &mut TestEngine<S>, seed: [u8; 32], horizon: u64, hlc: u64) {
    let op = revocation_op(&key(seed), horizon, hlc, Vec::new());
    receive(engine, &op, ADMIN_SEED);
}

fn revoke<S: Store>(engine: &mut TestEngine<S>) {
    revoke_at(engine, CAPTURED, HORIZON, 2_000);
}

fn write<S: Store>(engine: &mut TestEngine<S>) -> OpId {
    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(ENTITY),
                priority: Priority::Routine,
                payload: set(b"y"),
            },
            now: host(NOW),
        })
        .expect("écriture locale");
    inserted(&output)
}

fn parents<S: Store>(engine: &TestEngine<S>, id: OpId) -> Vec<OpId> {
    let held = engine.store().get(&id).expect("lecture").expect("stockée");
    held.op().parents().to_vec()
}

/// Ce que cite une écriture locale faite après la révocation.
fn cited_after_revoking(engine: &mut TestEngine) -> Vec<OpId> {
    revoke(engine);
    let written = write(engine);
    parents(engine, written)
}

fn sorted(mut ids: Vec<OpId>) -> Vec<OpId> {
    ids.sort_unstable();
    ids
}

#[test]
fn a_local_write_cites_the_valid_write_under_a_cut_head() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    pile(&mut engine, valid, 1, 100);

    assert_eq!(cited_after_revoking(&mut engine), vec![valid]);
}

#[test]
fn a_local_write_cites_a_write_that_stands_on_a_cut_one_and_no_cut_write() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 1);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn a_local_write_over_cut_writes_only_cites_nothing() {
    let mut engine = node();
    put(&mut engine, CAPTURED, 100, &[]);

    assert_eq!(cited_after_revoking(&mut engine), Vec::new());
}

#[test]
fn a_write_stays_cited_when_its_honest_author_is_revoked_after_it() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 1);
    put(&mut engine, HONEST, 960, &[above]);
    revoke_at(&mut engine, HONEST, BASE + 950, 3_000);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn a_local_write_cites_a_write_over_twelve_cut_writes() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 12);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn a_local_write_does_not_cite_a_write_over_thirteen_cut_writes() {
    let mut engine = node();
    let (valid, _) = scene(&mut engine, 13);

    assert_eq!(cited_after_revoking(&mut engine), vec![valid]);
}

#[test]
fn three_piles_of_three_cut_writes_do_not_block() {
    let mut engine = node();
    let tops: Vec<OpId> = [10, 11, 12]
        .into_iter()
        .map(|offset| {
            let valid = put(&mut engine, HONEST, offset, &[]);
            pile(&mut engine, valid, 3, offset * 10)
        })
        .collect();
    let above = put(&mut engine, HONEST, 900, &tops);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn the_count_does_not_go_past_a_write_that_is_not_cut() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 7, 100);
    let middle = put(&mut engine, HONEST, 500, &[top]);
    let top = pile(&mut engine, middle, 7, 600);
    let above = put(&mut engine, HONEST, 900, &[top]);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn a_write_over_two_writes_that_each_stand_on_seven_cut_writes_is_not_blocked() {
    let mut engine = node();
    let [first, second] = [(10, 100), (11, 200)].map(|(root, offset)| {
        let valid = put(&mut engine, HONEST, root, &[]);
        let top = pile(&mut engine, valid, 7, offset);
        put(&mut engine, HONEST, offset + 50, &[top])
    });
    let above = put(&mut engine, HONEST, 900, &[first, second]);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

/// Une pile retirée de sept écritures sur `V`, qui se sépare en deux branches de `left` et `right`
/// sous une même écriture `X` ; rend `(V, X)` et ce qu'une écriture locale cite.
fn forked(left: u64, right: u64) -> (OpId, OpId, Vec<OpId>) {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let trunk = pile(&mut engine, valid, 7, 100);
    let left = pile(&mut engine, trunk, left, 200);
    let right = pile(&mut engine, trunk, right, 300);
    let above = put(&mut engine, HONEST, 900, &[left, right]);
    (valid, above, cited_after_revoking(&mut engine))
}

#[test]
fn cut_writes_shared_by_two_branches_are_counted_once() {
    let (_, above, cited) = forked(3, 2);

    assert_eq!(cited, vec![above]);
}

#[test]
fn the_cut_writes_of_all_branches_are_added_up() {
    let (valid, _, cited) = forked(3, 3);

    assert_eq!(cited, vec![valid]);
}

#[test]
fn a_descendant_of_a_blocked_write_is_not_cited() {
    let mut engine = node();
    let (valid, above) = scene(&mut engine, 13);
    put(&mut engine, HONEST, 901, &[above]);

    assert_eq!(cited_after_revoking(&mut engine), vec![valid]);
}

#[test]
fn more_than_three_writes_under_cut_heads_are_merged_without_citing_a_cut_one() {
    let mut engine = node();
    let mut valid = Vec::new();
    for offset in 10..14 {
        let root = put(&mut engine, HONEST, offset, &[]);
        pile(&mut engine, root, 1, offset * 10);
        valid.push(root);
    }

    let mut cited = Vec::new();
    for parent in cited_after_revoking(&mut engine) {
        let held = engine
            .store()
            .get(&parent)
            .expect("lecture")
            .expect("tenue");
        if held.op().author() == key(NODE_SEED) {
            cited.extend_from_slice(held.op().parents());
        } else {
            cited.push(parent);
        }
    }

    assert_eq!(sorted(cited), sorted(valid));
}

/// `(get, heads, entity_ops)` d'une écriture locale sur une entité dont l'état est en mémoire,
/// avant et après la révocation.
fn reads_of_a_local_write(revoked: bool) -> (usize, usize, usize) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, 1);
    if revoked {
        revoke(&mut engine);
    }
    write(&mut engine);
    reads.reset();

    write(&mut engine);

    reads.totals()
}

#[test]
fn without_a_known_revocation_a_local_write_reads_no_more_of_the_journal() {
    assert_eq!(reads_of_a_local_write(false), (1, 2, 0));
}

#[test]
fn with_a_known_revocation_a_local_write_reads_the_history_once() {
    assert_eq!(reads_of_a_local_write(true).2, 1);
}
