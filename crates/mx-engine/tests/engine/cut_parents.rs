//! Écritures posées sur des écritures qu'un horizon de révocation retire : ce qu'une écriture
//! locale cite.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{
    Hlc, Millis, NodeId, OpId, Operation, ParentPrefix, Priority, PublicKey, UnixMillis,
};
use mx_crypto::{name_short_id, open, open_compressed, Ed25519Signer};
use mx_custody::{GuardFactor, RetransmitConfig, RetransmitSeed};
use mx_engine::{
    decode_frame, encode_envelope_frame, encode_parents_request_frame, Action, Engine,
    EngineConfig, Event, FrameBody, HostTime, Ingestion, LinkId, Output, ParentsRequest,
    ReleasedBytes,
};
use mx_ports::{AllowAll, Frame, LocalWrite, Signer, Store};
use mx_store_mem::MemStore;

use crate::cut_parents_retained::{engine_with, refused_write, ENROLLED, ENTITIES};
use crate::support::{
    host, name, open_link, open_link_at, registry_enrolling, revocation_op, sealed, set, signer,
    state_at, stored_ops, verified, CountingStore, FlakyStore, Observer, ADMIN_SEED, REFERENCE_HLC,
    REFERENCE_SEED,
};

pub(crate) const ENTITY: &str = "/t1/c42/state/track/7f3a";
pub(crate) const NODE_SEED: [u8; 32] = [0x09; 32];
/// La clé capturée, révoquée à [`HORIZON`].
pub(crate) const CAPTURED: [u8; 32] = [0x0c; 32];
pub(crate) const HONEST: [u8; 32] = REFERENCE_SEED;
pub(crate) const BASE: u64 = REFERENCE_HLC;
pub(crate) const HORIZON: u64 = BASE + 50;
pub(crate) const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
pub(crate) const FROM: LinkId = LinkId(7);

pub(crate) type TestEngine<S = MemStore> = Engine<S, Ed25519Signer, AllowAll>;

pub(crate) fn key(seed: [u8; 32]) -> PublicKey {
    signer(seed).public_key()
}

pub(crate) fn engine_on<S: Store>(store: S) -> TestEngine<S> {
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry_enrolling(&[key(NODE_SEED), key(HONEST), key(CAPTURED)]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

pub(crate) fn node() -> TestEngine {
    engine_on(MemStore::new())
}

pub(crate) fn receive<S: Store>(
    engine: &mut TestEngine<S>,
    op: &Operation,
    seed: [u8; 32],
) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
            now: host(NOW),
        })
        .expect("réception")
}

pub(crate) fn inserted(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

/// Reçoit une écriture `state` de `seed`, datée `BASE + offset`, sur `parents`.
pub(crate) fn put<S: Store>(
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
pub(crate) fn pile<S: Store>(
    engine: &mut TestEngine<S>,
    under: OpId,
    len: u64,
    offset: u64,
) -> OpId {
    (0..len).fold(under, |parent, rank| {
        put(engine, CAPTURED, offset + rank, &[parent])
    })
}

/// `V` valide, `len` écritures retirées dessus, puis `X` d'une clé honnête ; rend `(V, X)`.
pub(crate) fn scene<S: Store>(engine: &mut TestEngine<S>, len: u64) -> (OpId, OpId) {
    let valid = put(engine, HONEST, 10, &[]);
    let top = pile(engine, valid, len, 100);
    let above = put(engine, HONEST, 900, &[top]);
    (valid, above)
}

pub(crate) fn revoke_at<S: Store>(
    engine: &mut TestEngine<S>,
    seed: [u8; 32],
    horizon: u64,
    hlc: u64,
) -> Output {
    let op = revocation_op(&key(seed), horizon, hlc, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

pub(crate) fn revoke<S: Store>(engine: &mut TestEngine<S>) -> Output {
    revoke_at(engine, CAPTURED, HORIZON, 2_000)
}

pub(crate) fn write<S: Store>(engine: &mut TestEngine<S>) -> OpId {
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

pub(crate) fn parents<S: Store>(engine: &TestEngine<S>, id: OpId) -> Vec<OpId> {
    let held = engine.store().get(&id).expect("lecture").expect("stockée");
    held.op().parents().to_vec()
}

/// Ce que cite une écriture locale faite après la révocation.
fn cited_after_revoking(engine: &mut TestEngine) -> Vec<OpId> {
    revoke(engine);
    let written = write(engine);
    parents(engine, written)
}

pub(crate) fn sorted(mut ids: Vec<OpId>) -> Vec<OpId> {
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

/// La révocation arrive sur un magasin qui ne sert que `lists` listes d'entité. Rend vrai pour
/// chacun : l'événement aboutit ; `follow` ne relit ensuite rien.
fn revocation_served(
    prepare: fn(&mut TestEngine<CountingStore>),
    follow: fn(&mut TestEngine<CountingStore>),
    lists: usize,
) -> (bool, bool) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    prepare(&mut engine);
    let op = revocation_op(&key(REVOKED), HORIZON, 2_000, Vec::new());

    reads.lists_left.set(Some(lists));
    let handled = engine.handle(Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame: encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient"),
        now: host(NOW),
    });
    reads.lists_left.set(None);
    reads.reset();
    follow(&mut engine);

    (handled.is_ok(), reads.totals().2 == 0)
}

/// Les listes que la révocation demande au recalcul de la valeur publiée, puis aux avis. La
/// première manque à l'événement s'il échoue ; la seconde laisse l'entité à relire.
fn reads_at_the_revocation(
    prepare: fn(&mut TestEngine<CountingStore>),
    follow: fn(&mut TestEngine<CountingStore>),
) -> [usize; 2] {
    let served = |lists| revocation_served(prepare, follow, lists);
    let recalculation = (0..8).find(|lists| served(*lists).0).expect("aboutit");
    let both = (0..8).find(|lists| served(*lists).1).expect("retenue");
    [recalculation, both - recalculation]
}

/// `(get, heads, entity_ops)` de la première écriture locale sur une entité dont l'état est en
/// mémoire, avant et après la révocation.
fn reads_of_a_local_write(revoked: bool) -> (usize, (usize, usize, usize)) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, 1);
    write(&mut engine);
    reads.reset();
    if revoked {
        revoke(&mut engine);
    }
    let at_revocation = reads.totals().2;
    reads.reset();

    write(&mut engine);

    (at_revocation, reads.totals())
}

#[test]
fn without_a_known_revocation_the_first_local_write_does_not_read_the_history() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, 1);
    reads.reset();

    write(&mut engine);

    assert_eq!(reads.totals().2, 0);
}

