mod contract;

use std::collections::HashSet;

use mx_core::{OpId, ParentPrefix, Priority};
use mx_ports::{Inserted, Signer, Store, SyncKey, SyncRange};
use mx_store_mem::MemStore;
use proptest::prelude::*;

#[test]
fn insert_twice_is_already_present() {
    contract::insert_twice_is_already_present(MemStore::new());
}

#[test]
fn heads_are_ops_no_other_cites() {
    contract::heads_are_ops_no_other_cites(MemStore::new());
}

#[test]
fn heads_follow_out_of_order_insertions() {
    contract::heads_follow_out_of_order_insertions(MemStore::new());
}

#[test]
fn latest_obs_is_greatest_hlc() {
    contract::latest_obs_is_greatest_hlc(MemStore::new());
}

#[test]
fn latest_obs_breaks_ties_by_author_then_id() {
    contract::latest_obs_breaks_ties_by_author_then_id(MemStore::new());
}

#[test]
fn missing_parents_lists_cited_but_absent() {
    contract::missing_parents_lists_cited_but_absent(MemStore::new());
}

#[test]
fn sync_keys_pages_in_order() {
    contract::sync_keys_pages_in_order(MemStore::new());
}

#[test]
fn obs_keeps_only_the_latest_per_entity() {
    contract::obs_keeps_only_the_latest_per_entity(&MemStore::new);
}

#[test]
fn superseded_obs_is_not_reinserted() {
    contract::superseded_obs_is_not_reinserted(MemStore::new());
}

#[test]
fn ops_by_prefix_finds_matching_sorted_and_drops_superseded_obs() {
    contract::ops_by_prefix_finds_matching_sorted_and_drops_superseded_obs(MemStore::new());
}

#[test]
fn entity_ops_returns_sorted_ops_and_updates_on_obs_replacement() {
    contract::entity_ops_returns_sorted_ops_and_updates_on_obs_replacement(MemStore::new());
}

#[test]
fn entities_by_author_tracks_unique_sorted_and_obs_replacement() {
    contract::entities_by_author_tracks_unique_sorted_and_obs_replacement(MemStore::new());
}

#[test]
fn entities_by_author_page_walks_sorted_pages_and_drops_superseded_obs() {
    contract::entities_by_author_page_walks_sorted_pages_and_drops_superseded_obs(MemStore::new());
}

#[test]
fn sync_keys_by_priority_pages_by_priority_and_excludes_mx_and_superseded_obs() {
    contract::sync_keys_by_priority_pages_by_priority_and_excludes_mx_and_superseded_obs(
        MemStore::new(),
    );
}

#[test]
fn sync_digest_tracks_ranges_priorities_and_obs_replacement() {
    contract::sync_digest_tracks_ranges_priorities_and_obs_replacement(MemStore::new());
}

#[test]
fn max_local_hlc_ignores_other_authors_including_future_state_and_tracks_obs_replacement() {
    contract::max_local_hlc_ignores_other_authors_including_future_state_and_tracks_obs_replacement(
        MemStore::new(),
    );
}

#[test]
fn indexed_methods_match_default_fallback() {
    contract::indexed_methods_match_default_fallback(MemStore::new());
}

#[test]
fn whole_contract() {
    contract::run_all(MemStore::new);
}

