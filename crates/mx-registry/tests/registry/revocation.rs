use super::support::{
    authorized, enrolment, registry, revocation, ADMIN_A, ADMIN_B, NODE, OTHER_NODE,
};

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
fn an_enrolment_received_after_the_revocation_does_not_lift_it() {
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

fn applied(
    registry: &mut mx_registry::Registry,
    draft: super::support::Draft,
) -> mx_registry::RegistryChange {
    let update = registry
        .validate(&draft.signed_by(ADMIN_A))
        .expect("opération valide");
    registry.apply(update)
}

#[test]
fn applying_a_revocation_names_the_key_only_when_its_horizon_drops() {
    use super::support::{enrolment_of, revocation_of};
    use mx_core::Hlc;

    let mut registry = registry();
    let enrolled = applied(&mut registry, enrolment_of(&NODE.public()));
    assert!(!enrolled.is_empty());
    assert!(enrolled.keys.contains(&NODE.public()));
    assert!(enrolled.revocation_cutoffs.is_empty());
    let first = applied(&mut registry, revocation_of(&NODE.public(), 500));
    assert!(!first.is_empty());
    assert!(first.keys.contains(&NODE.public()));
    assert_eq!(
        first.revocation_cutoffs.get(&NODE.public()),
        Some(&Hlc::from_raw(500))
    );
    assert!(applied(&mut registry, revocation_of(&NODE.public(), 500)).is_empty());
    assert!(applied(&mut registry, revocation_of(&NODE.public(), 800)).is_empty());
    let lowered = applied(&mut registry, revocation_of(&NODE.public(), 100));
    assert!(lowered.keys.contains(&NODE.public()));
    assert_eq!(
        lowered.revocation_cutoffs.get(&NODE.public()),
        Some(&Hlc::from_raw(100))
    );
    assert!(registry.is_revoked_at(&NODE.public(), Hlc::from_raw(101)));
    assert!(!registry.is_revoked_at(&NODE.public(), Hlc::from_raw(100)));
    assert!(!registry.is_revoked_at(&OTHER_NODE.public(), Hlc::from_raw(u64::MAX)));
}

#[test]
fn revocation_horizon_and_revocations_expose_retained_horizons() {
    use mx_core::Hlc;

    let mut registry = registry();
    assert_eq!(registry.revocation_horizon(&NODE.public()), None);
    assert_eq!(registry.revocations().count(), 0);

    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation");
    registry
        .admit(&revocation(OTHER_NODE, 0).signed_by(ADMIN_A))
        .expect("révocation");
    registry
        .admit(&revocation(NODE, 200).signed_by(ADMIN_A))
        .expect("révocation plus basse");

    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(Hlc::from_raw(200))
    );
    assert_eq!(
        registry.revocation_horizon(&OTHER_NODE.public()),
        Some(Hlc::from_raw(0))
    );
    let mut expected = vec![
        (NODE.public(), Hlc::from_raw(200)),
        (OTHER_NODE.public(), Hlc::from_raw(0)),
    ];
    expected.sort_by_key(|(key, _)| *key);
    let actual: Vec<_> = registry.revocations().collect();
    assert_eq!(actual, expected);
}