#[test]
fn without_a_known_revocation_a_local_write_reads_no_more_of_the_journal() {
    assert_eq!(reads_of_a_local_write(false).1, (1, 2, 0));
}

#[test]
fn the_first_local_write_after_a_revocation_reads_the_history_once() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, 1);
    write(&mut engine);
    reads.reset();
    revoke(&mut engine);
    let at_revocation = reads.totals().2;
    let mut lists = || {
        reads.reset();
        write(&mut engine);
        reads.totals().2
    };
    let (first, next) = (lists(), lists());
    reads.reset();
    let heads = engine.store().heads(&name(ENTITY)).expect("têtes");
    put(&mut engine, HONEST, 950, &heads);
    let other_kind = reads.totals().2;
    let recalculation = lists_of_the_recalculation(|engine| {
        scene(engine, 1);
        write(engine);
    });

    // Une lecture pour le recalcul, aucune pour les avis, une à la première utilisation.
    assert_eq!(
        (
            recalculation,
            at_revocation - recalculation,
            first,
            next,
            other_kind
        ),
        (1, 0, 1, 0, 0)
    );
}

/// Les listes que la révocation demande au recalcul de la valeur publiée : sans elles l'événement
/// échoue.
fn lists_of_the_recalculation(prepare: fn(&mut TestEngine<CountingStore>)) -> usize {
    (0..8)
        .find(|lists| revocation_served(prepare, |_| {}, *lists).0)
        .expect("aboutit")
}

#[test]
fn twelve_cut_writes_under_a_write_do_not_block_it_when_the_entity_holds_one_more() {
    let mut engine = node();
    let (valid, above) = scene(&mut engine, 12);
    put(&mut engine, CAPTURED, 70, &[valid]);

    assert_eq!(cited_after_revoking(&mut engine), vec![above]);
}

#[test]
fn no_descendant_of_a_blocked_write_is_cited_whatever_its_identifier() {
    let mut engine = node();
    let (valid, above) = scene(&mut engine, 13);
    let children: Vec<OpId> = (901..909)
        .map(|offset| put(&mut engine, HONEST, offset, &[above]))
        .collect();
    assert!(children.iter().any(|child| *child < above), "un avant");
    assert!(children.iter().any(|child| *child > above), "un après");

    assert_eq!(cited_after_revoking(&mut engine), vec![valid]);
}

/// Lectures d'une écriture locale sur une entité qui porte `cut` écritures retirées, la révocation
/// connue et l'entité déjà écrite une fois.
fn reads_of_a_second_write(cut: u64) -> (usize, usize, usize) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, cut);
    revoke(&mut engine);
    write(&mut engine);
    reads.reset();

    write(&mut engine);

    reads.totals()
}

#[test]
fn with_no_cut_write_a_second_local_write_reads_as_without_a_revocation() {
    assert_eq!(reads_of_a_second_write(0), reads_of_a_local_write(false).1);
}

#[test]
fn with_five_cut_writes_a_second_local_write_does_not_read_the_history() {
    assert_eq!(reads_of_a_second_write(5).2, 0);
}

#[test]
fn with_thirteen_cut_writes_a_second_local_write_does_not_read_the_history() {
    assert_eq!(reads_of_a_second_write(13).2, 0);
}

/// La clé que ces essais révoquent à [`HORIZON`].
const REVOKED: [u8; 32] = [0x0c; 32];

fn keys() -> [PublicKey; 3] {
    [key(NODE_SEED), key(HONEST), key(REVOKED)]
}

/// Les écritures que `actions` annonce bloquées, triées.
pub(crate) fn blocked(actions: &[Action]) -> Vec<OpId> {
    sorted(
        actions
            .iter()
            .filter_map(|action| match action {
                Action::WriteBlocked { op, .. } => Some(*op),
                _ => None,
            })
            .collect(),
    )
}

/// Comme [`revoke`], et rend ce que le nœud produit.
pub(crate) fn revocation<S: Store>(engine: &mut TestEngine<S>, horizon: u64, hlc: u64) -> Output {
    let op = revocation_op(&key(REVOKED), horizon, hlc, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

pub(crate) fn tick<S: Store>(engine: &mut TestEngine<S>) -> Output {
    engine.handle(Event::Tick { now: host(NOW) }).expect("tic")
}

/// Une retirée de plus, sur une autre branche : l'entité en compte alors une de plus que ce qui
/// est sous l'écriture essayée.
fn elsewhere<S: Store>(engine: &mut TestEngine<S>, under: &[OpId]) {
    put(engine, REVOKED, 70, under);
}

#[test]
fn a_write_over_twelve_cut_writes_is_not_reported() {
    let mut engine = node();
    let (valid, _) = scene(&mut engine, 12);
    elsewhere(&mut engine, &[valid]);

    let output = revocation(&mut engine, HORIZON, 2_000);

    assert_eq!(blocked(&output.actions), Vec::new());
}

#[test]
fn a_write_over_thirteen_cut_writes_is_reported_when_the_revocation_arrives() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 13);

    let output = revocation(&mut engine, HORIZON, 2_000);

    let notices: Vec<&Action> = output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::WriteBlocked { .. }))
        .collect();
    assert_eq!(
        notices,
        vec![&Action::WriteBlocked {
            entity: name(ENTITY),
            op: above,
            author: key(HONEST),
        }]
    );
}

