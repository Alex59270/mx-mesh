use mx_core::Hlc;

use super::support::{
    acl_grant, acl_retraction, authorized, enrolment, enrolment_expiring, name, registry,
    revocation, revocation_of, Draft, Key, ADMIN_A, ADMIN_B, ADMIN_C, NODE, OTHER_NODE,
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

fn applied(registry: &mut mx_registry::Registry, draft: Draft) -> mx_registry::RegistryChange {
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

/// `ADMIN_C` n'est pas dans l'ancre de [`registry`] : une clé d'administration retirée.
#[test]
fn a_revocation_target_is_named_whoever_signed() {
    let registry = registry();
    for author in [ADMIN_A, ADMIN_C] {
        let op = revocation(NODE, 100).signed_by(author);
        assert_eq!(registry.revocation_target(&op), Some(NODE.public()));
    }
    let of_an_anchor_key = revocation(ADMIN_A, 100).signed_by(ADMIN_C);
    assert_eq!(
        registry.revocation_target(&of_an_anchor_key),
        Some(ADMIN_A.public())
    );
    assert_eq!(registry.revocation_horizon(&NODE.public()), None);
}

#[test]
fn an_admitted_revocation_revokes_its_target_only_if_its_signatures_suffice() {
    use mx_core::Hlc;

    let deep = revocation(NODE, 0)
        .at_hlc(Hlc::from_raw(u64::MAX))
        .signed_by(ADMIN_A);
    for (mut registry, horizon) in [
        (registry(), Some(Hlc::from_raw(0))),
        (two_admin_registry(), None),
    ] {
        registry.admit(&deep).expect("révocation");
        assert_eq!(registry.revocation_target(&deep), Some(NODE.public()));
        assert_eq!(registry.revocation_horizon(&NODE.public()), horizon);
    }
}

/// Deux voix sur les deux de l'ancre sont nécessaires pour qu'un horizon profond compte.
fn two_admin_registry() -> mx_registry::Registry {
    let config = mx_registry::RegistryConfig::for_anchor(2).with_k_admin(2);
    mx_registry::Registry::with_config("t1", [ADMIN_A.public(), ADMIN_B.public()], config)
        .expect("registre")
}

#[test]
fn only_a_well_formed_revocation_of_the_theatre_has_a_target() {
    let registry = registry();
    let enrolment = enrolment(NODE).signed_by(ADMIN_C);
    let grant = acl_grant(NODE, "").signed_by(ADMIN_C);
    let retraction = acl_retraction(NODE, "", 100).signed_by(ADMIN_C);
    let elsewhere = Draft {
        name: name("t2", &NODE.public()),
        ..revocation(NODE, 100)
    }
    .signed_by(ADMIN_C);
    let unreadable = Draft {
        payload: vec![0xff],
        ..revocation(NODE, 100)
    }
    .signed_by(ADMIN_C);
    for op in [enrolment, grant, retraction, elsewhere, unreadable] {
        assert_eq!(registry.revocation_target(&op), None, "{op:?}");
    }
}

/// Seules les révocations comptent : ni l'inconnu, ni l'expiration, ni la clé d'administration.
#[test]
fn a_key_is_cut_by_revocation_only_where_an_enrolment_would_otherwise_cover_it() {
    let cut = |registry: &mx_registry::Registry, key: Key, hlc| {
        registry.is_cut_by_revocation(&key.public(), Hlc::from_raw(hlc))
    };
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, 900).signed_by(ADMIN_A))
        .expect("enrôlement expirant");
    for hlc in [0, 900, 901] {
        assert!(!cut(&registry, NODE, hlc), "sans révocation, {hlc}");
    }
    registry
        .admit(&revocation(NODE, 500).signed_by(ADMIN_A))
        .expect("révocation");
    for (hlc, expected) in [(500, false), (501, true), (900, true), (901, false)] {
        assert_eq!(cut(&registry, NODE, hlc), expected, "horizon, {hlc}");
    }

    registry
        .admit(&revocation(OTHER_NODE, 0).signed_by(ADMIN_A))
        .expect("révocation d'une clé jamais enrôlée");
    assert!(!cut(&registry, OTHER_NODE, 1));
    assert!(!cut(&registry, ADMIN_A, 1));
}

/// L'enrôlement signé par un administrateur révoqué avant lui ne vaut plus : sa clé est coupée
/// par ce retrait, tant qu'aucun autre enrôlement ne la couvre.
#[test]
fn a_key_is_cut_by_the_revocation_of_the_administrator_who_enrolled_it() {
    let cut = |registry: &mx_registry::Registry, hlc| {
        registry.is_cut_by_revocation(&NODE.public(), Hlc::from_raw(hlc))
    };
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).at(1_000).signed_by(ADMIN_A))
        .expect("enrôlement");
    registry
        .admit(
            &revocation_of(&ADMIN_A.public(), 2_000)
                .at(3_000)
                .signed_by(ADMIN_B),
        )
        .expect("retrait postérieur à l'enrôlement");
    assert!(!cut(&registry, 1));
    registry
        .admit(
            &revocation_of(&ADMIN_A.public(), 999)
                .at(3_001)
                .signed_by(ADMIN_B),
        )
        .expect("retrait antérieur à l'enrôlement");
    assert!(cut(&registry, 1));
    registry
        .admit(&enrolment(NODE).at(4_000).signed_by(ADMIN_B))
        .expect("réenrôlement");
    assert!(!cut(&registry, 1));
}
