//! Seuil d'administration `k_admin`, verrous convergents d'horizon profond et de quota,
//! récupération après révocation d'un administrateur compromis et convergence.

use std::sync::OnceLock;

use super::support::{
    acl_grant, acl_retraction, authorized, enrolment, enrolment_expiring, registry, revocation,
    revocation_of, Draft, Key, ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D, NODE, NODE_C, NODE_D,
    OTHER_NODE, OUTSIDER,
};
use mx_core::{EntityName, Hlc, Millis, VerifiedOp};
use mx_ports::AccessPolicy;
use mx_registry::{Registry, RegistryConfig, RegistryError};
use proptest::prelude::*;

const HOUR_MS: u64 = 3_600_000;
const DAY_MS: u64 = 86_400_000;

fn hlc(ms: u64) -> Hlc {
    Hlc::from_raw(ms << 16)
}

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom d'entité valide")
}

fn can_write(registry: &Registry, author: Key, name: &str, hlc: Hlc) -> bool {
    registry.can_write(&author.public(), &entity(name), hlc)
}

fn anchored(admins: &[Key]) -> Registry {
    Registry::new("t1", admins.iter().map(|key| key.public())).expect("théâtre valide")
}

fn anchored_with(admins: &[Key], config: RegistryConfig) -> Registry {
    Registry::with_config("t1", admins.iter().map(|key| key.public()), config)
        .expect("config valide")
}

fn admit(registry: &mut Registry, draft: Draft, author: Key) {
    registry
        .admit(&draft.signed_by(author))
        .expect("opération de registre valide");
}

#[test]
fn registry_config_defaults_follow_the_anchor_size() {
    assert_eq!(RegistryConfig::for_anchor(1).k_admin, 1);
    assert_eq!(RegistryConfig::for_anchor(2).k_admin, 1);
    assert_eq!(RegistryConfig::for_anchor(3).k_admin, 2);
    assert_eq!(RegistryConfig::for_anchor(9).k_admin, 2);
    let config = RegistryConfig::for_anchor(3);
    assert_eq!(config.max_solo_horizon_depth, Millis(86_400_000));
    assert_eq!(config.solo_revocations_per_window, 3);
    assert_eq!(config.solo_window, Millis(3_600_000));

    assert_eq!(
        Registry::new("t1", [ADMIN_A.public()])
            .expect("théâtre valide")
            .config()
            .k_admin,
        1
    );
    assert_eq!(anchored(&[ADMIN_A, ADMIN_B]).config().k_admin, 1);
    assert_eq!(anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]).config().k_admin, 2);
}

#[test]
fn registry_config_refuses_out_of_range_threshold_and_zero_window() {
    let admins = [ADMIN_A, ADMIN_B, ADMIN_C];
    let base = RegistryConfig::for_anchor(admins.len());
    assert_eq!(
        Registry::with_config(
            "t1",
            admins.iter().map(|key| key.public()),
            base.with_k_admin(0)
        ),
        Err(RegistryError::InvalidAdminThreshold {
            k_admin: 0,
            anchor_len: 3
        })
    );
    assert_eq!(
        Registry::with_config(
            "t1",
            admins.iter().map(|key| key.public()),
            base.with_k_admin(4)
        ),
        Err(RegistryError::InvalidAdminThreshold {
            k_admin: 4,
            anchor_len: 3
        })
    );
    assert_eq!(
        Registry::with_config(
            "t1",
            admins.iter().map(|key| key.public()),
            base.with_solo_window(Millis(0))
        ),
        Err(RegistryError::InvalidSoloWindow)
    );
    assert_eq!(
        Registry::new("t1", []),
        Err(RegistryError::InvalidAdminThreshold {
            k_admin: 1,
            anchor_len: 0
        })
    );
}

#[test]
fn registry_config_accepts_custom_bounds() {
    let config = RegistryConfig::for_anchor(3)
        .with_k_admin(3)
        .with_max_solo_horizon_depth(Millis(10))
        .with_solo_revocations_per_window(1)
        .with_solo_window(Millis(100));
    let registry = anchored_with(&[ADMIN_A, ADMIN_B, ADMIN_C], config);
    assert_eq!(registry.config(), config);
}

#[test]
fn one_administrator_cannot_revoke_an_administration_key_at_threshold_two() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, revocation(ADMIN_C, 500).at(1_000), ADMIN_A);
    assert_eq!(registry.revocation_horizon(&ADMIN_C.public()), None);
    admit(&mut registry, enrolment(NODE).at(600), ADMIN_C);
    assert!(authorized(&registry, NODE, 600));

    admit(&mut registry, revocation(ADMIN_C, 500).at(1_000), ADMIN_B);
    assert_eq!(
        registry.revocation_horizon(&ADMIN_C.public()),
        Some(Hlc::from_raw(500))
    );
    assert!(!authorized(&registry, NODE, 0));
}

#[test]
fn the_same_administrator_voting_twice_does_not_reach_the_threshold() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, revocation(ADMIN_C, 400).at(1_000), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_C, 600).at(2_000), ADMIN_A);
    assert_eq!(registry.revocation_horizon(&ADMIN_C.public()), None);

    admit(&mut registry, revocation(ADMIN_C, 350).at(2_000), ADMIN_B);
    assert_eq!(
        registry.revocation_horizon(&ADMIN_C.public()),
        Some(Hlc::from_raw(400))
    );
}

