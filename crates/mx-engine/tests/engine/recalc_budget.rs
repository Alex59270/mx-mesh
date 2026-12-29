use mx_ports::AllowAll;
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::{
    EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use mx_crypto::{op_id, Ed25519Signer};
use mx_engine::{
    encode_envelope_frame, encode_parents_request_frame, Action, Engine, EngineConfig, EngineError,
    Event, Ingestion, LinkId, Output, ParentsRequest,
};
use mx_ports::{
    AccessPolicy, EntityUpdate, Inserted, LocalWrite, Signer, Store, StoreError, SyncKey,
};
use mx_store_mem::MemStore;

use crate::support::{
    acl_retraction_op, enrolment_op, host, name, obs_at, registry_enrolling, registry_with_grants,
    revocation_op, sealed, set, signer, state_at, CountingStore, FlakyStore, ADMIN_SEED,
    REFERENCE_HLC, REFERENCE_SEED,
};

type TestEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

const REGISTER: &str = "/t1/c42/state/track/0001";
const OTHER_REGISTER: &str = "/t1/c42/state/track/0002";
const OBS: &str = "/t1/c42/obs/track/0001";
const RECEIVER_SEED: [u8; 32] = [0x09; 32];
const OTHER_SEED: [u8; 32] = [0x0c; 32];
const THIRD_SEED: [u8; 32] = [0x0d; 32];
const NOW: UnixMillis = UnixMillis(REFERENCE_HLC >> 16);
const FROM: LinkId = LinkId(7);
const BASE: u64 = REFERENCE_HLC;

fn writer() -> PublicKey {
    signer(REFERENCE_SEED).public_key()
}

fn budgeted(budget: Option<usize>) -> TestEngine {
    budgeted_with(MemStore::new(), budget)
}

fn budgeted_with<S: Store>(store: S, budget: Option<usize>) -> Engine<S, Ed25519Signer, AllowAll> {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = budget.and_then(NonZeroUsize::new);
    Engine::with_access(
        store,
        signer(RECEIVER_SEED),
        registry_enrolling(&[
            writer(),
            signer(OTHER_SEED).public_key(),
            signer(THIRD_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn receive<S: Store, A: AccessPolicy>(
    engine: &mut Engine<S, Ed25519Signer, A>,
    op: &Operation,
    seed: [u8; 32],
) -> Output {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame,
            now: host(NOW),
        })
        .expect("réception")
}

fn tick<S: Store, A: AccessPolicy>(engine: &mut Engine<S, Ed25519Signer, A>) -> Output {
    engine.handle(Event::Tick { now: host(NOW) }).expect("tick")
}

fn revoke<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>, horizon: u64) -> Output {
    let op = revocation_op(&writer(), horizon, 2_000 + horizon, Vec::new());
    receive(engine, &op, ADMIN_SEED)
}

fn id_of(output: &Output) -> OpId {
    match output.ingestions.as_slice() {
        [Ingestion::Inserted(id)] => *id,
        other => panic!("une insertion attendue, obtenu {other:?}"),
    }
}

fn update(entity: &str, hlc: u64, value: &[u8]) -> Action {
    Action::Publish(EntityUpdate {
        entity: name(entity),
        hlc: Hlc::from_raw(hlc),
        value: value.to_vec(),
    })
}

fn track_obs(index: usize) -> String {
    format!("/t1/c42/obs/track/{index:04x}")
}

fn track(index: usize) -> String {
    format!("/t1/c42/state/track/{index:04x}")
}

fn write_old_then_new<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>, entity: &str) {
    let old = state_at(
        REFERENCE_SEED,
        entity,
        BASE + 100,
        Vec::new(),
        b"old".to_vec(),
    );
    let old_id = id_of(&receive(engine, &old, REFERENCE_SEED));
    let new = state_at(
        REFERENCE_SEED,
        entity,
        BASE + 500,
        vec![old_id],
        b"new".to_vec(),
    );
    receive(engine, &new, REFERENCE_SEED);
}

fn root<S: Store>(
    engine: &mut Engine<S, Ed25519Signer, AllowAll>,
    seed: [u8; 32],
    entity: &str,
    hlc: u64,
    value: &[u8],
) -> OpId {
    let op = state_at(seed, entity, hlc, Vec::new(), value.to_vec());
    id_of(&receive(engine, &op, seed))
}

fn two_registers_with_a_revoked_write<S: Store>(
    engine: &mut Engine<S, Ed25519Signer, AllowAll>,
) -> OpId {
    let mut revoked = None;
    for entity in [REGISTER, OTHER_REGISTER] {
        root(engine, OTHER_SEED, entity, BASE + 300, b"honest");
        let id = root(engine, REFERENCE_SEED, entity, BASE + 500, b"revoked");
        revoked.get_or_insert(id);
    }
    revoked.expect("une opération révoquée")
}

fn publications(output: &Output) -> Vec<&EntityUpdate> {
    output
        .actions
        .iter()
        .filter_map(|action| match action {
            Action::Publish(update) => Some(update),
            _ => None,
        })
        .collect()
}

/// `MemStore` dont la lecture de la liste complète d'un auteur échoue : le moteur doit passer
/// par le parcours paginé du port `Store`.
type PageCalls = Rc<RefCell<Vec<(Option<EntityName>, usize)>>>;

#[derive(Debug, Default)]
struct PaginatedOnlyStore {
    inner: MemStore,
    pages: PageCalls,
}

impl Store for PaginatedOnlyStore {
    fn commit(&mut self) -> Result<(), StoreError> {
        self.inner.commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.inner.remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        self.inner.insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.get(id)
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.heads(entity)
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.latest_obs(entity)
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.inner.missing_parents()
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys(after, limit)
    }

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.inner.ops_by_prefix(prefix)
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.entity_ops(entity)
    }

    fn entities_by_author(&self, _author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        Err(StoreError::Backend("liste complète interdite".into()))
    }

    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        self.pages.borrow_mut().push((after.cloned(), limit));
        self.inner.entities_by_author_page(author, after, limit)
    }
}

