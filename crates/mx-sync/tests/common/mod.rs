#![allow(
    dead_code,
    reason = "chaque fichier de test n'emploie qu'une partie de l'outillage"
)]

use std::cell::Cell;
use std::collections::BTreeSet;

use mx_core::{
    Attestation, EntityName, Hlc, NodeId, OpId, Operation, Priority, PublicKey, Signature,
    VerifiedOp,
};
use mx_ports::{
    Inserted, Reconciler, Store, StoreError, SyncDigest, SyncKey, SyncMessage, SyncRange,
};
use mx_store_mem::MemStore;

pub(crate) const NODE_A: NodeId = NodeId([0xa1; 32]);
pub(crate) const NODE_B: NodeId = NodeId([0xb2; 32]);

pub(crate) const APP_CELL: &str = "/t1/c1/state/track/a";
pub(crate) const RESERVED_CELL: &str = "/t1/_mx/state/registry/a";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Spec {
    pub(crate) hlc: u64,
    pub(crate) id: [u8; 32],
    pub(crate) priority: Priority,
    pub(crate) reserved: bool,
}

impl Spec {
    pub(crate) fn key(&self) -> SyncKey {
        SyncKey {
            hlc: Hlc::from_raw(self.hlc),
            id: OpId(self.id),
        }
    }
}

pub(crate) fn id_of(seed: u64) -> [u8; 32] {
    let mut id = [0; 32];
    for (chunk, round) in id.chunks_mut(8).zip(1_u64..) {
        let mixed = seed.wrapping_add(round).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        chunk.copy_from_slice(
            &(mixed ^ (mixed >> 29))
                .wrapping_mul(0xbf58_476d_1ce4_e5b9)
                .to_be_bytes(),
        );
    }
    id
}

fn hlc_offset(seed: u64) -> u64 {
    let mixed = seed.wrapping_mul(0xd6e8_feb8_6659_fd93);
    (mixed ^ (mixed >> 32)).wrapping_mul(0xd6e8_feb8_6659_fd93) >> 16
}

pub(crate) fn spec(seed: u64, priority: Priority) -> Spec {
    Spec {
        hlc: 1_700_000_000_000 + hlc_offset(seed) % 5_000_000,
        id: id_of(seed),
        priority,
        reserved: false,
    }
}

pub(crate) fn verified(spec: &Spec) -> VerifiedOp {
    let entity: EntityName = if spec.reserved {
        RESERVED_CELL
    } else {
        APP_CELL
    }
    .parse()
    .expect("nom valide");
    let op = Operation::new(
        entity,
        vec![],
        Hlc::from_raw(spec.hlc),
        PublicKey([9; 32]),
        spec.priority,
        vec![],
    )
    .expect("opération valide");
    VerifiedOp::assume_verified(OpId(spec.id), op, Attestation::Unit(Signature([0; 64])))
}

pub(crate) fn store_of<'a>(specs: impl IntoIterator<Item = &'a Spec>) -> MemStore {
    let mut store = MemStore::new();
    for spec in specs {
        store.insert(verified(spec)).expect("insertion");
    }
    store
}

#[derive(Debug, Default)]
pub(crate) struct Run {
    pub(crate) events: Vec<(char, &'static str, OpId)>,
    pub(crate) messages: usize,
    pub(crate) bytes: usize,
    pub(crate) largest: usize,
}

impl Run {
    pub(crate) fn ids(&self, who: char, kind: &str) -> BTreeSet<OpId> {
        self.events
            .iter()
            .filter(|(w, k, _)| *w == who && *k == kind)
            .map(|(_, _, id)| *id)
            .collect()
    }

    /// Ce que A détient et B n'a pas, vu des deux pairs.
    pub(crate) fn a_only(&self) -> BTreeSet<OpId> {
        &self.ids('a', "send") | &self.ids('b', "request")
    }

    /// Ce que B détient et A n'a pas, vu des deux pairs.
    pub(crate) fn b_only(&self) -> BTreeSet<OpId> {
        &self.ids('b', "send") | &self.ids('a', "request")
    }
}

/// Joue une réconciliation complète : A ouvre, B répond, jusqu'à la fin de A.
pub(crate) fn run<A: Reconciler, B: Reconciler>(
    a: &mut A,
    store_a: &dyn Store,
    b: &mut B,
    store_b: &dyn Store,
    budget: usize,
) -> Run {
    let mut run = Run::default();
    let mut message = a.initiate(store_a, &NODE_B, budget).expect("ouverture");
    for _ in 0..20_000 {
        record(&mut run, &message, budget);
        let step = b
            .handle(store_b, &NODE_A, &message, budget)
            .expect("le répondeur lit le message");
        collect(&mut run, 'b', &step.to_send, &step.to_request);
        let reply = step.reply.expect("le répondeur répond toujours");
        record(&mut run, &reply, budget);
        let step = a
            .handle(store_a, &NODE_B, &reply, budget)
            .expect("l'initiateur lit la réponse");
        collect(&mut run, 'a', &step.to_send, &step.to_request);
        match step.reply {
            Some(next) => message = next,
            None => return run,
        }
    }
    panic!("la réconciliation ne s'arrête pas");
}

fn record(run: &mut Run, message: &SyncMessage, budget: usize) {
    assert!(
        message.bytes.len() <= budget,
        "message de {} o pour un budget de {budget} o",
        message.bytes.len()
    );
    run.messages += 1;
    run.bytes += message.bytes.len();
    run.largest = run.largest.max(message.bytes.len());
}

fn collect(run: &mut Run, who: char, send: &[OpId], request: &[OpId]) {
    run.events.extend(send.iter().map(|id| (who, "send", *id)));
    run.events
        .extend(request.iter().map(|id| (who, "request", *id)));
}

/// Applique le résultat de la réconciliation : chaque pair reçoit ce qui lui manque.
pub(crate) fn apply(
    run: &Run,
    specs_a: &[Spec],
    specs_b: &[Spec],
) -> (BTreeSet<OpId>, BTreeSet<OpId>) {
    let mut a: BTreeSet<OpId> = specs_a.iter().map(|spec| OpId(spec.id)).collect();
    let mut b: BTreeSet<OpId> = specs_b.iter().map(|spec| OpId(spec.id)).collect();
    a.extend(run.b_only());
    b.extend(run.a_only());
    (a, b)
}

pub(crate) fn ids_of(specs: &[Spec]) -> BTreeSet<OpId> {
    specs.iter().map(|spec| OpId(spec.id)).collect()
}

/// Journal qui compte ses appels, pour borner le travail du répondeur.
pub(crate) struct Counting<'a> {
    pub(crate) inner: &'a MemStore,
    pub(crate) calls: Cell<usize>,
    pub(crate) items: Cell<usize>,
}

impl<'a> Counting<'a> {
    pub(crate) fn new(inner: &'a MemStore) -> Self {
        Self {
            inner,
            calls: Cell::new(0),
            items: Cell::new(0),
        }
    }
}

impl Store for Counting<'_> {
    fn insert(&mut self, _op: VerifiedOp) -> Result<Inserted, StoreError> {
        unreachable!("la réconciliation ne modifie pas le journal")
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
    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.calls.set(self.calls.get() + 1);
        let keys = self.inner.sync_keys_by_priority(priority, after, limit)?;
        self.items.set(self.items.get() + keys.len());
        Ok(keys)
    }
    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.calls.set(self.calls.get() + 1);
        self.inner.sync_digest(range, priority)
    }
}
