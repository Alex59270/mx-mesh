#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::{
    Attestation, EntityName, Hlc, NodeId, OpId, Operation, Priority, PublicKey, Signature,
    VerifiedOp,
};
use mx_ports::{Reconciler, Store, SyncMessage};
use mx_store_mem::MemStore;
use mx_sync::{
    message_priority, NaiveHeads, NaiveIds, RangeConfig, RangeReconciler, WorkLimits,
    MIN_BUDGET_BYTES,
};

fn journal() -> MemStore {
    let mut store = MemStore::new();
    let entity: EntityName = "/t1/c1/state/track/a".parse().expect("nom valide");
    for index in 0_u8..48 {
        let mut id = [index; 32];
        id[0] = index.wrapping_mul(37);
        let priority = match index % 3 {
            0 => Priority::Flash,
            1 => Priority::Immediate,
            _ => Priority::Routine,
        };
        let op = Operation::new(
            entity.clone(),
            vec![],
            Hlc::from_raw(1_000 + u64::from(index) * 17),
            PublicKey([9; 32]),
            priority,
            vec![],
        )
        .expect("opération valide");
        let verified =
            VerifiedOp::assume_verified(OpId(id), op, Attestation::Unit(Signature([0; 64])));
        store.insert(verified).expect("insertion");
    }
    store
}

fuzz_target!(|data: &[u8]| {
    let Some((&selector, bytes)) = data.split_first() else {
        return;
    };
    let budget = usize::from(selector) * 6 + 1;
    let message = SyncMessage {
        bytes: bytes.to_vec(),
    };
    let store = journal();
    let peer = NodeId([1; 32]);
    let readable = message_priority(&message).is_ok();

    let mut range = RangeReconciler::new(RangeConfig::new().with_work(WorkLimits::new(0)));
    let mut naive = NaiveIds::default();
    let mut heads = NaiveHeads::default();
    assert!(heads.initiate(&store, &peer, budget).is_ok());
    let outcomes = [
        range.handle(&store, &peer, &message, budget),
        naive.handle(&store, &peer, &message, budget),
    ];
    for outcome in outcomes {
        assert_eq!(outcome.is_ok(), readable);
        if let Some(reply) = outcome.ok().and_then(|step| step.reply) {
            assert!(reply.bytes.len() <= budget.max(MIN_BUDGET_BYTES));
        }
    }
    if let Ok(step) = heads.handle(&store, &peer, &message, budget) {
        assert!(readable);
        if let Some(reply) = step.reply {
            assert!(reply.bytes.len() <= budget.max(MIN_BUDGET_BYTES));
        }
    }
});
