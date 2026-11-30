use super::support::{enrolment, revocation, Key, ADMIN_A, ADMIN_B, NODE, OTHER_NODE};
use mx_core::Hlc;
use mx_registry::Registry;

fn registry() -> Registry {
    Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public()]).expect("théâtre valide")
}

fn authorized(registry: &Registry, key: Key, hlc: u64) -> bool {
    registry.is_authorized(&key.public(), Hlc::from_raw(hlc))
}

#[test]
fn operations_up_to_the_horizon_stay_authorized_and_later_ones_are_not() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation");
    assert!(authorized(&registry, NODE, 0));
    assert!(authorized(&registry, NODE, 499));
    assert!(authorized(&registry, NODE, 500));
    assert!(!authorized(&registry, NODE, 501));
    assert!(!authorized(&registry, NODE, u64::MAX));
    assert!(!authorized(&registry, OTHER_NODE, 0));
}

#[test]
fn horizon_zero_cuts_every_operation_hlc_zero_included() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    registry
        .admit(&revocation(NODE, 0).signed_by(ADMIN_A))
        .expect("révocation");
    for hlc in [0, 1, 1_000, u64::MAX] {
        assert!(!authorized(&registry, NODE, hlc), "hlc {hlc}");
    }
}

#[test]
fn the_smallest_horizon_wins_whatever_the_order() {
    for order in [[500, 100], [100, 500]] {
        let mut registry = registry();
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement");
        for horizon in order {
            registry
                .admit(&revocation(NODE, horizon).signed_by(ADMIN_A))
                .expect("révocation");
        }
        assert!(authorized(&registry, NODE, 100));
        assert!(!authorized(&registry, NODE, 101));
    }
}

#[test]
fn a_revocation_cannot_be_lifted_by_enrolling_again() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation");
    registry
        .admit(&enrolment(NODE).at(9_000).signed_by(ADMIN_B))
        .expect("nouvel enrôlement");
    assert!(!authorized(&registry, NODE, 501));
}

#[test]
fn an_enrolment_received_before_the_revocation_does_not_escape_it() {
    let mut registry = registry();
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation");
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    assert!(authorized(&registry, NODE, 500));
    assert!(!authorized(&registry, NODE, 501));
}