/// `MemStore` qui échoue une fois sur la page suivante ou sur les opérations d'une entité.
#[derive(Debug, Default)]
struct FailStore {
    inner: MemStore,
    fail_page: Rc<Cell<bool>>,
    fail_entity: Rc<RefCell<Option<EntityName>>>,
}

impl Store for FailStore {
    fn commit(&mut self) -> Result<(), StoreError> {
        self.inner.commit()
    }

    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.inner.remove_obs(entity)
    }

    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        self.inner.insert(op)
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.get(id)
    }

    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.heads(entity)
    }

    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.latest_obs(entity)
    }

    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.inner.missing_parents()
    }

    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys(after, limit)
    }

    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.inner.ops_by_prefix(prefix)
    }

    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        let failed = self.fail_entity.borrow().as_ref() == Some(entity);
        if failed {
            *self.fail_entity.borrow_mut() = None;
            return Err(StoreError::Corrupted);
        }
        self.inner.entity_ops(entity)
    }

    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        self.inner.entities_by_author(author)
    }

    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        if self.fail_page.replace(false) {
            return Err(StoreError::Corrupted);
        }
        self.inner.entities_by_author_page(author, after, limit)
    }
}

#[test]
fn a_budget_of_8_recalculates_64_revoked_entities_in_8_ticks_of_8() {
    let mut engine = budgeted(Some(8));
    for index in 0..64 {
        write_old_then_new(&mut engine, &track(index));
    }
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(output.actions, Vec::new());
    assert_eq!(engine.awaiting_recalc(), 64);

    let mut recalculated = BTreeSet::new();
    for round in 1..=8 {
        let output = tick(&mut engine);
        assert_eq!(output.actions.len(), 8, "Tick {round}");
        assert_eq!(engine.awaiting_recalc(), 64 - 8 * round);
        for update in publications(&output) {
            assert_eq!(update.value, b"old");
            assert!(recalculated.insert(update.entity.clone()));
        }
    }
    assert_eq!(recalculated.len(), 64);
    assert_eq!(tick(&mut engine).actions, Vec::new());
}