#[test]
fn a_write_received_over_thirteen_cut_writes_is_reported_as_it_is_inserted() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 13, 100);
    revoke(&mut engine);
    let op = state_at(HONEST, ENTITY, BASE + 900, vec![top], b"x".to_vec());

    let output = receive(&mut engine, &op, HONEST);

    assert_eq!(blocked(&output.actions), vec![inserted(&output)]);
}

#[test]
fn a_blocked_write_is_reported_once() {
    let mut engine = node();
    scene(&mut engine, 13);
    revoke(&mut engine);

    let lowered = revocation(&mut engine, HORIZON - 1, 3_000);

    assert_eq!(blocked(&lowered.actions), Vec::new());
    assert_eq!(blocked(&tick(&mut engine).actions), Vec::new());
}

#[test]
fn a_descendant_of_a_blocked_write_is_reported() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 13);
    let child = put(&mut engine, HONEST, 901, &[above]);

    let output = revocation(&mut engine, HORIZON, 2_000);

    assert_eq!(blocked(&output.actions), sorted(vec![above, child]));
}

#[test]
fn a_cut_write_is_never_reported_as_blocked() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 13);
    put(&mut engine, REVOKED, 901, &[above]);

    let output = revocation(&mut engine, HORIZON, 2_000);

    assert_eq!(blocked(&output.actions), vec![above]);
}

/// Un nœud redémarré sur le journal `held`, qui connaît déjà la révocation.
pub(crate) fn restarted(held: &MemStore) -> TestEngine {
    let mut store = MemStore::new();
    for op in stored_ops(held) {
        store.insert(op).expect("insertion");
    }
    let mut registry = registry_enrolling(&keys());
    let op = revocation_op(&key(REVOKED), HORIZON, 2_000, Vec::new());
    registry
        .admit(&verified(&op, ADMIN_SEED))
        .expect("révocation valide");
    Engine::with_access(
        store,
        signer(NODE_SEED),
        registry,
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

#[test]
fn a_restarted_node_reports_a_blocked_write_again_once() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 13);
    revoke(&mut engine);
    let mut engine = restarted(engine.store());

    let first = tick(&mut engine);

    assert_eq!(blocked(&first.actions), vec![above]);
    assert_eq!(blocked(&tick(&mut engine).actions), Vec::new());
}

#[test]
fn a_restarted_node_reports_the_write_above_twenty_and_sixty_cut_writes() {
    for len in [20, 60] {
        let mut engine = node();
        let (_, above) = scene(&mut engine, len);
        revoke(&mut engine);
        let mut engine = restarted(engine.store());

        assert_eq!(blocked(&tick(&mut engine).actions), vec![above], "{len}");
    }
}

/// Une de plus qu'une page de noms lue au démarrage.
#[test]
fn a_restarted_node_reports_the_blocked_writes_of_seventeen_entities() {
    let mut engine = node();
    let mut above = Vec::new();
    for rank in 0..17u64 {
        let entity = format!("/t1/c42/state/track/{rank:04x}");
        let mut parents = Vec::new();
        for step in 0..15u64 {
            let seed = if (1..14).contains(&step) {
                REVOKED
            } else {
                HONEST
            };
            let offset = if step == 0 {
                10
            } else {
                100 + rank * 20 + step
            };
            let value = offset.to_be_bytes().to_vec();
            let op = state_at(seed, &entity, BASE + offset, parents, value);
            parents = vec![inserted(&receive(&mut engine, &op, seed))];
        }
        above.extend(parents);
    }
    revoke(&mut engine);
    let mut engine = restarted(engine.store());

    let output = tick(&mut engine);

    assert_eq!(blocked(&output.actions), sorted(above));
}

#[test]
fn a_notice_lost_with_a_failing_disk_comes_back_after_a_restart() {
    let fail = Rc::new(Cell::new(false));
    let mut engine = engine_on(FlakyStore::new(Rc::clone(&fail)));
    let (_, above) = scene(&mut engine, 13);
    let output = revocation(&mut engine, HORIZON, 2_000);
    assert_eq!(blocked(&output.actions), vec![above]);
    fail.set(true);
    assert!(engine.commit().is_err(), "l'hôte jette alors les actions");

    let mut engine = restarted(engine.store().inner());

    assert_eq!(blocked(&tick(&mut engine).actions), vec![above]);
}

#[test]
fn a_spread_recalculation_reports_the_blocked_write_on_the_tick_that_does_it() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine: TestEngine = Engine::with_access(
        MemStore::new(),
        signer(NODE_SEED),
        registry_enrolling(&keys()),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let (_, above) = scene(&mut engine, 13);

    let at_once = revocation(&mut engine, HORIZON, 2_000);

    assert_eq!(blocked(&at_once.actions), Vec::new());
    assert_eq!(blocked(&tick(&mut engine).actions), vec![above]);
}

/// Un nœud qui ne retient qu'une entité.
pub(crate) fn one_place<S: Store>(store: S) -> TestEngine<S> {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    engine_with(store, registry_enrolling(&keys()), config)
}

/// Une écriture refusée sur une autre entité : un nœud à une place ne retient plus [`ENTITY`], et
/// garde sa valeur fusionnée.
pub(crate) fn evict<S: Store>(engine: &mut TestEngine<S>) {
    refused_write(engine, ENTITIES[1], host(NOW));
}