#[test]
fn the_effective_horizon_is_the_k_admin_th_smallest_single_horizon_per_author() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D]);
    for (author, horizon) in [(ADMIN_A, 900), (ADMIN_B, 300), (ADMIN_C, 600)] {
        admit(
            &mut registry,
            revocation(ADMIN_D, horizon).at(1_000),
            author,
        );
    }
    assert_eq!(
        registry.revocation_horizon(&ADMIN_D.public()),
        Some(Hlc::from_raw(600))
    );
}

#[test]
fn a_recent_node_revocation_counts_in_solo() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(1_000), ADMIN_A);
    let op_ms = 200_000_000;
    let horizon = op_ms - 1_000;
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(horizon).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(hlc(horizon))
    );
    assert!(!authorized(&registry, NODE, hlc(horizon + 1).to_raw()));
}

#[test]
fn lock_one_accepts_the_exact_depth_boundary_and_refuses_strictly_deeper() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    let op_ms = 200_000_000;
    let boundary_horizon = op_ms - DAY_MS;
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(boundary_horizon).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(hlc(boundary_horizon))
    );

    let mut deep = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    let deep_horizon = boundary_horizon - 1;
    admit(
        &mut deep,
        revocation_of(&OTHER_NODE.public(), hlc(deep_horizon).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    assert_eq!(deep.revocation_horizon(&OTHER_NODE.public()), None);
}

#[test]
fn lock_one_requires_k_admin_distinct_admins_for_a_deep_node_revocation() {
    let op_ms = 200_000_000;
    let deeper = op_ms - DAY_MS - 1;
    let deep_other = deeper - 5_000;
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(deeper).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE.public()), None);
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(deep_other).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_B,
    );
    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(hlc(deeper))
    );

    let mut zero = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut zero,
        revocation_of(&OTHER_NODE.public(), 0).at_hlc(hlc(1_000)),
        ADMIN_A,
    );
    assert_eq!(zero.revocation_horizon(&OTHER_NODE.public()), None);
    admit(
        &mut zero,
        revocation_of(&OTHER_NODE.public(), 0).at_hlc(hlc(1_000)),
        ADMIN_B,
    );
    assert_eq!(
        zero.revocation_horizon(&OTHER_NODE.public()),
        Some(Hlc::from_raw(0))
    );
}

#[test]
fn lock_one_applies_to_acl_retractions() {
    let op_ms = 200_000_000;
    let deep = op_ms - DAY_MS - 1;
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(1_000), ADMIN_A);
    admit(
        &mut registry,
        acl_grant(NODE, "c42/state").at(1_000),
        ADMIN_A,
    );
    admit(
        &mut registry,
        acl_retraction(NODE, "c42/state", hlc(deep).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    assert!(can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        hlc(deep + 1)
    ));
    admit(
        &mut registry,
        acl_retraction(NODE, "c42/state", hlc(deep).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_B,
    );
    assert!(!can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        hlc(deep + 1)
    ));
    assert!(can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        hlc(deep)
    ));

    let mut zero = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut zero, enrolment(NODE).at(1_000), ADMIN_A);
    admit(&mut zero, acl_grant(NODE, "c42/state").at(1_000), ADMIN_A);
    admit(
        &mut zero,
        acl_retraction(NODE, "c42/state", 0).at_hlc(hlc(1_000)),
        ADMIN_A,
    );
    assert!(can_write(&zero, NODE, "/t1/c42/state/track/a", hlc(0)));
    admit(
        &mut zero,
        acl_retraction(NODE, "c42/state", 0).at_hlc(hlc(1_000)),
        ADMIN_B,
    );
    assert!(!can_write(&zero, NODE, "/t1/c42/state/track/a", hlc(0)));
}

