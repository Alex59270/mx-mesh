use super::support::{enrolment, ADMIN_A, NODE, OTHER_NODE};
use mx_core::Hlc;
use mx_registry::Registry;

fn registry() -> Registry {
    Registry::new("t1", [ADMIN_A.public()]).expect("théâtre valide")
}

#[test]
fn a_key_enrolled_by_an_anchor_key_is_authorized_for_every_hlc() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    for hlc in [0, 1, 1_000, u64::MAX] {
        assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(hlc)));
    }
}

#[test]
fn an_unknown_key_is_not_authorized() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    assert!(!registry.is_authorized(&OTHER_NODE.public(), Hlc::from_raw(1_000)));
}