/// La révocation arrive sur un disque qui ne sert que `served` lectures, puis elle est relivrée
/// sur un disque sain. Rend vrai si l'avis vient sans redémarrage.
fn after_a_revocation_on_a_failing_disk(served: usize) -> bool {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let gets_left = Rc::clone(&store.gets_left);
    let mut engine = engine_on(store);
    let (valid, above) = scene(&mut engine, 13);
    let op = revocation_op(&key(REVOKED), HORIZON, 2_000, Vec::new());

    gets_left.set(served);
    let failed = engine.handle(Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame: encode_envelope_frame(&sealed(&op, ADMIN_SEED), 400).expect("tient"),
        now: host(NOW),
    });
    gets_left.set(usize::MAX);

    let mut actions = failed.map(|output| output.actions).unwrap_or_default();
    actions.extend(receive(&mut engine, &op, ADMIN_SEED).actions);
    actions.extend(tick(&mut engine).actions);
    let now = blocked(&actions);
    assert!(now.is_empty() || now == vec![above], "{served} lectures");
    let written = write(&mut engine);
    assert_eq!(parents(&engine, written), vec![valid], "{served} lectures");
    let mut again = restarted(engine.store().inner());
    let after_restart = tick(&mut again).actions;
    assert_eq!(blocked(&after_restart), vec![above], "{served} lectures");
    !now.is_empty()
}

/// L'avis vient sans redémarrage ou au redémarrage selon le moment de la panne ; dans les deux cas
/// rien de faux n'est retenu.
#[test]
fn a_journal_that_fails_during_the_revocation_delays_the_notice_and_keeps_nothing_wrong() {
    let at_once: Vec<bool> = (0..96).map(after_a_revocation_on_a_failing_disk).collect();

    assert_eq!(at_once.first(), Some(&false));
    assert_eq!(at_once.last(), Some(&true));
}

#[test]
fn a_notice_that_the_journal_delays_comes_at_the_next_event() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let broken = Rc::clone(&store.broken_get);
    let mut engine = one_place(store);
    let valid = put(&mut engine, HONEST, 10, &[]);
    // Lu seulement en remontant les retirées : le parent direct, lui, se lit.
    let deep = put(&mut engine, CAPTURED, 100, &[valid]);
    let top = pile(&mut engine, deep, 12, 101);
    // Seconde tête, la seule que porte la valeur fusionnée : ni la fusion ni le contrôle
    // d'équivoque n'ont alors à remonter les retirées.
    let other = put(&mut engine, HONEST, 21, &[valid]);
    assert!(other > top, "la fusion trouve d'abord la seconde tête");
    revoke(&mut engine);
    evict(&mut engine);
    let op = state_at(HONEST, ENTITY, BASE + 900, vec![other, top], b"x".to_vec());

    broken.set(Some(deep));
    let output = receive(&mut engine, &op, HONEST);
    assert_eq!(blocked(&output.actions), Vec::new());
    broken.set(None);

    assert_eq!(blocked(&tick(&mut engine).actions), vec![inserted(&output)]);
}

#[test]
fn a_notice_does_not_wait_for_a_journal_scan() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let fail_scan = Rc::clone(&store.fail_scan);
    let mut engine = one_place(store);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 13, 100);
    revoke(&mut engine);
    evict(&mut engine);
    let op = state_at(HONEST, ENTITY, BASE + 900, vec![top], b"x".to_vec());

    fail_scan.set(true);
    let output = receive(&mut engine, &op, HONEST);

    assert_eq!(blocked(&output.actions), vec![inserted(&output)]);
}

pub(crate) const SECOND: LinkId = LinkId(8);

/// Les écritures que portent les trames envoyées sur `to` par `actions`.
pub(crate) fn sent_ids(actions: &[Action], to: LinkId, held: &MemStore) -> Vec<OpId> {
    let observer = Observer {
        keys: [keys().as_slice(), &[key(ENROLLED), key(ADMIN_SEED)]].concat(),
        names: vec![name(ENTITY), name(ENTITIES[1])],
        store: held,
    };
    let mut ids = Vec::new();
    for action in actions {
        let Action::Send { to: link, frame } = action else {
            continue;
        };
        if *link != to {
            continue;
        }
        let items = match decode_frame(frame).expect("trame valide") {
            FrameBody::Composite(items) => items,
            body => vec![body],
        };
        for item in items {
            match item {
                FrameBody::Envelope(envelope) => ids.push(open(envelope).expect("signée").id()),
                FrameBody::CompressedUnit(unit) => {
                    ids.push(open_compressed(&unit, &observer).expect("résolvable").id());
                }
                _ => {}
            }
        }
    }
    ids
}

/// Remet la demande `request` au nœud et rend tout ce qu'il émet jusqu'à n'avoir plus rien
/// d'immédiat.
fn ask<S: Store>(engine: &mut TestEngine<S>, request: &ParentsRequest) -> Vec<Action> {
    let frame = encode_parents_request_frame(request, 200).expect("tient");
    let mut actions = received(engine, frame).actions;
    for _ in 0..8 {
        actions.extend(tick(engine).actions);
    }
    actions
}

