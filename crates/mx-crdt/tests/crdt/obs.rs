use mx_core::Hlc;
use mx_crdt::{EntityState, Snapshot};

use crate::support::{author, entry, id, name, MemDag, OBS};

fn apply(state: &mut EntityState, op: u8, hlc: u64, by: u8, value: &[u8]) {
    state
        .apply(&entry(id(op), &[], hlc, author(by), value), &MemDag::new())
        .expect("obs");
}

fn snapshot(hlc: u64, value: &[u8]) -> Option<Snapshot> {
    Some(Snapshot {
        hlc: Hlc::from_raw(hlc),
        value: value.to_vec(),
    })
}

#[test]
fn an_obs_entity_without_observation_has_no_value() {
    let state = EntityState::new(&name(OBS)).expect("obs");
    assert_eq!(state.snapshot(), None);
}

#[test]
fn the_value_of_an_obs_is_the_latest_observation_whatever_the_arrival_order() {
    let mut forward = EntityState::new(&name(OBS)).expect("obs");
    apply(&mut forward, 1, 10, 1, b"old");
    apply(&mut forward, 2, 20, 1, b"new");
    let mut backward = EntityState::new(&name(OBS)).expect("obs");
    apply(&mut backward, 2, 20, 1, b"new");
    apply(&mut backward, 1, 10, 1, b"old");
    assert_eq!(forward.snapshot(), snapshot(20, b"new"));
    assert_eq!(forward, backward);
}