#[test]
fn lock_two_limits_distinct_targets_per_window_and_deduplicates_a_target() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE_D).at(1_000), ADMIN_A);
    admit(
        &mut registry,
        acl_grant(NODE_D, "c42/state").at(1_000),
        ADMIN_A,
    );

    admit(
        &mut registry,
        revocation_of(&NODE.public(), op(1_000).to_raw()).at_hlc(op(1_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE.public(), op(500).to_raw()).at_hlc(op(2_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&OTHER_NODE.public(), op(2_500).to_raw()).at_hlc(op(3_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE_C.public(), op(3_500).to_raw()).at_hlc(op(4_000)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE.public()), Some(op(500)));
    assert_eq!(
        registry.revocation_horizon(&OTHER_NODE.public()),
        Some(op(2_500))
    );
    assert_eq!(
        registry.revocation_horizon(&NODE_C.public()),
        Some(op(3_500))
    );

    admit(
        &mut registry,
        acl_retraction(NODE_D, "c42/state", op(4_500).to_raw()).at_hlc(op(5_000)),
        ADMIN_A,
    );
    assert!(can_write(
        &registry,
        NODE_D,
        "/t1/c42/state/track/a",
        op(9_000)
    ));

    admit(
        &mut registry,
        acl_retraction(NODE_D, "c42/state", op(5_500).to_raw()).at_hlc(op(6_000)),
        ADMIN_B,
    );
    let effective = op(5_500);
    assert!(can_write(
        &registry,
        NODE_D,
        "/t1/c42/state/track/a",
        effective
    ));
    assert!(!can_write(
        &registry,
        NODE_D,
        "/t1/c42/state/track/a",
        Hlc::from_raw(effective.to_raw() + 1)
    ));
}

#[test]
fn lock_two_resets_the_quota_in_the_next_window() {
    let window = 10 * HOUR_MS;
    let next = window + HOUR_MS;
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    for (target, offset) in [
        (NODE, 1_000),
        (OTHER_NODE, 2_000),
        (NODE_C, 3_000),
        (NODE_D, 4_000),
    ] {
        admit(
            &mut registry,
            revocation_of(&target.public(), hlc(window + offset - 500).to_raw())
                .at_hlc(hlc(window + offset)),
            ADMIN_A,
        );
    }
    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(hlc(window + 500))
    );
    assert_eq!(registry.revocation_horizon(&NODE_D.public()), None);
    let next_horizon = hlc(next + 1_000).to_raw() - 400;
    admit(
        &mut registry,
        revocation_of(&NODE_D.public(), next_horizon).at_hlc(hlc(next + 1_000)),
        ADMIN_A,
    );
    assert_eq!(
        registry.revocation_horizon(&NODE_D.public()),
        Some(Hlc::from_raw(next_horizon))
    );
}

#[test]
fn lock_two_shares_one_quota_between_key_revocations_and_acl_retractions() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(1_000), ADMIN_A);
    admit(&mut registry, enrolment(NODE_D).at(1_000), ADMIN_A);
    admit(&mut registry, acl_grant(NODE_D, "c42").at(1_000), ADMIN_A);
    admit(&mut registry, acl_grant(NODE_D, "c7").at(1_000), ADMIN_A);

    admit(
        &mut registry,
        revocation_of(&NODE.public(), op(1_000).to_raw()).at_hlc(op(1_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        acl_retraction(NODE_D, "c42", op(2_000).to_raw()).at_hlc(op(2_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&OTHER_NODE.public(), op(3_000).to_raw()).at_hlc(op(3_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        acl_retraction(NODE_D, "c7", op(4_000).to_raw()).at_hlc(op(4_000)),
        ADMIN_A,
    );
    assert!(registry.is_revoked_at(&NODE.public(), op(2_000)));
    assert!(registry.is_revoked_at(&OTHER_NODE.public(), op(3_500)));
    assert!(!can_write(
        &registry,
        NODE_D,
        "/t1/c42/state/track/a",
        op(5_000)
    ));
    assert!(can_write(
        &registry,
        NODE_D,
        "/t1/c7/state/track/a",
        op(5_000)
    ));
}

#[test]
fn lock_two_breaks_ties_by_target_order() {
    let base = 10 * HOUR_MS;
    let op = hlc(base + 1_000);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    let mut sorted = [NODE, OTHER_NODE, NODE_C, NODE_D];
    sorted.sort_by_key(|key| key.public());
    for key in sorted {
        admit(
            &mut registry,
            revocation_of(&key.public(), op.to_raw()).at_hlc(op),
            ADMIN_A,
        );
    }
    for key in &sorted[..3] {
        assert_eq!(
            registry.revocation_horizon(&key.public()),
            Some(op),
            "clé {key:?}"
        );
    }
    assert_eq!(registry.revocation_horizon(&sorted[3].public()), None);
}

#[test]
fn custom_limits_change_the_effective_horizon() {
    let config = RegistryConfig::for_anchor(3)
        .with_max_solo_horizon_depth(Millis(500))
        .with_solo_revocations_per_window(1)
        .with_solo_window(Millis(100));
    let mut registry = anchored_with(&[ADMIN_A, ADMIN_B, ADMIN_C], config);
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(900).to_raw()).at_hlc(hlc(1_000)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE.public()), Some(hlc(900)));
    admit(
        &mut registry,
        revocation_of(&OTHER_NODE.public(), hlc(1_400).to_raw()).at_hlc(hlc(1_500)),
        ADMIN_A,
    );
    assert_eq!(
        registry.revocation_horizon(&OTHER_NODE.public()),
        Some(hlc(1_400))
    );
    admit(
        &mut registry,
        revocation_of(&NODE_C.public(), hlc(1_450).to_raw()).at_hlc(hlc(1_550)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE_C.public()), None);
    admit(
        &mut registry,
        revocation_of(&NODE_D.public(), hlc(1_000).to_raw()).at_hlc(hlc(1_600)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE_D.public()), None);
}

#[test]
fn lock_two_with_zero_quota_requires_threshold_and_admin_revocations_do_not_consume_terrain_quota()
{
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);

    let zero_config = RegistryConfig::for_anchor(3).with_solo_revocations_per_window(0);
    let mut zero = anchored_with(&[ADMIN_A, ADMIN_B, ADMIN_C], zero_config);
    admit(
        &mut zero,
        revocation_of(&NODE.public(), op(500).to_raw()).at_hlc(op(1_000)),
        ADMIN_A,
    );
    assert_eq!(zero.revocation_horizon(&NODE.public()), None);
    admit(
        &mut zero,
        revocation_of(&NODE.public(), op(500).to_raw()).at_hlc(op(1_000)),
        ADMIN_B,
    );
    assert_eq!(zero.revocation_horizon(&NODE.public()), Some(op(500)));

    let mut reg = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut reg,
        revocation_of(&ADMIN_C.public(), op(100).to_raw()).at_hlc(op(100)),
        ADMIN_A,
    );
    for (target, offset) in [(NODE, 1_000), (OTHER_NODE, 2_000), (NODE_C, 3_000)] {
        admit(
            &mut reg,
            revocation_of(&target.public(), op(offset - 500).to_raw()).at_hlc(op(offset)),
            ADMIN_A,
        );
    }
    for (target, offset) in [(NODE, 1_000), (OTHER_NODE, 2_000), (NODE_C, 3_000)] {
        assert_eq!(
            reg.revocation_horizon(&target.public()),
            Some(op(offset - 500))
        );
    }
}