pub(crate) fn received<S: Store>(engine: &mut TestEngine<S>, frame: Frame) -> Output {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

/// Vrai si le nœud répond `X` à une demande de parents, `X` étant sur `len` écritures retirées.
fn answers_a_parent_request(len: u64) -> bool {
    let mut engine = node();
    open_link(&mut engine, FROM);
    let (valid, above) = scene(&mut engine, len);
    elsewhere(&mut engine, &[valid]);
    revoke(&mut engine);
    let request = ParentsRequest::new(vec![above.prefix()], Vec::new()).expect("demande");

    let actions = ask(&mut engine, &request);

    sent_ids(&actions, FROM, engine.store()).contains(&above)
}

#[test]
fn a_parent_request_is_answered_with_a_write_over_twelve_cut_writes() {
    assert!(answers_a_parent_request(12));
}

#[test]
fn a_parent_request_is_not_answered_with_a_blocked_write() {
    assert!(!answers_a_parent_request(13));
}

/// Vrai si le nœud répond à une demande de nom quand la seule écriture non retirée de l'entité est
/// sur `len` écritures retirées.
fn answers_a_name_request(len: u64) -> bool {
    let mut engine = node();
    open_link(&mut engine, FROM);
    let root = put(&mut engine, REVOKED, 100, &[]);
    let top = pile(&mut engine, root, len - 1, 101);
    put(&mut engine, HONEST, 900, &[top]);
    elsewhere(&mut engine, &[]);
    revoke(&mut engine);
    let short = name_short_id(&name(ENTITY));
    let request = ParentsRequest::new(Vec::<ParentPrefix>::new(), vec![short]).expect("demande");

    ask(&mut engine, &request).iter().any(|action| {
        matches!(action, Action::Send { frame, .. }
            if matches!(decode_frame(frame), Ok(FrameBody::NameHint(_))))
    })
}

#[test]
fn a_name_is_given_for_a_write_over_twelve_cut_writes() {
    assert!(answers_a_name_request(12));
}

#[test]
fn a_name_is_not_given_for_a_blocked_write_alone() {
    assert!(!answers_a_name_request(13));
}

/// Vrai si le nœud réémet vers son gardien sa propre écriture, posée sur `len` écritures retirées.
fn retransmits(len: u64) -> bool {
    const GUARDIAN: [u8; 32] = [0x0d; 32];
    let policy = mx_custody::StaticPolicy::with_retransmit(
        key(NODE_SEED),
        [key(GUARDIAN)],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
    )
    .expect("politique de garde valide");
    let [node_key, honest, revoked] = keys();
    let registry = registry_enrolling(&[node_key, honest, revoked, key(GUARDIAN)]);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(NODE_SEED),
        registry,
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    // Pas sur `FROM` : chaque réception y déclare un autre voisin.
    open_link_at(&mut engine, SECOND, NodeId(key(GUARDIAN).0), NOW);
    let valid = put(&mut engine, HONEST, 10, &[]);
    pile(&mut engine, valid, len, 100);
    let written = write(&mut engine);
    elsewhere(&mut engine, &[valid]);
    revoke(&mut engine);

    let mut actions = Vec::new();
    for round in 1..=20u64 {
        let now = host(UnixMillis(NOW.0 + round * 5_000));
        actions.extend(engine.handle(Event::Tick { now }).expect("tic").actions);
    }

    sent_ids(&actions, SECOND, engine.store()).contains(&written)
}

#[test]
fn a_write_over_twelve_cut_writes_is_sent_again_to_its_guardian() {
    assert!(retransmits(12));
}

#[test]
fn a_blocked_write_is_not_sent_again_to_its_guardian() {
    assert!(!retransmits(13));
}

/// Vrai si la réconciliation avec un voisin vide, de même registre, lui envoie `X`, posée sur `len`
/// écritures retirées.
fn reconciliation_sends(len: u64) -> bool {
    let mut engine = node();
    let (valid, above) = scene(&mut engine, len);
    elsewhere(&mut engine, &[valid]);
    revoke(&mut engine);
    let mut peer = empty_peer();
    exchange(&mut engine, &mut peer).contains(&above)
}

/// Ouvre le lien des deux côtés, les laisse se réconcilier et rend ce que `engine` a envoyé.
fn exchange<S: Store>(engine: &mut TestEngine<S>, peer: &mut TestEngine) -> Vec<OpId> {
    let link_up = || Event::LinkUp {
        link: FROM,
        now: host(NOW),
    };
    let mut from_node = engine.handle(link_up()).expect("lien").actions;
    let mut from_peer = peer.handle(link_up()).expect("lien").actions;
    let mut sent = Vec::new();
    for _ in 0..200 {
        if from_node.is_empty() && from_peer.is_empty() {
            return sent;
        }
        sent.extend(sent_ids(&from_node, FROM, &copy_of(engine.store())));
        let (mut next_node, mut next_peer) = (Vec::new(), Vec::new());
        deliver(engine, peer, from_node, &mut next_node, &mut next_peer);
        deliver(peer, engine, from_peer, &mut next_peer, &mut next_node);
        (from_node, from_peer) = (next_node, next_peer);
    }
    panic!("la réconciliation ne se termine pas");
}

pub(crate) fn copy_of<S: Store>(held: &S) -> MemStore {
    let mut all = MemStore::new();
    for op in stored_ops(held) {
        all.insert(op).expect("insertion");
    }
    all
}

/// Un voisin vide, de même registre, qui connaît la révocation.
fn empty_peer() -> TestEngine {
    let mut peer: TestEngine = Engine::with_access(
        MemStore::new(),
        signer(HONEST),
        registry_enrolling(&keys()),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    revoke(&mut peer);
    peer
}

fn deliver<S: Store, T: Store>(
    from: &mut TestEngine<S>,
    to: &mut TestEngine<T>,
    actions: Vec<Action>,
    next_from: &mut Vec<Action>,
    next_to: &mut Vec<Action>,
) {
    for action in actions {
        let Action::Send { frame, .. } = action else {
            continue;
        };
        let ready = from
            .handle(Event::LinkReady {
                link: FROM,
                bytes: ReleasedBytes(frame.bytes.len()),
                now: host(NOW),
            })
            .expect("LinkReady");
        next_from.extend(ready.actions);
        next_to.extend(received(to, frame).actions);
    }
}

#[test]
fn reconciliation_sends_a_write_over_twelve_cut_writes() {
    assert!(reconciliation_sends(12));
}

#[test]
fn reconciliation_does_not_send_a_blocked_write() {
    assert!(!reconciliation_sends(13));
}

/// Une écriture `state` de priorité `Flash`, datée `BASE + offset`, sur `parents`.
pub(crate) fn flash(offset: u64, parents: &[OpId]) -> Operation {
    Operation::new(
        name(ENTITY),
        parents.to_vec(),
        Hlc::from_raw(BASE + offset),
        key(HONEST),
        Priority::Flash,
        set(b"x"),
    )
    .expect("opération")
}

/// Ouvre deux liens et relaie `Flash` sur le second.
pub(crate) fn relaying<S: Store>(engine: &mut TestEngine<S>) {
    open_link(engine, FROM);
    open_link(engine, SECOND);
    engine.set_link_flash_relay(SECOND, true);
}

/// Vrai si le nœud relaie, à sa réception, une écriture `Flash` posée sur `len` écritures retirées.
fn relays(len: u64) -> bool {
    let mut engine = node();
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, len, 100);
    elsewhere(&mut engine, &[valid]);
    revoke(&mut engine);

    let output = receive(&mut engine, &flash(900, &[top]), HONEST);

    sent_ids(&output.actions, SECOND, engine.store()).contains(&inserted(&output))
}

#[test]
fn a_flash_write_over_twelve_cut_writes_is_relayed() {
    assert!(relays(12));
}

#[test]
fn a_blocked_flash_write_is_not_relayed() {
    assert!(!relays(13));
}

/// `(get, heads, entity_ops)` de la réception d'une écriture posée sur la tête d'une entité,
/// avant et après la révocation.
fn reads_of_a_reception(revoked: bool) -> (usize, (usize, usize, usize)) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let (_, above) = scene(&mut engine, 1);
    reads.reset();
    if revoked {
        revoke(&mut engine);
    }
    let at_revocation = reads.totals().2;
    reads.reset();

    put(&mut engine, HONEST, 950, &[above]);

    (at_revocation, reads.totals())
}