proptest! {
    #[test]
    fn heads_are_exactly_the_uncited_state_ops(
        links in proptest::collection::vec((0usize..8, 0usize..8), 1..8),
        shuffle in any::<u64>(),
    ) {
        let alice = contract::signer(1);
        let entity = "/t1/c1/state/track/a";
        let mut ops = Vec::new();
        for (i, (p1, p2)) in links.iter().enumerate() {
            let mut parents: Vec<OpId> = [*p1, *p2]
                .into_iter()
                .filter(|p| *p < i)
                .map(|p| ops.get(p).map(|op: &mx_core::VerifiedOp| op.id()).unwrap())
                .collect();
            parents.sort();
            parents.dedup();
            let at = contract::hlc(u64::try_from(i).unwrap() + 1);
            ops.push(contract::verified(&alice, entity, parents, at, &[u8::try_from(i).unwrap()]));
        }
        let cited: HashSet<OpId> = ops.iter().flat_map(|op| op.op().parents().to_vec()).collect();
        let mut expected: Vec<OpId> = ops.iter().map(|op| op.id()).filter(|id| !cited.contains(id)).collect();
        expected.sort();

        let mut order: Vec<usize> = (0..ops.len()).collect();
        let mut seed = shuffle;
        for i in (1..order.len()).rev() {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            order.swap(i, usize::try_from(seed >> 33).unwrap() % (i + 1));
        }
        let mut store = MemStore::new();
        for i in &order {
            prop_assert_eq!(store.insert(ops[*i].clone()).unwrap(), Inserted::New);
        }
        prop_assert_eq!(store.heads(&contract::name(entity)).unwrap(), expected);
        prop_assert!(store.missing_parents().unwrap().is_empty());
        for op in &ops {
            prop_assert_eq!(store.insert(op.clone()).unwrap(), Inserted::AlreadyPresent);
        }
    }

    #[test]
    fn indexed_methods_match_default_over_arbitrary_sequences(
        steps in proptest::collection::vec((0usize..3, 0usize..4, 1u64..8, any::<u8>()), 1..24),
    ) {
        let signers = [contract::signer(1), contract::signer(2), contract::signer(3)];
        let entities = [
            "/t1/c1/state/track/a",
            "/t1/c1/state/track/b",
            "/t1/c1/obs/pos/a",
            "/t1/c1/obs/pos/b",
        ];
        let mut store = MemStore::new();
        let mut prefixes = vec![ParentPrefix([0xaa; 16])];
        for (author_idx, entity_idx, ms, payload) in steps {
            let op = contract::verified(
                &signers[author_idx],
                entities[entity_idx],
                vec![],
                contract::hlc(ms),
                &[payload],
            );
            prefixes.push(op.id().prefix());
            store.insert(op).unwrap();
        }
        let fallback = contract::DefaultView::new(&store);
        for prefix in prefixes {
            prop_assert_eq!(
                store.ops_by_prefix(prefix).unwrap(),
                fallback.ops_by_prefix(prefix).unwrap()
            );
        }
        for entity in entities {
            let entity = contract::name(entity);
            prop_assert_eq!(
                store.entity_ops(&entity).unwrap(),
                fallback.entity_ops(&entity).unwrap()
            );
        }
        for who in &signers {
            let key = who.public_key();
            prop_assert_eq!(
                store.entities_by_author(&key).unwrap(),
                fallback.entities_by_author(&key).unwrap()
            );
            for cursor in [
                None,
                Some(contract::name("/t1/c1/obs/pos/a")),
                Some(contract::name("/t1/c1/state/track/b")),
            ] {
                for limit in [0usize, 1, 3, 10] {
                    prop_assert_eq!(
                        store
                            .entities_by_author_page(&key, cursor.as_ref(), limit)
                            .unwrap(),
                        fallback
                            .entities_by_author_page(&key, cursor.as_ref(), limit)
                            .unwrap()
                    );
                }
            }
        }
    }

    #[test]
    fn sync_and_hlc_methods_match_default_over_arbitrary_sequences(
        steps in proptest::collection::vec(
            (0usize..3, 0usize..5, 0usize..3, 1u64..12, any::<u8>()),
            1..32,
        ),
    ) {
        let signers = [contract::signer(1), contract::signer(2), contract::signer(3)];
        let entities = [
            "/t1/c1/state/track/a",
            "/t1/c1/state/track/b",
            "/t1/c1/obs/pos/a",
            "/t1/c1/obs/pos/b",
            "/t1/_mx/state/key/0123456789abcdef",
        ];
        let priorities = [Priority::Routine, Priority::Immediate, Priority::Flash];
        let mut store = MemStore::new();
        let mut inserted_keys = Vec::new();
        for (author_idx, entity_idx, prio_idx, ms, payload) in steps {
            let entity = entities[entity_idx];
            let priority = if entity.contains("/_mx/") {
                Priority::Flash
            } else {
                priorities[prio_idx]
            };
            let op = contract::verified_with_priority(
                &signers[author_idx],
                entity,
                vec![],
                contract::hlc(ms),
                priority,
                &[payload],
            );
            inserted_keys.push(SyncKey {
                hlc: op.op().hlc(),
                id: op.id(),
            });
            store.insert(op).unwrap();
        }
        inserted_keys.sort();
        inserted_keys.dedup();
        let fallback = contract::DefaultView::new(&store);
        for who in &signers {
            let key = who.public_key();
            prop_assert_eq!(
                store.max_local_hlc(&key).unwrap(),
                fallback.max_local_hlc(&key).unwrap()
            );
        }
        let sample_bounds = [
            None,
            inserted_keys.first().copied(),
            inserted_keys.get(inserted_keys.len() / 2).copied(),
            inserted_keys.last().copied(),
        ];
        for priority in priorities {
            for cursor in &sample_bounds {
                for limit in [0usize, 1, 3, 20] {
                    prop_assert_eq!(
                        store
                            .sync_keys_by_priority(priority, cursor.as_ref(), limit)
                            .unwrap(),
                        fallback
                            .sync_keys_by_priority(priority, cursor.as_ref(), limit)
                            .unwrap()
                    );
                }
            }
            for lo in sample_bounds {
                for hi in sample_bounds {
                    let range = SyncRange::new(lo, hi);
                    prop_assert_eq!(
                        store.sync_digest(range, priority).unwrap(),
                        fallback.sync_digest(range, priority).unwrap()
                    );
                }
            }
        }
    }
}

#[test]
fn len_counts_the_operations_held() {
    let author = contract::signer(1);
    let write =
        |entity, ms| contract::verified(&author, entity, Vec::new(), contract::hlc(ms), b"v");
    let (state, obs) = ("/t1/c1/state/track/a", "/t1/c1/obs/pos/a");
    let mut store = MemStore::new();
    assert!(store.is_empty());
    assert_eq!(store.len(), 0);

    store.insert(write(state, 1)).expect("state");
    store.insert(write(state, 1)).expect("doublon");
    store.insert(write(state, 2)).expect("second state");
    store.insert(write(obs, 4)).expect("obs");
    assert_eq!(store.len(), 3);
    store.insert(write(obs, 5)).expect("obs qui supplante");
    store.insert(write(obs, 3)).expect("obs supplantée");
    assert_eq!(store.len(), 3);

    let entity = obs.parse().expect("nom");
    store.remove_obs(&entity).expect("retrait");
    assert_eq!(store.len(), 2);
    store.remove_obs(&entity).expect("retrait sans obs");
    assert_eq!(store.len(), 2);
    assert!(!store.is_empty());
}
