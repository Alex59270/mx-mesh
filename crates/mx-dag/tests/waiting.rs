use std::num::NonZeroUsize;

use mx_dag::{Admission, WaitingBuffer};
use proptest::prelude::*;

fn capacity(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).expect("non nul")
}

fn keys(buffer: &WaitingBuffer<u32, char>) -> Vec<u32> {
    buffer.iter().map(|(key, _)| *key).collect()
}

#[test]
fn a_full_buffer_evicts_its_oldest_entry_and_says_which() {
    let mut buffer = WaitingBuffer::new(capacity(2));
    assert_eq!(buffer.insert(1, 'a'), Admission::Added);
    assert_eq!(buffer.insert(2, 'b'), Admission::Added);
    assert_eq!(buffer.insert(3, 'c'), Admission::Evicted(1, 'a'));
    assert_eq!(keys(&buffer), [2, 3]);
}

#[test]
fn a_key_already_present_is_a_duplicate_and_changes_nothing() {
    let mut buffer = WaitingBuffer::new(capacity(2));
    buffer.insert(1, 'a');
    buffer.insert(2, 'b');
    assert_eq!(buffer.insert(1, 'z'), Admission::Duplicate);
    assert_eq!(keys(&buffer), [1, 2]);
    assert_eq!(buffer.get(&1), Some(&'a'));
}

#[test]
fn removing_an_entry_frees_its_place() {
    let mut buffer = WaitingBuffer::new(capacity(2));
    buffer.insert(1, 'a');
    buffer.insert(2, 'b');
    assert_eq!(buffer.remove(&1), Some('a'));
    assert_eq!(buffer.remove(&1), None);
    assert_eq!(buffer.insert(3, 'c'), Admission::Added);
    assert_eq!(keys(&buffer), [2, 3]);
    assert!(buffer.contains(&3));
    assert!(!buffer.contains(&1));
}

#[test]
fn entries_can_be_changed_in_place() {
    let mut buffer = WaitingBuffer::new(capacity(2));
    buffer.insert(1, 'a');
    for (_, value) in buffer.iter_mut() {
        *value = 'q';
    }
    assert_eq!(buffer.get(&1), Some(&'q'));
    assert_eq!(buffer.len(), 1);
    assert!(!buffer.is_empty());
}

proptest! {
    #[test]
    fn the_buffer_never_exceeds_its_capacity_and_keeps_the_newest_distinct_keys(
        cap in 1_usize..8,
        inserted in prop::collection::btree_set(any::<u32>(), 0..40),
        shuffle in any::<u64>(),
    ) {
        let mut order: Vec<u32> = inserted.into_iter().collect();
        let len = order.len().max(1);
        order.rotate_left(usize::try_from(shuffle).unwrap_or(0) % len);
        let mut buffer = WaitingBuffer::new(capacity(cap));
        for key in &order {
            buffer.insert(*key, 'x');
            prop_assert!(buffer.len() <= cap);
        }
        let start = order.len().saturating_sub(cap);
        prop_assert_eq!(keys(&buffer), order[start..].to_vec());
    }
}

#[test]
fn len_and_emptiness_follow_the_entries() {
    let mut buffer = WaitingBuffer::new(capacity(3));
    assert!(buffer.is_empty());
    assert_eq!(buffer.len(), 0);
    buffer.insert(1_u32, 'a');
    buffer.insert(2, 'b');
    assert!(!buffer.is_empty());
    assert_eq!(buffer.len(), 2);
}

#[test]
fn an_entry_found_by_key_can_be_changed_in_place_without_moving() {
    let mut buffer = WaitingBuffer::new(capacity(3));
    buffer.insert(1, 'a');
    buffer.insert(2, 'b');
    if let Some(value) = buffer.get_mut(&1) {
        *value = 'z';
    }
    assert_eq!(buffer.get_mut(&9), None);
    assert_eq!(keys(&buffer), [1, 2]);
    assert_eq!(buffer.get(&1), Some(&'z'));
    assert_eq!(buffer.get(&2), Some(&'b'));
}