#[test]
fn without_a_known_revocation_a_reception_reads_no_more_of_the_journal() {
    assert_eq!(reads_of_a_reception(false).1, (3, 2, 0));
}

/// Sur une entité qui porte une retirée, deux réceptions puis `after` : les lectures de son
/// historique par le recalcul, pour les avis, par chaque réception, puis par `after`.
fn history_reads_after_two_receptions(
    after: fn(&mut TestEngine<CountingStore>, OpId),
) -> (usize, usize, usize, usize, usize) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    open_link(&mut engine, FROM);
    let (_, above) = scene(&mut engine, 1);
    reads.reset();
    revoke(&mut engine);
    let at_revocation = reads.totals().2;
    let mut on = above;
    let [first, next] = [950, 951].map(|offset| {
        reads.reset();
        on = put(&mut engine, HONEST, offset, &[on]);
        reads.totals().2
    });
    reads.reset();
    after(&mut engine, on);
    let last = reads.totals().2;
    let recalculation = lists_of_the_recalculation(|engine| {
        scene(engine, 1);
    });

    (
        recalculation,
        at_revocation - recalculation,
        first,
        next,
        last,
    )
}

#[test]
fn with_a_known_revocation_a_reception_reads_the_history_once() {
    let reads = history_reads_after_two_receptions(|engine, _| {
        write(engine);
    });

    // Une lecture pour le recalcul, aucune pour les avis ni aux réceptions, une à l'écriture locale.
    assert_eq!(reads, (1, 0, 0, 0, 1));
}

#[test]
fn with_a_known_revocation_receptions_and_a_parent_request_read_no_history() {
    let reads = history_reads_after_two_receptions(|engine, on| {
        let request = ParentsRequest::new(vec![on.prefix()], Vec::new()).expect("demande");

        let actions = ask(engine, &request);

        assert!(sent_ids(&actions, FROM, &copy_of(engine.store())).contains(&on));
    });

    // Une lecture pour le recalcul, aucune ensuite : l'envoi demande seulement si l'écriture est
    // bloquée, et la liste des bloquées, complète et à jour, répond sans relire l'historique. Seule
    // l'écriture locale a besoin des parents à citer.
    assert_eq!(reads, (1, 0, 0, 0, 0));
}

/// Deux écritures `Flash` en file, la seconde posée sur la première, posée sur `len` retirées : la
/// première arrive en dernier et libère l'autre. Rend les écritures relayées, les deux écritures,
/// et les listes d'identifiants lues à la révocation puis à l'arrivée.
fn releases_a_descendant(len: u64) -> (Vec<OpId>, [OpId; 2], [usize; 2]) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, len, 100);
    elsewhere(&mut engine, &[valid]);
    reads.reset();
    revoke(&mut engine);
    let at_revocation = reads.totals().2;
    let first = flash(900, &[top]);
    let ids = [verified(&first, HONEST).id()];
    let second = flash(901, &ids);
    let waiting = receive(&mut engine, &second, HONEST);
    assert!(!matches!(
        waiting.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    reads.reset();

    let output = receive(&mut engine, &first, HONEST);

    let lists = reads.totals().2;
    let second = verified(&second, HONEST).id();
    let held = stored_ops(engine.store());
    let mut all = MemStore::new();
    for op in held {
        all.insert(op).expect("insertion");
    }
    (
        sent_ids(&output.actions, SECOND, &all),
        [ids[0], second],
        [at_revocation, lists],
    )
}

#[test]
fn a_released_flash_write_over_twelve_cut_writes_is_relayed_with_its_child() {
    let (relayed, ids, _) = releases_a_descendant(12);

    assert_eq!(sorted(relayed), sorted(ids.to_vec()));
}

#[test]
fn a_flash_write_released_on_a_blocked_one_is_not_relayed() {
    let (relayed, _, lists) = releases_a_descendant(13);

    assert_eq!(relayed, Vec::new());
    // À la révocation : le recalcul de la valeur publiée, puis une lecture pour les avis. Ni le
    // relais ni les avis ne relisent l'entité ensuite.
    assert_eq!(lists, [2, 0]);
}

/// Une écriture `Flash` posée sur `len` retirées et sur une écriture encore absente, qui arrive
/// ensuite. Rend les écritures relayées à son arrivée et les deux écritures.
fn releases_a_write_over_a_pile(len: u64) -> (Vec<OpId>, [OpId; 2]) {
    let mut engine = node();
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, len, 100);
    elsewhere(&mut engine, &[valid]);
    revoke(&mut engine);
    let other = flash(500, &[valid]);
    let other_id = verified(&other, HONEST).id();
    let above = flash(900, &[top, other_id]);
    receive(&mut engine, &above, HONEST);

    let output = receive(&mut engine, &other, HONEST);

    (
        sent_ids(&output.actions, SECOND, engine.store()),
        [other_id, verified(&above, HONEST).id()],
    )
}