#[test]
fn tied_admin_horizons_and_same_author_order_select_the_k_admin_th_horizon() {
    let mut reg = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D]);
    admit(&mut reg, revocation(ADMIN_D, 600).at(1_000), ADMIN_A);
    admit(&mut reg, revocation(ADMIN_D, 400).at(1_001), ADMIN_A);
    admit(&mut reg, revocation(ADMIN_D, 400).at(1_002), ADMIN_B);
    admit(&mut reg, revocation(ADMIN_D, 800).at(1_003), ADMIN_C);
    assert_eq!(
        reg.revocation_horizon(&ADMIN_D.public()),
        Some(Hlc::from_raw(400))
    );

    let config_k3 = RegistryConfig::for_anchor(4).with_k_admin(3);
    let mut reg3 = anchored_with(&[ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D], config_k3);
    admit(&mut reg3, revocation(ADMIN_D, 400).at(1_000), ADMIN_A);
    admit(&mut reg3, revocation(ADMIN_D, 400).at(1_001), ADMIN_B);
    admit(&mut reg3, revocation(ADMIN_D, 800).at(1_002), ADMIN_C);
    assert_eq!(
        reg3.revocation_horizon(&ADMIN_D.public()),
        Some(Hlc::from_raw(800))
    );
}

#[test]
fn mutual_revocation_of_two_admin_groups_fails_closed() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D]);
    for target in [ADMIN_C, ADMIN_D] {
        admit(&mut registry, revocation(target, 0).at(1_000), ADMIN_A);
        admit(&mut registry, revocation(target, 0).at(1_000), ADMIN_B);
    }
    for target in [ADMIN_A, ADMIN_B] {
        admit(&mut registry, revocation(target, 0).at(1_000), ADMIN_C);
        admit(&mut registry, revocation(target, 0).at(1_000), ADMIN_D);
    }
    for admin in [ADMIN_A, ADMIN_B, ADMIN_C, ADMIN_D] {
        assert_eq!(
            registry.revocation_horizon(&admin.public()),
            Some(Hlc::from_raw(0)),
            "administrateur {admin:?}"
        );
    }
    admit(&mut registry, enrolment(NODE).at(1_000), ADMIN_A);
    assert!(!authorized(&registry, NODE, 0));
}

#[test]
fn revoking_a_compromised_admin_invalidates_its_terrain_operations_after_t_vol() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_A);
    admit(&mut registry, enrolment(OTHER_NODE).at(600), ADMIN_A);
    admit(&mut registry, revocation(NODE, 300).at(800), ADMIN_A);
    assert!(!authorized(&registry, NODE, 600));
    assert!(authorized(&registry, OTHER_NODE, 0));

    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    assert_eq!(registry.revocation_horizon(&ADMIN_A.public()), None);
    assert!(!authorized(&registry, NODE, 600));

    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_C);
    assert_eq!(
        registry.revocation_horizon(&ADMIN_A.public()),
        Some(Hlc::from_raw(500))
    );
    assert!(authorized(&registry, NODE, 600));
    assert!(!authorized(&registry, OTHER_NODE, 0));
}

#[test]
fn a_compromised_admin_revoked_at_zero_has_even_its_hlc_zero_operations_invalidated() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(0), ADMIN_A);
    assert!(authorized(&registry, NODE, 0));
    admit(&mut registry, revocation(ADMIN_A, 0).at(1_000), ADMIN_B);
    admit(&mut registry, revocation(ADMIN_A, 0).at(1_000), ADMIN_C);
    assert_eq!(
        registry.revocation_horizon(&ADMIN_A.public()),
        Some(Hlc::from_raw(0))
    );
    assert!(!authorized(&registry, NODE, 0));
}

#[test]
fn a_compromised_admin_keeps_its_terrain_operations_at_or_before_t_vol() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(500), ADMIN_A);
    admit(&mut registry, enrolment(OTHER_NODE).at(501), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_C);
    assert!(authorized(&registry, NODE, 0));
    assert!(!authorized(&registry, OTHER_NODE, 0));
}

#[test]
fn revoking_a_compromised_admin_invalidates_its_acl_operations_after_t_vol() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_B);
    admit(&mut registry, acl_grant(NODE, "c42").at(700), ADMIN_A);
    admit(&mut registry, acl_grant(NODE, "c7").at(400), ADMIN_A);
    admit(
        &mut registry,
        acl_retraction(NODE, "c7", 200).at(800),
        ADMIN_A,
    );
    assert!(can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        Hlc::from_raw(800)
    ));
    assert!(!can_write(
        &registry,
        NODE,
        "/t1/c7/state/track/a",
        Hlc::from_raw(600)
    ));

    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_C);
    assert!(!can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        Hlc::from_raw(800)
    ));
    assert!(can_write(
        &registry,
        NODE,
        "/t1/c7/state/track/a",
        Hlc::from_raw(600)
    ));
}

