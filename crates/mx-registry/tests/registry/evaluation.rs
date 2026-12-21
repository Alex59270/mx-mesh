use super::support::{
    authorized, enrolment, public_key, registry, revocation, revocation_of, ADMIN_A, ADMIN_B, NODE,
    OTHER_NODE, WEAK_KEYS,
};
use mx_crypto::KeyError;
use mx_registry::{Registry, RegistryError};

#[test]
fn a_terrain_revocation_by_a_revoked_author_does_not_count() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    registry
        .admit(&revocation(ADMIN_B, 0).signed_by(ADMIN_A))
        .expect("révocation de B");
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_B))
        .expect("révocation de NODE par B, révoqué");
    assert!(authorized(&registry, NODE, 501));
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation de NODE par A");
    assert!(!authorized(&registry, NODE, 501));
}

#[test]
fn an_enrolment_counts_only_if_its_author_was_not_revoked_at_its_hlc() {
    let mut registry = registry();
    registry
        .admit(&revocation(ADMIN_B, 1_000).signed_by(ADMIN_A))
        .expect("révocation de B");
    registry
        .admit(&enrolment(NODE).at(1_001).signed_by(ADMIN_B))
        .expect("enrôlement au-delà de l'horizon");
    registry
        .admit(&enrolment(OTHER_NODE).at(1_000).signed_by(ADMIN_B))
        .expect("enrôlement à l'horizon");
    assert!(!authorized(&registry, NODE, 0));
    assert!(authorized(&registry, OTHER_NODE, 0));
}

#[test]
fn an_enrolment_by_a_fully_cut_author_is_ignored_but_another_enrolment_authorizes_the_key() {
    let mut registry = registry();
    registry
        .admit(&revocation(ADMIN_B, 0).signed_by(ADMIN_A))
        .expect("révocation de B");
    registry
        .admit(&enrolment(NODE).at(0).signed_by(ADMIN_B))
        .expect("enrôlement par B");
    assert!(!authorized(&registry, NODE, 0));
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement par A");
    assert!(authorized(&registry, NODE, 0));
}

#[test]
fn two_administration_keys_revoking_each_other_are_both_revoked() {
    let mut registry = registry();
    registry
        .admit(&revocation(ADMIN_B, 500).signed_by(ADMIN_A))
        .expect("A révoque B");
    registry
        .admit(&revocation(ADMIN_A, 500).signed_by(ADMIN_B))
        .expect("B révoque A");
    registry
        .admit(&enrolment(NODE).at(501).signed_by(ADMIN_A))
        .expect("enrôlement par A");
    registry
        .admit(&enrolment(OTHER_NODE).at(501).signed_by(ADMIN_B))
        .expect("enrôlement par B");
    assert!(!authorized(&registry, NODE, 0));
    assert!(!authorized(&registry, OTHER_NODE, 0));
    registry
        .admit(&enrolment(NODE).at(500).signed_by(ADMIN_B))
        .expect("enrôlement par B à l'horizon");
    assert!(authorized(&registry, NODE, 0));
}

#[test]
fn a_revocation_may_target_an_administration_key_whose_later_enrolments_then_stop_counting() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).at(500).signed_by(ADMIN_B))
        .expect("enrôlement à l'horizon");
    registry
        .admit(&enrolment(OTHER_NODE).at(501).signed_by(ADMIN_B))
        .expect("enrôlement au-delà de l'horizon");
    assert!(authorized(&registry, OTHER_NODE, 0));
    registry
        .admit(&revocation(ADMIN_B, 500).signed_by(ADMIN_A))
        .expect("révocation d'une clé d'administration");
    assert!(authorized(&registry, NODE, 0));
    assert!(!authorized(&registry, OTHER_NODE, 0));
    assert!(!authorized(&registry, ADMIN_B, 0));
}

#[test]
fn a_weak_key_cannot_be_revoked() {
    for weak in WEAK_KEYS {
        let mut registry = registry();
        assert_eq!(
            registry.admit(&revocation_of(&public_key(weak), 5).signed_by(ADMIN_A)),
            Err(RegistryError::Key(KeyError::Weak(public_key(weak)))),
            "clé {weak}"
        );
    }
}

#[test]
fn merging_registries_of_other_theatre_or_anchor_is_refused() {
    let mut registry = registry();
    let before = registry.clone();
    let other_theatre = Registry::new("t2", [ADMIN_A.public(), ADMIN_B.public()]).expect("t2");
    assert_eq!(
        registry.merge(&other_theatre),
        Err(RegistryError::MismatchedTheatre {
            expected: "t1".to_owned(),
            found: "t2".to_owned()
        })
    );
    let other_anchor = Registry::new("t1", [ADMIN_A.public()]).expect("t1");
    assert_eq!(
        registry.merge(&other_anchor),
        Err(RegistryError::MismatchedAnchor {
            expected: [ADMIN_A.public(), ADMIN_B.public()].into(),
            found: [ADMIN_A.public()].into(),
        })
    );
    assert_eq!(registry, before);
}