#[test]
fn a_released_flash_write_over_twelve_cut_writes_is_relayed() {
    let (relayed, ids) = releases_a_write_over_a_pile(12);

    assert_eq!(sorted(relayed), sorted(ids.to_vec()));
}

#[test]
fn a_released_flash_write_over_thirteen_cut_writes_is_not_relayed() {
    let (relayed, [other, _]) = releases_a_write_over_a_pile(13);

    assert_eq!(relayed, vec![other]);
}

#[test]
fn a_flash_write_is_not_relayed_when_the_journal_cannot_say_it_is_not_blocked() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let broken = Rc::clone(&store.broken_get);
    let mut engine = one_place(store);
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    // Lu seulement en remontant les retirées : le parent direct, lui, se lit.
    let deep = put(&mut engine, CAPTURED, 100, &[valid]);
    let top = pile(&mut engine, deep, 1, 101);
    let other = put(&mut engine, HONEST, 21, &[valid]);
    assert!(other > top, "la fusion trouve d'abord la seconde tête");
    revoke(&mut engine);
    evict(&mut engine);

    broken.set(Some(deep));
    let output = receive(&mut engine, &flash(900, &[other, top]), HONEST);

    inserted(&output);
    assert_eq!(
        sent_ids(&output.actions, SECOND, engine.store().inner()),
        Vec::new()
    );
}

#[test]
fn a_flash_write_over_a_listed_history_is_relayed_without_scanning_the_journal() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let fail_scan = Rc::clone(&store.fail_scan);
    let mut engine = one_place(store);
    relaying(&mut engine);
    let valid = put(&mut engine, HONEST, 10, &[]);
    let top = pile(&mut engine, valid, 1, 100);
    revoke(&mut engine);
    evict(&mut engine);

    fail_scan.set(true);
    let output = receive(&mut engine, &flash(900, &[top]), HONEST);

    let id = inserted(&output);
    assert_eq!(
        sent_ids(&output.actions, SECOND, engine.store().inner()),
        vec![id]
    );
}

/// Sur une entité qui porte `cut` retirées, les lectures de son historique par la révocation, puis
/// par chacune de deux réceptions.
fn history_reads_of_two_receptions(cut: u64) -> [usize; 3] {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let (_, above) = scene(&mut engine, cut);
    reads.reset();
    revoke(&mut engine);
    let at_revocation = reads.totals().2;

    // La seconde est posée sur la première : une branche ferait relire la fusion.
    let mut on = above;
    let receptions = [950, 951].map(|offset| {
        reads.reset();
        on = put(&mut engine, HONEST, offset, &[on]);
        reads.totals().2
    });

    [at_revocation, receptions[0], receptions[1]]
}

#[test]
fn with_no_cut_write_the_history_is_read_at_the_first_reception_only() {
    assert_eq!(history_reads_of_two_receptions(0), [0, 0, 0]);
}

#[test]
fn with_thirteen_cut_writes_no_reception_reads_the_history() {
    let split = reads_at_the_revocation(
        |engine| {
            scene(engine, 13);
        },
        |engine| {
            let above = engine.store().heads(&name(ENTITY)).expect("têtes");
            put(engine, HONEST, 950, &above);
        },
    );

    // Une lecture pour le recalcul, une pour les avis, aucune ensuite.
    assert_eq!(split, [1, 1]);
    assert_eq!(history_reads_of_two_receptions(13), [2, 0, 0]);
}

#[test]
fn an_observation_received_after_a_revocation_reads_no_history_for_notices() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    scene(&mut engine, 1);
    revoke(&mut engine);
    let observed = "/t1/c42/obs/track/7f3a";
    let op = state_at(HONEST, observed, BASE + 950, Vec::new(), b"o".to_vec());
    reads.reset();

    inserted(&receive(&mut engine, &op, HONEST));

    assert_eq!(reads.totals().2, 0);
}

#[test]
fn every_notice_names_one_write_of_the_journal() {
    let mut engine = node();
    let (_, above) = scene(&mut engine, 13);
    let child = put(&mut engine, HONEST, 901, &[above]);
    let grandchild = put(&mut engine, HONEST, 902, &[child]);

    let mut actions = revocation(&mut engine, HORIZON, 2_000).actions;
    actions.extend(revocation(&mut engine, HORIZON - 1, 3_000).actions);
    let again = state_at(
        HONEST,
        ENTITY,
        BASE + 901,
        vec![above],
        901u64.to_be_bytes().to_vec(),
    );
    actions.extend(receive(&mut engine, &again, HONEST).actions);
    actions.extend(tick(&mut engine).actions);

    // Trois écritures bloquées, trois avis : ni doublon, ni identifiant hors du journal.
    assert_eq!(blocked(&actions), sorted(vec![above, child, grandchild]));
    let held: Vec<OpId> = stored_ops(engine.store())
        .iter()
        .map(|op| op.id())
        .collect();
    assert!(blocked(&actions).iter().all(|id| held.contains(id)));
}

/// Rend chaque trame envoyée à son lien, et un tic, tant que le nœud envoie ; tout ce qu'il a
/// produit, `actions` comprises.
pub(crate) fn drain<S: Store>(
    engine: &mut TestEngine<S>,
    mut actions: Vec<Action>,
    now: HostTime,
) -> Vec<Action> {
    let mut all = Vec::new();
    for _ in 0..64 {
        let mut next = Vec::new();
        for action in &actions {
            let Action::Send { to, frame } = action else {
                continue;
            };
            let ready = Event::LinkReady {
                link: *to,
                bytes: ReleasedBytes(frame.bytes.len()),
                now,
            };
            next.extend(engine.handle(ready).expect("LinkReady").actions);
        }
        next.extend(engine.handle(Event::Tick { now }).expect("tic").actions);
        if actions.is_empty() && next.is_empty() {
            break;
        }
        all.append(&mut actions);
        actions = next;
    }
    all.append(&mut actions);
    all
}