#[test]
fn a_terrain_revocation_by_a_revoked_admin_is_invalidated() {
    let mut registry = registry();
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_B, 0).at(1_000), ADMIN_A);
    admit(&mut registry, revocation(NODE, 500).at(1_000), ADMIN_B);
    assert!(authorized(&registry, NODE, 501));
    admit(&mut registry, revocation(NODE, 500).at(1_000), ADMIN_A);
    assert!(!authorized(&registry, NODE, 501));
}

fn terrain_pool() -> &'static [VerifiedOp] {
    static POOL: OnceLock<Vec<VerifiedOp>> = OnceLock::new();
    POOL.get_or_init(|| {
        let base = 10 * HOUR_MS;
        let next = 11 * HOUR_MS;
        let deep_op = 300_000_000;
        let deep_horizon = deep_op - DAY_MS - 1;
        let admins = [ADMIN_A, ADMIN_B, ADMIN_C];
        let node_targets = [NODE, OTHER_NODE, NODE_C];
        let mut ops = Vec::new();
        for author in admins {
            for target in node_targets {
                ops.push(enrolment(target).at(1_000).signed_by(author));
                for (offset, horizon) in [
                    (1_000, 500),
                    (2_000, 1_000),
                    (3_000, 2_000),
                    (4_000, 1_000),
                    (5_000, 3_000),
                ] {
                    ops.push(
                        revocation_of(&target.public(), hlc(horizon).to_raw())
                            .at_hlc(hlc(base + offset))
                            .signed_by(author),
                    );
                }
                ops.push(
                    revocation_of(&target.public(), hlc(deep_horizon).to_raw())
                        .at_hlc(hlc(deep_op))
                        .signed_by(author),
                );
                ops.push(
                    revocation_of(&target.public(), 0)
                        .at_hlc(hlc(next + 1_000))
                        .signed_by(author),
                );
            }
            for target in admins {
                for (offset, horizon) in [(1_000, 0), (2_000, 500), (3_000, 1_000)] {
                    ops.push(
                        revocation(target, horizon)
                            .at_hlc(hlc(base + offset))
                            .signed_by(author),
                    );
                }
            }
            for prefix in ["c42", "c42/state"] {
                ops.push(acl_grant(NODE, prefix).at(1_000).signed_by(author));
                for (offset, horizon) in
                    [(1_000, 500), (2_000, 1_000), (3_000, 2_000), (4_000, 1_000)]
                {
                    ops.push(
                        acl_retraction(NODE, prefix, hlc(horizon).to_raw())
                            .at_hlc(hlc(base + offset))
                            .signed_by(author),
                    );
                }
                ops.push(
                    acl_retraction(NODE, prefix, hlc(deep_horizon).to_raw())
                        .at_hlc(hlc(deep_op))
                        .signed_by(author),
                );
            }
        }
        ops
    })
}

fn built(ops: &[VerifiedOp]) -> Registry {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    for op in ops {
        let _ = registry.admit(op);
    }
    registry
}

fn answers(registry: &Registry) -> Vec<bool> {
    let mut answers = Vec::new();
    for key in [NODE, OTHER_NODE, NODE_C, NODE_D, ADMIN_A, ADMIN_B, ADMIN_C] {
        for ms in [
            0,
            500,
            1_000,
            2_000,
            5_000,
            10 * HOUR_MS + 5_000,
            11 * HOUR_MS + 2_000,
            300_000_000,
            u64::MAX >> 16,
        ] {
            answers.push(registry.is_authorized(&key.public(), hlc(ms)));
        }
    }
    for name in [
        "/t1/c42/obs/track/a",
        "/t1/c42/state/track/a",
        "/t1/c7/state/track/a",
    ] {
        for ms in [0, 1_000, 5_000, 10 * HOUR_MS + 5_000, 300_000_000] {
            answers.push(can_write(registry, NODE, name, hlc(ms)));
        }
    }
    answers
}

fn picked() -> impl Strategy<Value = Vec<VerifiedOp>> {
    proptest::sample::subsequence(terrain_pool().to_vec(), 0..=14)
}

fn two_orders() -> impl Strategy<Value = (Vec<VerifiedOp>, Vec<VerifiedOp>)> {
    picked().prop_flat_map(|ops| (Just(ops.clone()), Just(ops).prop_shuffle()))
}