#[test]
fn with_a_budget_the_recalculation_walks_pages_never_the_full_author_list() {
    let pages = Rc::new(RefCell::new(Vec::new()));
    let store = PaginatedOnlyStore {
        inner: MemStore::new(),
        pages: Rc::clone(&pages),
    };
    let mut engine = budgeted_with(store, Some(8));
    for index in 0..20 {
        write_old_then_new(&mut engine, &track(index));
    }
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(output.actions, Vec::new());
    assert_eq!(engine.awaiting_recalc(), 20);
    let mut published = 0;
    for round in 1..=2 {
        let output = tick(&mut engine);
        assert_eq!(output.actions.len(), 8, "Tick {round}");
        published += publications(&output).len();
    }
    let output = tick(&mut engine);
    assert_eq!(output.actions.len(), 4);
    published += publications(&output).len();
    assert_eq!(published, 20);
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(tick(&mut engine).actions, Vec::new());

    let calls = pages.borrow();
    assert!(!calls.is_empty());
    // Une page porte au plus le budget d'entités plus une sentinelle qui prouve qu'il en reste.
    assert!(calls.iter().all(|(_, limit)| (1..=9).contains(limit)));
    assert_eq!(calls[0].0, None);
    let recompute_start = calls
        .iter()
        .rposition(|(after, _)| after.is_none())
        .expect("parcours de recalcul");
    assert!(calls[recompute_start..]
        .iter()
        .any(|(after, _)| after.is_some()));
    assert!(calls[recompute_start..]
        .windows(2)
        .all(|pair| pair[0].0 <= pair[1].0));
}

#[test]
fn an_admission_on_a_waiting_entity_recalculates_without_the_full_author_list() {
    let mut engine = budgeted_with(PaginatedOnlyStore::default(), Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);

    let fresh = state_at(
        THIRD_SEED,
        REGISTER,
        BASE + 400,
        Vec::new(),
        b"fresh".to_vec(),
    );
    let output = receive(&mut engine, &fresh, THIRD_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(REGISTER, BASE + 300, b"honest"),
            update(REGISTER, BASE + 400, b"fresh"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(OTHER_REGISTER, BASE + 300, b"honest")]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn an_admission_on_a_pending_entity_after_the_cursor_recalculates_it_first() {
    let mut engine = budgeted(Some(1));
    for index in 0..3 {
        write_old_then_new(&mut engine, &track(index));
    }
    revoke(&mut engine, BASE + 200);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(&track(0), BASE + 100, b"old")]
    );
    assert_eq!(engine.awaiting_recalc(), 2);

    let fresh = state_at(
        OTHER_SEED,
        &track(2),
        BASE + 400,
        Vec::new(),
        b"fresh".to_vec(),
    );
    let output = receive(&mut engine, &fresh, OTHER_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(&track(2), BASE + 100, b"old"),
            update(&track(2), BASE + 400, b"fresh"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(&track(1), BASE + 100, b"old")]
    );
    assert_eq!(tick(&mut engine).actions, Vec::new());
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_touch_on_an_already_recalculated_waiting_entity_does_not_recalculate_it_again() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    config.state_cache_capacity = NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_enrolling(&[
            writer(),
            signer(OTHER_SEED).public_key(),
            signer(THIRD_SEED).public_key(),
        ]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);

    let first = state_at(
        THIRD_SEED,
        REGISTER,
        BASE + 400,
        Vec::new(),
        b"first".to_vec(),
    );
    let output = receive(&mut engine, &first, THIRD_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(REGISTER, BASE + 300, b"honest"),
            update(REGISTER, BASE + 400, b"first"),
        ]
    );
    let first_id = id_of(&output);
    assert_eq!(engine.cached_states(), 1);

    // Toucher l'autre registre en attente évince REGISTER du cache d'états.
    let other = state_at(
        THIRD_SEED,
        OTHER_REGISTER,
        BASE + 400,
        Vec::new(),
        b"other".to_vec(),
    );
    let output = receive(&mut engine, &other, THIRD_SEED);
    assert_eq!(publications(&output).len(), 2);
    assert_eq!(engine.cached_states(), 1);

    let second = state_at(
        THIRD_SEED,
        REGISTER,
        BASE + 600,
        vec![first_id],
        b"second".to_vec(),
    );
    let output = receive(&mut engine, &second, THIRD_SEED);
    assert_eq!(
        output.actions,
        vec![update(REGISTER, BASE + 600, b"second")]
    );
}