/// Lectures de l'historique, l'entité connue, par chaque voie d'envoi : demande de parents, demande
/// de nom, relais, réémission de garde, réconciliation. Chaque voie doit avoir envoyé quelque chose.
fn history_reads_of_the_sends(cut: u64, revoked_key: bool) -> [usize; 5] {
    const GUARDIAN: [u8; 32] = [0x0d; 32];
    let policy = mx_custody::StaticPolicy::with_retransmit(
        key(NODE_SEED),
        [key(GUARDIAN)],
        GuardFactor::new(1),
        RetransmitConfig::new(Millis(1_000), Millis(4_000), RetransmitSeed(7)),
    )
    .expect("politique de garde valide");
    let [node_key, honest, revoked] = keys();
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = Engine::with_access(
        store,
        signer(NODE_SEED),
        registry_enrolling(&[node_key, honest, revoked, key(GUARDIAN)]),
        EngineConfig::default(),
        policy,
        AllowAll,
    );
    open_link_at(&mut engine, SECOND, NodeId(key(GUARDIAN).0), NOW);
    engine.set_link_flash_relay(SECOND, true);
    open_link(&mut engine, FROM);
    let (_, above) = scene(&mut engine, cut);
    write(&mut engine);
    if revoked_key {
        revoke(&mut engine);
    }
    let warm = write(&mut engine);
    // Ce que le montage a envoyé est parti : les liens sont libres.
    for link in [FROM, SECOND] {
        let ready = engine
            .handle(Event::LinkReady {
                link,
                bytes: ReleasedBytes(1 << 20),
                now: host(NOW),
            })
            .expect("LinkReady");
        drain(&mut engine, ready.actions, host(NOW));
    }
    let count = || {
        let read = reads.totals().2;
        reads.reset();
        read
    };
    count();

    let request =
        ParentsRequest::new(vec![warm.prefix(), above.prefix()], Vec::new()).expect("demande");
    let actions = ask(&mut engine, &request);
    let actions = drain(&mut engine, actions, host(NOW));
    assert!(sent_ids(&actions, FROM, &copy_of(engine.store())).contains(&warm));
    let parents_request = count();

    let short = name_short_id(&name(ENTITY));
    let request = ParentsRequest::new(Vec::<ParentPrefix>::new(), vec![short]).expect("demande");
    let actions = ask(&mut engine, &request);
    let actions = drain(&mut engine, actions, host(NOW));
    assert!(actions
        .iter()
        .any(|action| matches!(action, Action::Send { .. })));
    let name_request = count();

    let output = receive(&mut engine, &flash(950, &[warm]), HONEST);
    assert!(
        sent_ids(&output.actions, SECOND, &copy_of(engine.store())).contains(&inserted(&output))
    );
    drain(&mut engine, output.actions, host(NOW));
    let relay = count();

    let mut actions = Vec::new();
    for round in 1..=20u64 {
        let now = host(UnixMillis(NOW.0 + round * 5_000));
        let tick = engine.handle(Event::Tick { now }).expect("tic").actions;
        actions.extend(drain(&mut engine, tick, now));
    }
    assert!(sent_ids(&actions, SECOND, &copy_of(engine.store())).contains(&warm));
    let retransmission = count();

    let sent = exchange(&mut engine, &mut empty_peer());
    assert!(sent.contains(&warm));
    let reconciliation = count();

    [
        parents_request,
        name_request,
        relay,
        retransmission,
        reconciliation,
    ]
}

/// Ce qui reste lu, l'entité connue : la demande de nom la liste d'elle-même, et la
/// réconciliation liste chaque entité, dont celle de `_mx` qui porte la révocation.
const LISTED: [usize; 5] = [0, 1, 0, 0, 2];

#[test]
fn with_no_cut_write_no_send_reads_the_history_of_a_known_entity() {
    // Aucune retirée : la réconciliation liste une fois de moins que `LISTED`.
    assert_eq!(history_reads_of_the_sends(0, true), [0, 1, 0, 0, 1]);
    // Le voisin vide transmet la révocation à la réconciliation.
    assert_eq!(history_reads_of_the_sends(0, false), [0, 1, 0, 0, 0]);
}

#[test]
fn with_thirteen_cut_writes_no_send_reads_the_history_of_a_known_entity() {
    assert_eq!(history_reads_of_the_sends(13, true), LISTED);
}

/// Vrai si le nœud relaie une écriture `Flash` de l'entité `entity` sans lire son historique.
fn relays_without_reading(entity: &str, revoked: bool) -> bool {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    relaying(&mut engine);
    // La fusion lit l'historique d'une entité nouvelle : celle-ci ne l'est plus.
    let first = state_at(HONEST, entity, BASE + 800, Vec::new(), set(b"w"));
    let first = inserted(&receive(&mut engine, &first, HONEST));
    if revoked {
        revoke(&mut engine);
    }
    let op = Operation::new(
        name(entity),
        if entity == ENTITY {
            vec![first]
        } else {
            Vec::new()
        },
        Hlc::from_raw(BASE + 900),
        key(HONEST),
        Priority::Flash,
        set(b"x"),
    )
    .expect("opération");
    reads.reset();

    let output = receive(&mut engine, &op, HONEST);

    let sent = output
        .actions
        .iter()
        .any(|action| matches!(action, Action::Send { to, .. } if *to == SECOND));
    sent && reads.totals().2 == 0
}

#[test]
fn a_state_relayed_without_a_known_revocation_reads_no_history() {
    assert!(relays_without_reading(ENTITY, false));
}

#[test]
fn an_observation_relayed_after_a_revocation_reads_no_history() {
    assert!(relays_without_reading("/t1/c42/obs/track/7f3a", true));
}