fn merged(mut left: Registry, right: &Registry) -> Registry {
    left.merge(right)
        .expect("même théâtre, même ancre et même configuration");
    left
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn the_threshold_answers_converge_whatever_the_reception_order((ops, shuffled) in two_orders()) {
        let ordered = built(&ops);
        let backward = built(&shuffled);
        prop_assert_eq!(answers(&ordered), answers(&backward));
        prop_assert_eq!(ordered.fingerprint(), backward.fingerprint());
        prop_assert_eq!(&ordered, &backward);
    }

    #[test]
    fn the_threshold_state_merges_commutatively_associatively_and_idempotently(
        a in picked(),
        b in picked(),
        c in picked(),
    ) {
        let (ra, rb, rc) = (built(&a), built(&b), built(&c));
        let ab = merged(ra.clone(), &rb);
        prop_assert_eq!(&ab, &merged(rb.clone(), &ra));
        prop_assert_eq!(
            merged(merged(ra.clone(), &rb), &rc),
            merged(ra.clone(), &merged(rb.clone(), &rc))
        );
        prop_assert_eq!(&merged(ra.clone(), &ra), &ra);
        prop_assert_eq!(&merged(ab.clone(), &rb), &ab);
        let all: Vec<VerifiedOp> = a.iter().chain(&b).cloned().collect();
        let union = built(&all);
        prop_assert_eq!(answers(&ab), answers(&union));
        prop_assert_eq!(ab.fingerprint(), union.fingerprint());
        prop_assert_eq!(&ab, &union);
        let all_merged = merged(merged(ra.clone(), &rb), &rc);
        let abc: Vec<VerifiedOp> = a.iter().chain(&b).chain(&c).cloned().collect();
        prop_assert_eq!(&all_merged, &built(&abc));
    }

    #[test]
    fn the_threshold_state_is_independent_of_the_order_of_reception(ops in picked()) {
        let forward = built(&ops);
        let backward = {
            let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
            for op in ops.iter().rev() {
                let _ = registry.admit(op);
            }
            registry
        };
        prop_assert_eq!(answers(&forward), answers(&backward));
        prop_assert_eq!(forward, backward);
    }
}

#[test]
fn merging_registries_with_different_configs_is_refused() {
    let mut left = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    let right = Registry::with_config(
        "t1",
        [ADMIN_A, ADMIN_B, ADMIN_C].iter().map(|key| key.public()),
        RegistryConfig::for_anchor(3).with_k_admin(3),
    )
    .expect("config valide");
    let before = left.clone();
    assert_eq!(
        left.merge(&right),
        Err(RegistryError::MismatchedConfig {
            expected: RegistryConfig::for_anchor(3),
            found: RegistryConfig::for_anchor(3).with_k_admin(3),
        })
    );
    assert_eq!(left, before);
}

#[test]
fn a_terrain_target_need_not_be_enrolled() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, revocation(OUTSIDER, 500).at(1_000), ADMIN_A);
    assert_eq!(
        registry.revocation_horizon(&OUTSIDER.public()),
        Some(Hlc::from_raw(500))
    );
}

#[test]
fn authorization_cutoff_follows_revocation_and_valid_enrolments() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    assert_eq!(
        registry.authorization_cutoff(&NODE.public()),
        Some(Hlc::from_raw(0))
    );
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_A);
    admit(&mut registry, enrolment(NODE).at(200), ADMIN_B);
    assert_eq!(registry.authorization_cutoff(&NODE.public()), None);
    admit(&mut registry, revocation(NODE, 800).at(1_000), ADMIN_A);
    assert_eq!(
        registry.authorization_cutoff(&NODE.public()),
        Some(Hlc::from_raw(800))
    );

    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_C);
    assert_eq!(
        registry.authorization_cutoff(&ADMIN_A.public()),
        Some(Hlc::from_raw(500))
    );
    assert_eq!(registry.authorization_cutoff(&NODE.public()), None);
    assert_eq!(
        registry.authorization_cutoff(&OTHER_NODE.public()),
        Some(Hlc::from_raw(0))
    );

    admit(&mut registry, enrolment(OTHER_NODE).at(600), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_C, 400).at(1_000), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_C, 400).at(1_000), ADMIN_B);
    assert_eq!(
        registry.authorization_cutoff(&OTHER_NODE.public()),
        Some(Hlc::from_raw(0))
    );
}

#[test]
fn adding_an_earlier_key_target_in_a_window_reports_the_displaced_target() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    for (target, offset) in [(NODE, 1_000), (OTHER_NODE, 2_000), (NODE_C, 3_000)] {
        admit(
            &mut registry,
            revocation_of(&target.public(), op(offset).to_raw()).at_hlc(op(offset)),
            ADMIN_A,
        );
        assert_eq!(
            registry.revocation_horizon(&target.public()),
            Some(op(offset))
        );
    }
    let earlier = revocation_of(&NODE_D.public(), op(500).to_raw()).at_hlc(op(500));
    let update = registry
        .validate(&earlier.signed_by(ADMIN_A))
        .expect("valide");
    let change = registry.apply(update);
    assert!(change.keys.contains(&NODE_C.public()));
    assert!(change.keys.contains(&NODE_D.public()));
    assert_eq!(registry.revocation_horizon(&NODE_C.public()), None);
    assert_eq!(registry.revocation_horizon(&NODE_D.public()), Some(op(500)));
}

