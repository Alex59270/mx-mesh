//! Une suite d'insertions quelconque donne le même `Store` que `MemStore`, avant et après
//! réouverture.

mod common;
mod killed;

use common::{open, Scratch};
use killed::kill;
use mx_core::{
    EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use mx_crypto::{op_id, open_proof, seal, seal_batch_proof, Ed25519Signer};
use mx_ports::{Signer, Store, SyncRange};
use mx_store_mem::MemStore;
use proptest::prelude::*;

const ENTITIES: [&str; 5] = [
    "/t1/c1/state/track/a",
    "/t1/c1/state/track/b",
    "/t1/c1/obs/pos/a",
    "/t1/c1/obs/pos/b",
    "/t1/_mx/state/key/0123456789abcdef",
];
const PRIORITIES: [Priority; 3] = [Priority::Flash, Priority::Immediate, Priority::Routine];

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

/// Opérations signées à l'avance : deux auteurs, des HLC qui se répètent, des parents présents
/// ou absents, une sur trois attestée par une preuve de lot.
fn pool() -> Vec<VerifiedOp> {
    let mut pool: Vec<VerifiedOp> = Vec::new();
    for index in 0..20_usize {
        let signer = signer(u8::from(index % 4 == 1) + 1);
        let entity: EntityName = ENTITIES[index % ENTITIES.len()].parse().expect("nom");
        let is_state = entity.class() == mx_core::DataClass::State;
        let parents = match pool.iter().rev().find(|held| held.op().id() == &entity) {
            Some(parent) if is_state => vec![parent.id()],
            _ => Vec::new(),
        };
        let op = Operation::new(
            entity,
            parents,
            Hlc::default()
                .local_write(UnixMillis(u64::try_from(index / 7).expect("petit") + 1))
                .expect("horloge"),
            signer.public_key(),
            PRIORITIES[index % 3],
            vec![u8::try_from(index).expect("petit")],
        )
        .expect("opération");
        pool.push(if index % 3 == 0 {
            let envelope = seal_batch_proof(std::slice::from_ref(&op), 0, &signer).expect("lot");
            open_proof(envelope).expect("preuve")
        } else {
            mx_crypto::open(seal(&op, &signer).expect("scellement")).expect("ouverture")
        });
        assert_eq!(pool[index].id(), op_id(pool[index].op()));
    }
    pool
}

/// Chaque lecture du port, sur tous les arguments que la réserve d'opérations rend utiles.
fn assert_same(journal: &impl Store, memory: &MemStore, pool: &[VerifiedOp]) {
    let authors: [PublicKey; 3] = [1, 2, 3].map(|seed| signer(seed).public_key());
    let entities: Vec<EntityName> = ENTITIES.iter().map(|e| e.parse().expect("nom")).collect();
    let cursors: Vec<_> = std::iter::once(None)
        .chain(
            memory
                .sync_keys(None, 100)
                .expect("clés")
                .into_iter()
                .map(Some),
        )
        .collect();

    for op in pool {
        let id: OpId = op.id();
        assert_eq!(journal.get(&id), memory.get(&id));
        assert_eq!(
            journal.ops_by_prefix(id.prefix()),
            memory.ops_by_prefix(id.prefix())
        );
    }
    let absent = ParentPrefix([0xee; 16]);
    assert_eq!(journal.ops_by_prefix(absent), memory.ops_by_prefix(absent));
    assert_eq!(journal.missing_parents(), memory.missing_parents());
    for entity in &entities {
        assert_eq!(journal.heads(entity), memory.heads(entity));
        assert_eq!(journal.latest_obs(entity), memory.latest_obs(entity));
        assert_eq!(journal.entity_ops(entity), memory.entity_ops(entity));
    }
    for author in &authors {
        assert_eq!(
            journal.entities_by_author(author),
            memory.entities_by_author(author)
        );
        assert_eq!(journal.max_local_hlc(author), memory.max_local_hlc(author));
        for after in std::iter::once(None).chain(entities.iter().map(Some)) {
            for limit in [0, 1, 10] {
                assert_eq!(
                    journal.entities_by_author_page(author, after, limit),
                    memory.entities_by_author_page(author, after, limit)
                );
            }
        }
    }
    for after in &cursors {
        for limit in [0, 1, 100] {
            assert_eq!(
                journal.sync_keys(after.as_ref(), limit),
                memory.sync_keys(after.as_ref(), limit)
            );
            for priority in PRIORITIES {
                assert_eq!(
                    journal.sync_keys_by_priority(priority, after.as_ref(), limit),
                    memory.sync_keys_by_priority(priority, after.as_ref(), limit)
                );
            }
        }
        for priority in PRIORITIES {
            let range = SyncRange::new(*after, None);
            assert_eq!(
                journal.sync_digest(range, priority),
                memory.sync_digest(range, priority)
            );
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Insert(usize),
    Remove(usize),
    Commit,
    Kill,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        5 => (0..20_usize).prop_map(Step::Insert),
        2 => (0..ENTITIES.len()).prop_map(Step::Remove),
        2 => Just(Step::Commit),
        1 => Just(Step::Kill),
    ]
}

fn apply(store: &mut impl Store, step: Step, pool: &[VerifiedOp]) {
    match step {
        Step::Insert(index) => {
            store.insert(pool[index].clone()).expect("insertion");
        }
        Step::Remove(index) => store
            .remove_obs(&ENTITIES[index].parse().expect("nom"))
            .expect("retrait"),
        Step::Commit | Step::Kill => {}
    }
}

fn replayed(steps: &[Step], pool: &[VerifiedOp]) -> MemStore {
    let mut store = MemStore::new();
    for &step in steps {
        apply(&mut store, step, pool);
    }
    store
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 24,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn any_insertions_give_the_same_store_as_memory(
        picked in prop::collection::vec(0..20_usize, 0..24),
        reopen_at in 0..24_usize,
    ) {
        let pool = pool();
        let scratch = Scratch::new();
        let path = scratch.path();
        let mut journal = open(&path);
        let mut memory = MemStore::new();
        for (step, index) in picked.into_iter().enumerate() {
            if step == reopen_at {
                journal.commit().expect("validation");
                drop(journal);
                journal = open(&path);
            }
            let op = pool[index].clone();
            prop_assert_eq!(journal.insert(op.clone()), memory.insert(op));
        }
        assert_same(&journal, &memory, &pool);
        journal.commit().expect("validation");
        drop(journal);
        assert_same(&open(&path), &memory, &pool);
    }

    /// Lots quelconques, coupés n'importe où : le fichier porte ce que la dernière validation a vu,
    /// comme un journal en mémoire qui n'aurait reçu que cela.
    #[test]
    fn a_killed_journal_holds_what_the_last_commit_saw(
        steps in prop::collection::vec(step(), 0..32),
    ) {
        let pool = pool();
        let scratch = Scratch::new();
        let path = scratch.path();
        let mut journal = open(&path);
        let mut applied: Vec<Step> = Vec::new();
        let mut committed = 0;
        for step in steps {
            match step {
                Step::Commit => {
                    journal.commit().expect("validation");
                    committed = applied.len();
                }
                Step::Kill => {
                    kill(journal);
                    journal = open(&path);
                    applied.truncate(committed);
                    assert_same(&journal, &replayed(&applied, &pool), &pool);
                }
                change => {
                    apply(&mut journal, change, &pool);
                    applied.push(change);
                    assert_same(&journal, &replayed(&applied, &pool), &pool);
                }
            }
        }
        kill(journal);
        applied.truncate(committed);
        assert_same(&open(&path), &replayed(&applied, &pool), &pool);
    }
}