#[test]
fn a_done_entity_in_a_full_page_keeps_the_cursor_for_the_following_entities() {
    let mut engine = budgeted(Some(2));
    for index in 0..5 {
        write_old_then_new(&mut engine, &track(index));
    }
    revoke(&mut engine, BASE + 200);
    let fresh = state_at(
        OTHER_SEED,
        &track(0),
        BASE + 400,
        Vec::new(),
        b"fresh".to_vec(),
    );
    let output = receive(&mut engine, &fresh, OTHER_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(&track(0), BASE + 100, b"old"),
            update(&track(0), BASE + 400, b"fresh"),
        ]
    );

    let first = tick(&mut engine);
    assert_eq!(
        first.actions,
        vec![
            update(&track(1), BASE + 100, b"old"),
            update(&track(2), BASE + 100, b"old"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 2);
    let second = tick(&mut engine);
    assert_eq!(
        second.actions,
        vec![
            update(&track(3), BASE + 100, b"old"),
            update(&track(4), BASE + 100, b"old"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_store_error_on_the_page_keeps_the_cursor_for_the_next_tick() {
    let fail_page = Rc::new(Cell::new(false));
    let store = FailStore {
        inner: MemStore::new(),
        fail_page: Rc::clone(&fail_page),
        fail_entity: Rc::new(RefCell::new(None)),
    };
    let mut engine = budgeted_with(store, Some(2));
    for index in 0..3 {
        write_old_then_new(&mut engine, &track(index));
    }
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 3);

    fail_page.set(true);
    let error = engine
        .handle(Event::Tick { now: host(NOW) })
        .expect_err("la page échoue");
    assert!(matches!(error, EngineError::Store(StoreError::Corrupted)));
    assert_eq!(engine.awaiting_recalc(), 3);

    assert_eq!(
        tick(&mut engine).actions,
        vec![
            update(&track(0), BASE + 100, b"old"),
            update(&track(1), BASE + 100, b"old"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(&track(2), BASE + 100, b"old")]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_store_error_while_recalculating_an_entity_keeps_the_cursor_intact() {
    let fail_entity = Rc::new(RefCell::new(None));
    let store = FailStore {
        inner: MemStore::new(),
        fail_page: Rc::new(Cell::new(false)),
        fail_entity: Rc::clone(&fail_entity),
    };
    let mut engine = budgeted_with(store, Some(2));
    for index in 0..5 {
        write_old_then_new(&mut engine, &track(index));
    }
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 5);

    *fail_entity.borrow_mut() = Some(name(&track(1)));
    let error = engine
        .handle(Event::Tick { now: host(NOW) })
        .expect_err("le stockage échoue");
    assert!(matches!(error, EngineError::Store(StoreError::Corrupted)));
    assert_eq!(engine.awaiting_recalc(), 5);

    assert_eq!(
        tick(&mut engine).actions,
        vec![
            update(&track(0), BASE + 100, b"old"),
            update(&track(1), BASE + 100, b"old"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 3);
    assert_eq!(
        tick(&mut engine).actions,
        vec![
            update(&track(2), BASE + 100, b"old"),
            update(&track(3), BASE + 100, b"old"),
        ]
    );
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(&track(4), BASE + 100, b"old")]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn many_entities_touched_during_the_wait_keep_the_done_markers_bounded_by_the_budget() {
    let mut engine = budgeted(Some(2));
    for index in 0..20 {
        write_old_then_new(&mut engine, &track(index));
    }
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 20);
    for index in 0..20 {
        let fresh = state_at(
            OTHER_SEED,
            &track(index),
            BASE + 400,
            Vec::new(),
            format!("fresh{index}").into_bytes(),
        );
        let output = receive(&mut engine, &fresh, OTHER_SEED);
        assert_eq!(publications(&output).len(), 2);
    }
    assert_eq!(engine.awaiting_recalc(), 18);
    let mut ticks = 0;
    while engine.awaiting_recalc() > 0 {
        let output = tick(&mut engine);
        assert!(output.actions.len() <= 2, "budget dépassé");
        ticks += 1;
        assert!(ticks <= 20, "le parcours doit s'achever");
    }
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn without_a_budget_the_recalculation_pages_without_the_full_author_list() {
    let mut engine = budgeted_with(PaginatedOnlyStore::default(), None);
    for index in 0..20 {
        write_old_then_new(&mut engine, &track(index));
    }
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(publications(&output).len(), 20);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_tick_retracts_an_obs_entity_whose_only_write_is_revoked() {
    let mut engine = budgeted(Some(1));
    receive(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 500, vec![0x22; 8]),
        REFERENCE_SEED,
    );
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(tick(&mut engine).actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn an_admission_on_a_waiting_entity_recalculates_it_first_outside_the_budget() {
    let mut engine = budgeted(Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);

    let fresh = state_at(
        THIRD_SEED,
        REGISTER,
        BASE + 400,
        Vec::new(),
        b"fresh".to_vec(),
    );
    let output = receive(&mut engine, &fresh, THIRD_SEED);
    assert_eq!(
        output.actions,
        vec![
            update(REGISTER, BASE + 300, b"honest"),
            update(REGISTER, BASE + 400, b"fresh"),
        ]
    );
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(
        tick(&mut engine).actions,
        vec![update(OTHER_REGISTER, BASE + 300, b"honest")]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_local_write_on_a_waiting_entity_recalculates_it_first() {
    let mut engine = budgeted(Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);

    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(REGISTER),
                priority: Priority::Routine,
                payload: set(b"mine"),
            },
            now: host(NOW),
        })
        .expect("écriture");
    let published = publications(&output);
    let values: Vec<&[u8]> = published.iter().map(|u| u.value.as_slice()).collect();
    assert_eq!(values, vec![b"honest".as_slice(), b"mine".as_slice()]);
    assert_eq!(engine.awaiting_recalc(), 1);
}

#[test]
fn a_revoked_write_is_not_relayed_while_its_entity_waits() {
    let mut engine = budgeted(Some(1));
    let revoked = two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);

    let request = ParentsRequest::new(vec![revoked.prefix()], Vec::new()).expect("demande valide");
    let output = engine
        .handle(Event::FrameReceived {
            peer: mx_core::NodeId([0; 32]),
            from: FROM,
            frame: encode_parents_request_frame(&request, 200).expect("tient"),
            now: host(NOW),
        })
        .expect("réception");
    assert_eq!(output.actions, Vec::new());
}

#[test]
fn without_a_budget_the_recalculation_stays_in_the_revoking_event() {
    let mut engine = budgeted(None);
    write_old_then_new(&mut engine, REGISTER);
    let output = revoke(&mut engine, BASE + 200);
    assert_eq!(output.actions, vec![update(REGISTER, BASE + 100, b"old")]);
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn the_class_0_budget_equals_the_class_0_state_cache() {
    let profile = EngineConfig::class_0();
    assert_eq!(profile.max_recalc_per_tick.map(NonZeroUsize::get), Some(8));
    assert_eq!(
        profile.max_recalc_per_tick.map(NonZeroUsize::get),
        profile.state_cache_capacity.map(NonZeroUsize::get)
    );
    assert_eq!(EngineConfig::default().max_recalc_per_tick, None);
}

#[test]
fn next_deadline_is_some_while_recalculations_are_pending_and_clears_when_done() {
    let mut engine = budgeted(Some(1));
    two_registers_with_a_revoked_write(&mut engine);
    revoke(&mut engine, BASE + 200);
    assert_eq!(engine.awaiting_recalc(), 2);
    assert_eq!(engine.next_deadline(), Some(NOW));

    tick(&mut engine);
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(engine.next_deadline(), Some(NOW));

    tick(&mut engine);
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn local_revocation_with_recalc_budget_arms_next_deadline() {
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine = Engine::with_access(
        MemStore::new(),
        signer(ADMIN_SEED),
        registry_enrolling(&[writer(), signer(OTHER_SEED).public_key()]),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    two_registers_with_a_revoked_write(&mut engine);
    let op = revocation_op(&writer(), BASE + 200, 2_000, Vec::new());
    engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: op.id().clone(),
                priority: Priority::Flash,
                payload: op.payload().to_vec(),
            },
            now: host(NOW),
        })
        .expect("écriture locale");
    assert_eq!(engine.awaiting_recalc(), 2);
    assert_eq!(engine.next_deadline(), Some(NOW));
}

fn write_obs<S: Store>(engine: &mut Engine<S, Ed25519Signer, AllowAll>, entity: &str) {
    let obs = obs_at(REFERENCE_SEED, entity, BASE + 300, vec![0xa0]);
    id_of(&receive(engine, &obs, REFERENCE_SEED));
}

fn older_obs(entity: &str) -> Operation {
    obs_at(OTHER_SEED, entity, BASE + 200, vec![0xb0])
}

fn kept_obs<S: Store>(store: &S, entity: &str) -> Option<Vec<u8>> {
    let held = store.latest_obs(&name(entity)).expect("journal");
    held.map(|op| op.op().payload().to_vec())
}

/// Le retrait accompagne le recalcul : la retirée quitte le journal au `Tick` qui l'atteint.
#[test]
fn with_a_budget_each_revoked_obs_leaves_the_journal_with_its_recalculation() {
    let entities = [track_obs(1), track_obs(2)];
    let mut engine = budgeted(Some(1));
    for entity in &entities {
        write_obs(&mut engine, entity);
    }
    revoke(&mut engine, BASE + 250);
    for entity in &entities {
        assert_eq!(kept_obs(engine.store(), entity), Some(vec![0xa0]));
    }
    for (done, entity) in entities.iter().enumerate() {
        assert_eq!(
            tick(&mut engine).actions,
            vec![Action::Retract(name(entity))]
        );
        assert_eq!(engine.awaiting_recalc(), 1 - done);
        assert_eq!(kept_obs(engine.store(), entity), None);
    }
}

/// Deux entités en attente reçoivent une `obs` plus ancienne avant leur `Tick`, plus que le
/// budget : chacune est rangée et quitte l'attente, qui retombe à zéro.
#[test]
fn a_pending_obs_entity_stores_an_older_obs_and_leaves_the_waiting_list() {
    let entities = [track_obs(1), track_obs(2), track_obs(3)];
    let mut engine = budgeted(Some(1));
    for entity in &entities {
        write_obs(&mut engine, entity);
    }
    revoke(&mut engine, BASE + 250);
    assert_eq!(engine.awaiting_recalc(), 3);

    for (index, entity) in entities.iter().enumerate().skip(1) {
        let output = receive(&mut engine, &older_obs(entity), OTHER_SEED);
        assert_eq!(
            output.actions,
            vec![
                Action::Retract(name(entity)),
                update(entity, BASE + 200, &[0xb0])
            ]
        );
        id_of(&output);
        assert_eq!(kept_obs(engine.store(), entity), Some(vec![0xb0]));
        assert_eq!(engine.awaiting_recalc(), 3 - index);
    }

    assert_eq!(
        tick(&mut engine).actions,
        vec![Action::Retract(name(&entities[0]))]
    );
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn a_failed_removal_while_loading_a_pending_entity_leaves_it_pending() {
    let store = FlakyStore::new(Rc::default());
    let fail_remove = store.fail_remove.clone();
    let mut engine = budgeted_with(store, Some(1));
    write_obs(&mut engine, OBS);
    revoke(&mut engine, BASE + 250);
    fail_remove.set(true);
    let older = older_obs(OBS);
    let event = || Event::FrameReceived {
        peer: mx_core::NodeId([0; 32]),
        from: FROM,
        frame: encode_envelope_frame(&sealed(&older, OTHER_SEED), 400).expect("tient"),
        now: host(NOW),
    };

    let refused = engine.handle(event());
    assert!(matches!(refused, Err(EngineError::Store(_))), "{refused:?}");
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![0xa0]));

    fail_remove.set(false);
    let output = engine.handle(event()).expect("reprise");
    assert_eq!(
        output.actions,
        vec![Action::Retract(name(OBS)), update(OBS, BASE + 200, &[0xb0])]
    );
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![0xb0]));
    assert_eq!(engine.awaiting_recalc(), 0);
}

#[test]
fn a_failed_removal_at_a_tick_is_reported_by_the_next_event_and_retried() {
    let store = FlakyStore::new(Rc::default());
    let fail_remove = store.fail_remove.clone();
    let mut engine = budgeted_with(store, Some(1));
    write_obs(&mut engine, OBS);
    revoke(&mut engine, BASE + 250);
    fail_remove.set(true);

    assert_eq!(tick(&mut engine).actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(engine.awaiting_recalc(), 0);
    let refused = engine.handle(Event::Tick { now: host(NOW) });
    assert!(matches!(refused, Err(EngineError::Store(_))), "{refused:?}");
    assert_eq!(kept_obs(engine.store().inner(), OBS), Some(vec![0xa0]));

    fail_remove.set(false);
    assert_eq!(tick(&mut engine).actions, Vec::new());
    assert_eq!(kept_obs(engine.store().inner(), OBS), None);
}

/// Moteur à la politique d'accès du registre : un retrait ACL y exclut une `obs` sans rien enlever
/// du journal, ce qui laisse la plus ancienne appliquée sans être stockée.
fn granted_with_budget(budget: usize) -> Engine<MemStore, Ed25519Signer> {
    let keys = [writer(), signer(OTHER_SEED).public_key()];
    let grants = keys.map(|key| (key, "c42/obs"));
    let mut config = EngineConfig::default();
    config.max_recalc_per_tick = NonZeroUsize::new(budget);
    Engine::new(
        MemStore::new(),
        signer(RECEIVER_SEED),
        registry_with_grants(&keys, &grants),
        config,
        mx_custody::StaticPolicy::unsecured(),
    )
}

fn retract_obs_of_writer(engine: &mut Engine<MemStore, Ed25519Signer>, horizon: u64) {
    let op = acl_retraction_op(&writer(), "c42/obs", horizon, 2_000);
    receive(engine, &op, ADMIN_SEED);
}

#[test]
fn deferred_recalc_retracts_unstored_obs_of_revoked_author() {
    let mut engine = granted_with_budget(1);
    receive(
        &mut engine,
        &obs_at(REFERENCE_SEED, OBS, BASE + 300, vec![0xa0]),
        REFERENCE_SEED,
    );
    retract_obs_of_writer(&mut engine, BASE + 250);
    tick(&mut engine);
    assert_eq!(engine.awaiting_recalc(), 0);

    let kept = obs_at(OTHER_SEED, OBS, BASE + 200, vec![0xb0]);
    let kept_out = receive(&mut engine, &kept, OTHER_SEED);
    assert!(matches!(
        kept_out.ingestions.as_slice(),
        [Ingestion::AppliedNotStored(_)]
    ));

    let revoke_other = revocation_op(&signer(OTHER_SEED).public_key(), 0, 3_000, Vec::new());
    receive(&mut engine, &revoke_other, ADMIN_SEED);
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(engine.next_deadline(), Some(NOW));

    let ticked = tick(&mut engine);
    assert_eq!(ticked.actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn deferred_recalc_respects_budget_across_multiple_unstored_obs() {
    const OBS2: &str = "/t1/c42/obs/track/0002";
    let mut engine = granted_with_budget(1);
    for entity in [OBS, OBS2] {
        receive(
            &mut engine,
            &obs_at(REFERENCE_SEED, entity, BASE + 300, vec![0xa0]),
            REFERENCE_SEED,
        );
    }
    retract_obs_of_writer(&mut engine, BASE + 250);
    tick(&mut engine);
    tick(&mut engine);
    assert_eq!(engine.awaiting_recalc(), 0);

    for entity in [OBS, OBS2] {
        let kept = obs_at(OTHER_SEED, entity, BASE + 200, vec![0xb0]);
        let kept_out = receive(&mut engine, &kept, OTHER_SEED);
        assert!(matches!(
            kept_out.ingestions.as_slice(),
            [Ingestion::AppliedNotStored(_)]
        ));
    }

    let revoke_other = revocation_op(&signer(OTHER_SEED).public_key(), 0, 3_000, Vec::new());
    receive(&mut engine, &revoke_other, ADMIN_SEED);
    assert_eq!(engine.awaiting_recalc(), 2);
    assert_eq!(engine.next_deadline(), Some(NOW));

    let first = tick(&mut engine);
    assert_eq!(first.actions, vec![Action::Retract(name(OBS))]);
    assert_eq!(engine.awaiting_recalc(), 1);
    assert_eq!(engine.next_deadline(), Some(NOW));

    let second = tick(&mut engine);
    assert_eq!(second.actions, vec![Action::Retract(name(OBS2))]);
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(engine.next_deadline(), None);
}

#[test]
fn an_enrolment_of_a_key_without_operations_leaves_no_recalculation_to_look_for() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = budgeted_with(store, Some(1));
    let first = state_at(REFERENCE_SEED, REGISTER, BASE + 1, Vec::new(), set(b"a"));
    receive(&mut engine, &first, REFERENCE_SEED);
    let newcomer = signer([0x0e; 32]).public_key();
    let enrolled = receive(&mut engine, &enrolment_op(&newcomer, BASE + 2), ADMIN_SEED);
    assert!(matches!(
        enrolled.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    reads.reset();
    let next = state_at(
        REFERENCE_SEED,
        REGISTER,
        BASE + 3,
        vec![op_id(&first)],
        set(b"b"),
    );
    let output = receive(&mut engine, &next, REFERENCE_SEED);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));

    assert_eq!(reads.entity_ops.get(), 0);
}

/// Regarnie par son auteur d'avant l'horizon, une entité enlevée est décomptée une fois (une
/// chargée) ; liste à sauter pleine (17), le compte est bas, jamais 0 avant la fin du parcours.
#[test]
fn a_withdrawn_entity_written_again_is_counted_once_and_the_recalculation_completes() {
    for (entities, loaded, left, after) in [(9, 1, 8, 0), (18, 17, 1, 1)] {
        let mut engine = budgeted(Some(8));
        for index in 0..entities {
            let late = obs_at(REFERENCE_SEED, &track_obs(index), BASE + 500, vec![1]);
            receive(&mut engine, &late, REFERENCE_SEED);
        }
        revoke(&mut engine, BASE + 200);
        for index in 0..loaded {
            let early = obs_at(REFERENCE_SEED, &track_obs(index), BASE + 100, vec![2]);
            receive(&mut engine, &early, REFERENCE_SEED);
        }
        assert_eq!(engine.awaiting_recalc(), left, "{loaded} chargées");
        tick(&mut engine);
        assert_eq!(engine.awaiting_recalc(), after, "{loaded} chargées");
        tick(&mut engine);
        tick(&mut engine);
        assert_eq!(engine.awaiting_recalc(), 0);
        assert_eq!(engine.next_deadline(), None);
        let last = name(&track_obs(entities - 1));
        assert!(engine.store().latest_obs(&last).expect("journal").is_none());
    }
}

/// L'auteur révoqué réécrit, d'avant son horizon, une entité de sa liste non stockée que le
/// journal ne retient plus : le parcours ne la compte pas une seconde fois.
#[test]
fn an_unstored_obs_entity_written_again_is_not_counted_twice() {
    let mut engine = granted_with_budget(8);
    let other = signer(OTHER_SEED).public_key();
    let shared = track_obs(0);
    let first = obs_at(REFERENCE_SEED, &shared, BASE + 300, vec![0xa0]);
    receive(&mut engine, &first, REFERENCE_SEED);
    retract_obs_of_writer(&mut engine, BASE);
    tick(&mut engine);
    let hidden = obs_at(OTHER_SEED, &shared, BASE + 200, vec![0xb0]);
    assert!(matches!(
        receive(&mut engine, &hidden, OTHER_SEED)
            .ingestions
            .as_slice(),
        [Ingestion::AppliedNotStored(_)]
    ));
    for index in 1..=8 {
        let obs = obs_at(OTHER_SEED, &track_obs(index), BASE + 500, vec![0xb0]);
        receive(&mut engine, &obs, OTHER_SEED);
    }
    let cut = revocation_op(&writer(), BASE + 150, 3_000, Vec::new());
    receive(&mut engine, &cut, ADMIN_SEED);
    tick(&mut engine);
    let cut = revocation_op(&other, BASE + 150, 3_001, Vec::new());
    receive(&mut engine, &cut, ADMIN_SEED);
    assert_eq!(engine.awaiting_recalc(), 9);

    let early = obs_at(OTHER_SEED, &shared, BASE + 100, vec![0xc0]);
    receive(&mut engine, &early, OTHER_SEED);
    assert_eq!(engine.awaiting_recalc(), 8);

    let retracted: Vec<Action> = (1..=8)
        .map(|index| Action::Retract(name(&track_obs(index))))
        .collect();
    assert_eq!(tick(&mut engine).actions, retracted);
    assert_eq!(engine.awaiting_recalc(), 0);
    assert_eq!(engine.next_deadline(), None);
}