#[test]
fn adding_an_earlier_acl_target_in_a_window_reports_the_displaced_target() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    for key in [NODE, OTHER_NODE, NODE_C] {
        admit(&mut registry, enrolment(key).at(1_000), ADMIN_B);
        for prefix in ["c42", "c7"] {
            admit(
                &mut registry,
                acl_grant(key, prefix).at_hlc(hlc(1_000)),
                ADMIN_B,
            );
        }
    }
    for (target, prefix, offset) in [
        (NODE, "c42", 1_000),
        (NODE, "c7", 2_000),
        (OTHER_NODE, "c7", 3_000),
    ] {
        admit(
            &mut registry,
            acl_retraction(target, prefix, op(offset).to_raw()).at_hlc(op(offset)),
            ADMIN_A,
        );
    }
    assert!(!can_write(
        &registry,
        OTHER_NODE,
        "/t1/c7/state/track/a",
        op(4_000)
    ));
    let earlier = acl_retraction(NODE_C, "c42", op(500).to_raw()).at_hlc(op(500));
    let update = registry
        .validate(&earlier.signed_by(ADMIN_A))
        .expect("valide");
    let change = registry.apply(update);
    assert!(change.acl_targets.contains(&NODE_C.public()));
    assert!(change.acl_targets.contains(&OTHER_NODE.public()));
    assert!(!change.is_empty());
    assert!(can_write(
        &registry,
        OTHER_NODE,
        "/t1/c7/state/track/a",
        op(4_000)
    ));
}

#[test]
fn revoking_an_admin_reports_the_revocations_it_signed_as_lifted() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, revocation(OTHER_NODE, 300).at(800), ADMIN_A);
    assert_eq!(
        registry.revocation_horizon(&OTHER_NODE.public()),
        Some(Hlc::from_raw(300))
    );
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    let update = registry
        .validate(&revocation(ADMIN_A, 500).at(1_000).signed_by(ADMIN_C))
        .expect("vote valide");
    let change = registry.apply(update);
    assert!(change.keys.contains(&OTHER_NODE.public()));
    assert_eq!(registry.revocation_horizon(&OTHER_NODE.public()), None);
}

#[test]
fn revoking_an_admin_reports_the_acl_grants_it_signed_as_invalidated() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_B);
    admit(&mut registry, acl_grant(NODE, "c42").at(700), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    let update = registry
        .validate(&revocation(ADMIN_A, 500).at(1_000).signed_by(ADMIN_C))
        .expect("vote valide");
    let change = registry.apply(update);
    assert!(change.acl_targets.contains(&NODE.public()));
    assert!(!change.keys.contains(&NODE.public()));
    assert!(!can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        Hlc::from_raw(800)
    ));
}

#[test]
fn a_remaining_valid_grant_keeps_the_acl_descriptor_unchanged() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_B);
    admit(&mut registry, acl_grant(NODE, "c42").at(700), ADMIN_A);
    admit(&mut registry, acl_grant(NODE, "c42").at(700), ADMIN_B);
    admit(&mut registry, revocation(ADMIN_A, 500).at(1_000), ADMIN_B);
    let update = registry
        .validate(&revocation(ADMIN_A, 500).at(1_000).signed_by(ADMIN_C))
        .expect("vote valide");
    let change = registry.apply(update);
    assert!(!change.acl_targets.contains(&NODE.public()));
    assert!(can_write(
        &registry,
        NODE,
        "/t1/c42/state/track/a",
        Hlc::from_raw(900)
    ));
}

#[test]
fn applying_an_acl_retraction_without_a_grant_reports_the_target() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(1_000), ADMIN_A);
    let update = registry
        .validate(
            &acl_retraction(NODE, "c42", 500)
                .at_hlc(hlc(1_000))
                .signed_by(ADMIN_A),
        )
        .expect("retrait valide");
    let change = registry.apply(update);
    assert!(change.acl_targets.contains(&NODE.public()));
    assert!(change.keys.is_empty());
}

#[test]
fn per_author_minimum_horizon_feeds_the_deep_threshold() {
    let op_ms = 200_000_000;
    let boundary = op_ms - DAY_MS;
    let first = boundary - 100;
    let second = boundary - 1_000;
    let other = boundary - 500;
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(first).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(second).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE.public(), hlc(other).to_raw()).at_hlc(hlc(op_ms)),
        ADMIN_B,
    );
    assert_eq!(
        registry.revocation_horizon(&NODE.public()),
        Some(hlc(other))
    );
}

#[test]
fn quota_orders_targets_by_their_earliest_hlc_in_the_window() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        revocation_of(&NODE.public(), op(1_000).to_raw()).at_hlc(op(1_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&OTHER_NODE.public(), op(2_000).to_raw()).at_hlc(op(2_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE_C.public(), op(3_000).to_raw()).at_hlc(op(3_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE_D.public(), op(4_000).to_raw()).at_hlc(op(4_000)),
        ADMIN_A,
    );
    admit(
        &mut registry,
        revocation_of(&NODE.public(), op(5_000).to_raw()).at_hlc(op(5_000)),
        ADMIN_A,
    );
    assert_eq!(registry.revocation_horizon(&NODE.public()), Some(op(1_000)));
    assert_eq!(
        registry.revocation_horizon(&NODE_C.public()),
        Some(op(3_000))
    );
    assert_eq!(registry.revocation_horizon(&NODE_D.public()), None);
}

#[test]
fn administration_votes_do_not_consume_the_solo_quota_on_keys() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let targets = [(NODE, 2_000), (OTHER_NODE, 3_000), (NODE_C, 4_000)];
    for admin_first in [true, false] {
        let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
        let admin_vote = revocation(ADMIN_C, 500)
            .at_hlc(op(1_000))
            .signed_by(ADMIN_A);
        let node_votes: Vec<_> = targets
            .iter()
            .map(|(target, offset)| {
                revocation_of(&target.public(), op(*offset).to_raw())
                    .at_hlc(op(*offset))
                    .signed_by(ADMIN_A)
            })
            .collect();
        let mut ops = Vec::with_capacity(4);
        if admin_first {
            ops.push(admin_vote);
            ops.extend(node_votes);
        } else {
            ops.extend(node_votes);
            ops.push(admin_vote);
        }
        for op in &ops {
            registry.admit(op).expect("vu par le registre");
        }
        assert_eq!(registry.revocation_horizon(&ADMIN_C.public()), None);
        for (target, offset) in targets {
            assert_eq!(
                registry.revocation_horizon(&target.public()),
                Some(op(offset)),
                "cible {target:?}, vote admin en premier : {admin_first}"
            );
        }
    }
}

#[test]
fn administration_votes_do_not_consume_the_solo_quota_on_acl_retractions() {
    let base = 10 * HOUR_MS;
    let op = |offset: u64| hlc(base + offset);
    let prefixes = ["c42", "c7", "c4"];
    for admin_first in [true, false] {
        let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
        admit(&mut registry, enrolment(NODE).at(100), ADMIN_B);
        for prefix in prefixes {
            admit(&mut registry, acl_grant(NODE, prefix).at(100), ADMIN_B);
        }
        let admin_vote = revocation(ADMIN_C, 500)
            .at_hlc(op(1_000))
            .signed_by(ADMIN_A);
        let acl_votes: Vec<_> = prefixes
            .iter()
            .enumerate()
            .map(|(index, prefix)| {
                let offset = 2_000 + 1_000 * u64::try_from(index).expect("index court");
                acl_retraction(NODE, prefix, op(offset).to_raw())
                    .at_hlc(op(offset))
                    .signed_by(ADMIN_A)
            })
            .collect();
        let mut ops = Vec::with_capacity(4);
        if admin_first {
            ops.push(admin_vote);
            ops.extend(acl_votes);
        } else {
            ops.extend(acl_votes);
            ops.push(admin_vote);
        }
        for op in &ops {
            registry.admit(op).expect("vu par le registre");
        }
        for prefix in prefixes {
            let name = format!("/t1/{prefix}/obs/track/a");
            let entity = name.parse().expect("nom valide");
            assert!(
                !registry.can_write(&NODE.public(), &entity, op(5_000)),
                "préfixe {prefix}, vote admin en premier : {admin_first}"
            );
        }
    }
}

#[test]
fn revoking_an_admin_reports_the_loss_of_an_enrolment_renewal() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        enrolment_expiring(NODE, 1_000).at(50),
        ADMIN_B,
    );
    admit(&mut registry, enrolment(NODE).at(200), ADMIN_A);
    admit(&mut registry, revocation(ADMIN_A, 100).at(1_000), ADMIN_B);
    let update = registry
        .validate(&revocation(ADMIN_A, 100).at(1_000).signed_by(ADMIN_C))
        .expect("vote valide");
    let change = registry.apply(update);
    assert!(change.keys.contains(&NODE.public()));
}

#[test]
fn extending_an_enrolment_coverage_reports_the_key() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        enrolment_expiring(NODE, 1_000).at(50),
        ADMIN_B,
    );
    let update = registry
        .validate(&enrolment(NODE).at(200).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    let change = registry.apply(update);
    assert!(change.keys.contains(&NODE.public()));
}

#[test]
fn authorization_cutoff_uses_the_maximum_enrolment_expiry_and_the_smallest_horizon() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(
        &mut registry,
        enrolment_expiring(NODE, 1_000).at(50),
        ADMIN_B,
    );
    admit(
        &mut registry,
        enrolment_expiring(NODE, 2_000).at(60),
        ADMIN_A,
    );
    assert_eq!(
        registry.authorization_cutoff(&NODE.public()),
        Some(Hlc::from_raw(2_000))
    );
    admit(&mut registry, revocation(NODE, 1_500).at(1_000), ADMIN_A);
    assert_eq!(
        registry.authorization_cutoff(&NODE.public()),
        Some(Hlc::from_raw(1_500))
    );
    admit(&mut registry, revocation(NODE, 500).at(1_000), ADMIN_A);
    assert_eq!(
        registry.authorization_cutoff(&NODE.public()),
        Some(Hlc::from_raw(500))
    );
}

#[test]
fn enrolment_targets_lists_only_enrolments_signed_by_the_admin() {
    let mut registry = anchored(&[ADMIN_A, ADMIN_B, ADMIN_C]);
    admit(&mut registry, enrolment(NODE).at(100), ADMIN_A);
    admit(&mut registry, enrolment(OTHER_NODE).at(100), ADMIN_B);
    admit(&mut registry, enrolment(NODE_C).at(100), ADMIN_A);
    admit(&mut registry, acl_grant(NODE_D, "c42").at(100), ADMIN_A);
    let mut expected_a = vec![NODE.public(), NODE_C.public()];
    expected_a.sort();
    assert_eq!(registry.enrolment_targets(&ADMIN_A.public()), expected_a);
    assert_eq!(
        registry.enrolment_targets(&ADMIN_B.public()),
        vec![OTHER_NODE.public()]
    );
    assert!(registry.enrolment_targets(&ADMIN_C.public()).is_empty());
}
