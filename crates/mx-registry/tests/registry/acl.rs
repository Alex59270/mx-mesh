//! Règles ACL propagées dans `_mx` : octrois et retraits à horizon, politique d'écriture
//! *fail-closed* par défaut, convergence et empreinte.

use std::sync::OnceLock;

use super::support::{
    acl_grant, acl_grant_of, acl_grant_payload_of, acl_name, acl_retraction, acl_retraction_of,
    acl_retraction_payload_of, enrolment, public_key, registry, revocation, Draft, Key, ADMIN_A,
    ADMIN_B, NODE, OTHER_NODE, OUTSIDER, WEAK_KEYS,
};
use mx_core::{EntityName, EntityPrefixError, Hlc, NameError, Priority, Value, VerifiedOp};
use mx_crypto::KeyError;
use mx_ports::AccessPolicy;
use mx_registry::{Registry, RegistryError};
use proptest::prelude::*;

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom d'entité valide")
}

fn can_write(registry: &Registry, author: Key, name: &str, hlc: u64) -> bool {
    registry.can_write(&author.public(), &entity(name), Hlc::from_raw(hlc))
}

fn enrolled_granted(target: Key, prefixes: &[&str]) -> Registry {
    let mut registry = registry();
    registry
        .admit(&enrolment(target).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    for prefix in prefixes {
        registry
            .admit(&acl_grant(target, prefix).signed_by(ADMIN_A))
            .expect("octroi valide");
    }
    registry
}

fn retract(registry: &mut Registry, target: Key, prefix: &str, horizon: u64, hlc: u64) {
    registry
        .admit(
            &acl_retraction(target, prefix, horizon)
                .at(hlc)
                .signed_by(ADMIN_A),
        )
        .expect("retrait valide");
}

#[test]
fn access_is_fail_closed_without_a_grant_even_for_an_enrolled_key() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    for name in ["/t1/c42/obs/track/1", "/t1/c42/state/track/1"] {
        for hlc in [0, 1, 1_000, u64::MAX] {
            assert!(!can_write(&registry, NODE, name, hlc), "{name} à {hlc}");
        }
    }
    assert!(!can_write(
        &registry,
        OUTSIDER,
        "/t1/c42/obs/track/1",
        1_000
    ));
    assert!(!registry.can_write(
        &NODE.public(),
        &entity("/t1/c42/state/track/1"),
        Hlc::from_raw(1_000)
    ));
}

#[test]
fn a_grant_authorizes_only_its_prefix_by_complete_segments() {
    let state = enrolled_granted(NODE, &["c42/state"]);
    assert!(can_write(&state, NODE, "/t1/c42/state/track/a", 1_000));
    for name in [
        "/t1/c42/obs/track/a",
        "/t1/c420/state/track/a",
        "/t1/c4/state/track/a",
        "/t1/c43/state/track/a",
    ] {
        assert!(!can_write(&state, NODE, name, 1_000), "{name}");
    }

    let theatre = enrolled_granted(NODE, &[""]);
    assert!(can_write(&theatre, NODE, "/t1/c42/obs/track/a", 1_000));
    assert!(can_write(&theatre, NODE, "/t1/c7/state/track/a", 1_000));

    let cell = enrolled_granted(NODE, &["c4"]);
    assert!(!can_write(&cell, NODE, "/t1/c42/state/track/a", 1_000));
    assert!(can_write(&cell, NODE, "/t1/c4/state/track/a", 1_000));

    let track = enrolled_granted(NODE, &["c42/state/track"]);
    assert!(can_write(&track, NODE, "/t1/c42/state/track/7f3a", 1_000));
    assert!(!can_write(&track, NODE, "/t1/c42/state/other/7f3a", 1_000));

    let exact = enrolled_granted(NODE, &["c42/state/track/7f3a"]);
    assert!(can_write(&exact, NODE, "/t1/c42/state/track/7f3a", 1_000));
    assert!(!can_write(&exact, NODE, "/t1/c42/state/track/7f3b", 1_000));
}

#[test]
fn access_rejects_another_theatre_reserved_cell_order_and_an_administration_key() {
    let shared = enrolled_granted(NODE, &[""]);
    assert!(!shared.can_write(
        &NODE.public(),
        &entity("/t2/c42/obs/track/a"),
        Hlc::from_raw(1_000)
    ));
    assert!(!shared.can_write(
        &NODE.public(),
        &entity("/t1/_mx/state/key/0123456789abcdef"),
        Hlc::from_raw(1_000)
    ));
    assert!(!shared.can_write(
        &NODE.public(),
        &entity("/t1/c42/order/track/a"),
        Hlc::from_raw(1_000)
    ));
    assert!(!shared.can_write(
        &ADMIN_A.public(),
        &entity("/t1/c42/state/track/a"),
        Hlc::from_raw(1_000)
    ));
    let mut revoked = enrolled_granted(NODE, &[""]);
    revoked
        .admit(&revocation(NODE, 500).at(1_000).signed_by(ADMIN_A))
        .expect("révocation valide");
    assert!(can_write(&revoked, NODE, "/t1/c42/state/track/a", 500));
    assert!(!can_write(&revoked, NODE, "/t1/c42/state/track/a", 501));
}

#[test]
fn a_retraction_cuts_the_grant_after_its_horizon_and_a_zero_horizon_cuts_totally() {
    let mut registry = enrolled_granted(NODE, &["c42/state"]);
    retract(&mut registry, NODE, "c42/state", 500, 1_000);
    assert!(can_write(&registry, NODE, "/t1/c42/state/track/a", 0));
    assert!(can_write(&registry, NODE, "/t1/c42/state/track/a", 500));
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 1_000));

    let mut total = enrolled_granted(NODE, &["c42/state"]);
    retract(&mut total, NODE, "c42/state", 0, 2_000);
    assert!(!can_write(&total, NODE, "/t1/c42/state/track/a", 0));
    assert!(!can_write(&total, NODE, "/t1/c42/state/track/a", 1));
}

#[test]
fn several_retractions_of_the_same_couple_keep_the_smallest_horizon() {
    let mut registry = enrolled_granted(NODE, &["c42/state"]);
    retract(&mut registry, NODE, "c42/state", 900, 1_000);
    assert!(can_write(&registry, NODE, "/t1/c42/state/track/a", 600));
    retract(&mut registry, NODE, "c42/state", 500, 1_001);
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
    retract(&mut registry, NODE, "c42/state", 700, 1_002);
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
    assert!(can_write(&registry, NODE, "/t1/c42/state/track/a", 500));
}

#[test]
fn a_retraction_of_one_couple_does_not_cut_another_prefix_still_granted() {
    let mut registry = enrolled_granted(NODE, &["c42/state", "c7"]);
    retract(&mut registry, NODE, "c42/state", 500, 1_000);
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
    assert!(can_write(&registry, NODE, "/t1/c7/obs/track/a", 1_000));

    let mut other = enrolled_granted(NODE, &["", "c42/state"]);
    retract(&mut other, NODE, "c42/state", 500, 1_000);
    assert!(can_write(&other, NODE, "/t1/c42/state/track/a", 501));
}

#[test]
fn a_grant_by_an_administration_key_revoked_at_or_after_its_hlc_does_not_count() {
    let mut reg = registry();
    reg.admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    reg.admit(&revocation(ADMIN_B, 1_000).signed_by(ADMIN_A))
        .expect("révocation de B");
    reg.admit(&acl_grant(NODE, "c42").at(1_000).signed_by(ADMIN_B))
        .expect("octroi à l'horizon");
    reg.admit(&acl_grant(NODE, "c7").at(1_001).signed_by(ADMIN_B))
        .expect("octroi au-delà de l'horizon");
    assert!(can_write(&reg, NODE, "/t1/c42/obs/track/a", 1_000));
    assert!(!can_write(&reg, NODE, "/t1/c7/obs/track/a", 1_000));

    let mut cut = registry();
    cut.admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    cut.admit(&revocation(ADMIN_B, 0).signed_by(ADMIN_A))
        .expect("coupure de B");
    cut.admit(&acl_grant(NODE, "c42").at(0).signed_by(ADMIN_B))
        .expect("octroi par B");
    assert!(!can_write(&cut, NODE, "/t1/c42/obs/track/a", 0));
}

#[test]
fn a_retraction_by_an_administration_key_revoked_after_it_does_not_cut() {
    let mut valid = enrolled_granted(NODE, &["c42/state"]);
    valid
        .admit(
            &acl_retraction(NODE, "c42/state", 500)
                .at(1_000)
                .signed_by(ADMIN_B),
        )
        .expect("retrait à l'horizon");
    valid
        .admit(&revocation(ADMIN_B, 1_000).signed_by(ADMIN_A))
        .expect("révocation de B");
    assert!(!can_write(&valid, NODE, "/t1/c42/state/track/a", 501));

    let mut invalid = enrolled_granted(NODE, &["c42/state"]);
    invalid
        .admit(
            &acl_retraction(NODE, "c42/state", 500)
                .at(1_001)
                .signed_by(ADMIN_B),
        )
        .expect("retrait au-delà de l'horizon");
    invalid
        .admit(&revocation(ADMIN_B, 1_000).signed_by(ADMIN_A))
        .expect("révocation de B");
    assert!(can_write(&invalid, NODE, "/t1/c42/state/track/a", 501));
}

fn refused(draft: Draft, author: Key, expected: RegistryError) {
    let mut registry = registry();
    let before = registry.clone();
    assert_eq!(registry.admit(&draft.signed_by(author)), Err(expected));
    assert_eq!(registry, before);
}

#[test]
fn a_weak_target_key_is_refused_for_a_grant_and_a_retraction() {
    for weak in WEAK_KEYS {
        let key = public_key(weak);
        refused(
            acl_grant_of(&key, "c42"),
            ADMIN_A,
            RegistryError::Key(KeyError::Weak(key)),
        );
        refused(
            acl_retraction_of(&key, "c42", 500),
            ADMIN_A,
            RegistryError::Key(KeyError::Weak(key)),
        );
    }
}

#[test]
fn an_administration_key_target_is_refused_for_a_grant_and_a_retraction() {
    for admin in [ADMIN_A, ADMIN_B] {
        assert_eq!(
            registry().admit(&acl_grant(admin, "c42").signed_by(ADMIN_A)),
            Err(RegistryError::AdministrationKey(admin.public()))
        );
        assert_eq!(
            registry().admit(&acl_retraction(admin, "c42", 500).signed_by(ADMIN_A)),
            Err(RegistryError::AdministrationKey(admin.public()))
        );
    }
}

fn prefix_error(prefix: &str) -> EntityPrefixError {
    let draft = Draft {
        payload: acl_grant_payload_of(&NODE.public(), prefix),
        ..acl_grant(NODE, "c42")
    };
    let mut registry = registry();
    let before = registry.clone();
    let error = registry
        .admit(&draft.signed_by(ADMIN_A))
        .expect_err("préfixe refusé");
    assert_eq!(registry, before);
    let RegistryError::InvalidPrefix(reason) = error else {
        panic!("préfixe invalide attendu pour {prefix:?}, obtenu {error:?}");
    };
    reason
}

#[test]
fn invalid_prefixes_are_refused() {
    assert_eq!(prefix_error("_mx"), EntityPrefixError::ReservedCell);
    assert_eq!(prefix_error("_mx/state"), EntityPrefixError::ReservedCell);
    assert_eq!(prefix_error("c42/order"), EntityPrefixError::OrderClass);
    assert_eq!(prefix_error("c42/unknown"), EntityPrefixError::UnknownClass);
    assert_eq!(
        prefix_error("c4*"),
        EntityPrefixError::Wildcard {
            index: 0,
            character: '*'
        }
    );
    assert_eq!(
        prefix_error("c4?"),
        EntityPrefixError::Wildcard {
            index: 0,
            character: '?'
        }
    );
    assert_eq!(
        prefix_error("c4$"),
        EntityPrefixError::Wildcard {
            index: 0,
            character: '$'
        }
    );
    assert_eq!(
        prefix_error("c4#"),
        EntityPrefixError::Wildcard {
            index: 0,
            character: '#'
        }
    );
    assert_eq!(
        prefix_error("c42//state"),
        EntityPrefixError::EmptySegment { index: 1 }
    );
    assert_eq!(
        prefix_error("c42/"),
        EntityPrefixError::EmptySegment { index: 1 }
    );
    assert_eq!(
        prefix_error("/c42"),
        EntityPrefixError::EmptySegment { index: 0 }
    );
    assert_eq!(
        prefix_error("C42"),
        EntityPrefixError::InvalidCharacter {
            index: 0,
            character: 'C'
        }
    );
    assert_eq!(
        prefix_error(&"a".repeat(65)),
        EntityPrefixError::SegmentLength { index: 0, len: 65 }
    );
    assert_eq!(
        prefix_error("a/b/c/d/e"),
        EntityPrefixError::TooManySegments { count: 5 }
    );
    let long = "aaaaaaaaaa/state/aaaaaaaaaa/aaaaaaaaaa";
    assert_eq!(
        prefix_error(long),
        EntityPrefixError::TooLong { len: long.len() }
    );

    let draft = Draft {
        payload: acl_retraction_payload_of(&NODE.public(), "_mx", 500),
        ..acl_retraction(NODE, "c42", 500)
    };
    assert_eq!(
        registry().admit(&draft.signed_by(ADMIN_A)),
        Err(RegistryError::InvalidPrefix(
            EntityPrefixError::ReservedCell
        ))
    );
}

#[test]
fn a_prefix_that_is_not_a_text_string_or_a_missing_field_is_refused() {
    let key = NODE.public();
    let payloads = [
        {
            let mut content = mx_core::Map::new();
            content.insert(Value::Unsigned(0), Value::Unsigned(2));
            content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
            Value::Map(content).encode().expect("encodable")
        },
        {
            let mut content = mx_core::Map::new();
            content.insert(Value::Unsigned(0), Value::Unsigned(2));
            content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
            content.insert(Value::Unsigned(3), Value::Bytes(b"c42".to_vec()));
            Value::Map(content).encode().expect("encodable")
        },
        {
            let mut content = mx_core::Map::new();
            content.insert(Value::Unsigned(0), Value::Unsigned(3));
            content.insert(Value::Unsigned(1), Value::Unsigned(500));
            content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
            Value::Map(content).encode().expect("encodable")
        },
    ];
    for payload in payloads {
        let draft = Draft {
            payload,
            ..acl_grant(NODE, "c42")
        };
        let mut registry = registry();
        let before = registry.clone();
        let error = registry
            .admit(&draft.signed_by(ADMIN_A))
            .expect_err("refusé");
        assert!(
            matches!(error, RegistryError::UnknownContent(_)),
            "erreur obtenue : {error:?}"
        );
        assert_eq!(registry, before);
    }
}

#[test]
fn an_acl_content_is_refused_on_a_key_entity_and_a_key_content_on_an_acl_entity() {
    for (name, payload) in [
        (
            acl_name("t1", &NODE.public()),
            super::support::enrol_payload(&NODE.public()),
        ),
        (
            super::support::name("t1", &NODE.public()),
            acl_grant_payload_of(&NODE.public(), "c42"),
        ),
    ] {
        let draft = Draft {
            name,
            payload,
            ..acl_grant(NODE, "c42")
        };
        let mut registry = registry();
        let before = registry.clone();
        let error = registry
            .admit(&draft.signed_by(ADMIN_A))
            .expect_err("refusé");
        assert!(
            matches!(error, RegistryError::UnknownContent(_)),
            "erreur obtenue : {error:?}"
        );
        assert_eq!(registry, before);
    }
}

#[test]
fn unknown_fields_and_non_canonical_cbor_of_an_acl_content_are_refused() {
    let key = NODE.public();
    let grant_extra = {
        let mut content = mx_core::Map::new();
        content.insert(Value::Unsigned(0), Value::Unsigned(2));
        content.insert(Value::Unsigned(1), Value::Unsigned(0));
        content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
        content.insert(Value::Unsigned(3), Value::Text("c42".to_owned()));
        Value::Map(content).encode().expect("encodable")
    };
    let grant_unknown_code = {
        let mut content = mx_core::Map::new();
        content.insert(Value::Unsigned(0), Value::Unsigned(4));
        content.insert(Value::Unsigned(2), Value::Bytes(key.0.to_vec()));
        content.insert(Value::Unsigned(3), Value::Text("c42".to_owned()));
        Value::Map(content).encode().expect("encodable")
    };
    for payload in [grant_extra, grant_unknown_code] {
        let draft = Draft {
            payload,
            ..acl_grant(NODE, "c42")
        };
        let mut registry = registry();
        let before = registry.clone();
        let error = registry
            .admit(&draft.signed_by(ADMIN_A))
            .expect_err("refusé");
        assert!(matches!(error, RegistryError::UnknownContent(_)));
        assert_eq!(registry, before);
    }

    let mut non_canonical = vec![0xa3, 0x03, 0x63, b'c', b'4', b'2'];
    non_canonical.extend_from_slice(&[0x00, 0x02, 0x02, 0x58, 0x20]);
    non_canonical.extend_from_slice(&key.0);
    for payload in [
        non_canonical,
        vec![0xa3, 0x18, 0x00, 0x02, 0x02, 0x00],
        [
            &[0xa3, 0x00, 0x02, 0x02, 0x58, 0x20][..],
            &key.0,
            &[0x03, 0x63, b'c', b'4', b'2', 0x00],
        ]
        .concat(),
    ] {
        let draft = Draft {
            payload,
            ..acl_grant(NODE, "c42")
        };
        let mut registry = registry();
        let before = registry.clone();
        let error = registry
            .admit(&draft.signed_by(ADMIN_A))
            .expect_err("refusé");
        assert!(
            matches!(error, RegistryError::InvalidContent(_)),
            "erreur obtenue : {error:?}"
        );
        assert_eq!(registry, before);
    }
}

#[test]
fn a_mismatched_fingerprint_is_refused_for_a_grant_and_a_retraction() {
    let named = acl_name("t1", &NODE.public());
    for draft in [
        Draft {
            name: named.clone(),
            ..acl_grant(OTHER_NODE, "c42")
        },
        Draft {
            name: named.clone(),
            ..acl_retraction(OTHER_NODE, "c42", 500)
        },
    ] {
        refused(
            draft,
            ADMIN_A,
            RegistryError::KeyMismatch {
                name: named.parse().expect("nom conforme"),
                key: OTHER_NODE.public(),
            },
        );
    }
}

#[test]
fn a_malformed_acl_name_is_refused() {
    let hex = super::support::fingerprint_hex(&NODE.public());
    let names = [
        format!("/t1/c42/state/acl/{hex}"),
        format!("/t1/_mx/state/node/{hex}"),
        format!("/t1/_mx/state/acl/{}", &hex[..15]),
        format!("/t1/_mx/state/acl/{hex}0"),
        format!("/t1/_mx/state/acl/{}g", &hex[..15]),
    ];
    for text in names {
        let expected = RegistryError::MalformedName(text.parse().expect("nom conforme"));
        refused(
            Draft {
                name: text,
                ..acl_grant(NODE, "c42")
            },
            ADMIN_A,
            expected,
        );
    }
}

#[test]
fn an_acl_operation_of_another_theatre_class_priority_or_author_is_refused() {
    refused(
        Draft {
            name: acl_name("t2", &NODE.public()),
            ..acl_grant(NODE, "c42")
        },
        ADMIN_A,
        RegistryError::ForeignTheatre {
            expected: "t1".to_owned(),
            found: "t2".to_owned(),
        },
    );
    refused(
        Draft {
            name: format!(
                "/t1/_mx/obs/acl/{}",
                super::support::fingerprint_hex(&NODE.public())
            ),
            ..acl_grant(NODE, "c42")
        },
        ADMIN_A,
        RegistryError::WrongClass(mx_core::DataClass::Obs),
    );
    for priority in [Priority::Routine, Priority::Immediate] {
        refused(
            Draft {
                priority,
                ..acl_grant(NODE, "c42")
            },
            ADMIN_A,
            RegistryError::WrongPriority(priority),
        );
    }
    for author in [OUTSIDER, NODE] {
        refused(
            acl_grant(NODE, "c42"),
            author,
            RegistryError::AuthorOutsideAnchor(author.public()),
        );
    }
}

#[test]
fn acl_entity_names_are_limited_to_the_theatre_and_stay_within_40_bytes() {
    let target = NODE.public();
    assert_eq!(
        mx_registry::acl_entity_name("abcdefgh", &target)
            .expect("nom de 40 o")
            .as_str()
            .len(),
        40
    );
    assert!(matches!(
        mx_registry::acl_entity_name("abcdefghi", &target),
        Err(RegistryError::TheatreTooLong { max: 8, found: 9 })
    ));
    assert!(matches!(
        mx_registry::acl_entity_name("BAD", &target),
        Err(RegistryError::InvalidTheatre(NameError::InvalidCharacter {
            index: 0,
            character: 'B'
        }))
    ));
}

#[test]
fn acl_constructors_roundtrip_through_validate_and_apply() {
    let prefix = "c42/state".parse().expect("préfixe");
    let (grant_name, grant_payload) =
        mx_registry::acl_grant("t1", &NODE.public(), &prefix).expect("octroi");
    assert_eq!(
        grant_name,
        mx_registry::acl_entity_name("t1", &NODE.public()).expect("nom")
    );
    assert_eq!(
        grant_payload,
        mx_registry::acl_grant_payload(&NODE.public(), &prefix).expect("contenu")
    );
    let (retraction_name, retraction_payload) =
        mx_registry::acl_retraction("t1", &NODE.public(), &prefix, Hlc::from_raw(500))
            .expect("retrait");
    assert_eq!(retraction_name, grant_name);
    assert_eq!(
        retraction_payload,
        mx_registry::acl_retraction_payload(&NODE.public(), &prefix, Hlc::from_raw(500))
            .expect("contenu")
    );

    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    let grant_op = Draft {
        name: grant_name.as_str().to_owned(),
        payload: grant_payload,
        ..acl_grant(NODE, "c42")
    }
    .signed_by(ADMIN_A);
    let retraction_op = Draft {
        name: retraction_name.as_str().to_owned(),
        payload: retraction_payload,
        ..acl_retraction(NODE, "c42", 500)
    }
    .signed_by(ADMIN_A);
    registry.admit(&grant_op).expect("octroi admis");
    assert!(can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
    registry.admit(&retraction_op).expect("retrait admis");
    assert!(!can_write(&registry, NODE, "/t1/c42/state/track/a", 501));
}

#[test]
fn apply_signals_an_acl_retraction_horizon_appearing_or_lowering() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement");
    let grant = registry
        .validate(&acl_grant(NODE, "c42").signed_by(ADMIN_A))
        .expect("octroi valide");
    let grant_change = registry.apply(grant);
    assert!(!grant_change.is_empty());
    assert!(grant_change.acl_targets.contains(&NODE.public()));
    assert!(grant_change.keys.is_empty());

    let first = registry
        .validate(
            &acl_retraction(NODE, "c42", 500)
                .at(1_000)
                .signed_by(ADMIN_A),
        )
        .expect("retrait valide");
    let first_change = registry.apply(first);
    assert!(first_change.acl_targets.contains(&NODE.public()));
    assert!(first_change.keys.is_empty());
    let replay = registry
        .validate(
            &acl_retraction(NODE, "c42", 500)
                .at(1_000)
                .signed_by(ADMIN_A),
        )
        .expect("rejeu valide");
    assert!(registry.apply(replay).is_empty());
    let higher = registry
        .validate(
            &acl_retraction(NODE, "c42", 700)
                .at(1_001)
                .signed_by(ADMIN_A),
        )
        .expect("retrait plus haut");
    assert!(registry.apply(higher).is_empty());
    let lower = registry
        .validate(
            &acl_retraction(NODE, "c42", 300)
                .at(1_002)
                .signed_by(ADMIN_A),
        )
        .expect("retrait plus bas");
    let lower_change = registry.apply(lower);
    assert!(lower_change.acl_targets.contains(&NODE.public()));
    let key_revocation = registry
        .validate(&revocation(NODE, 100).at(1_003).signed_by(ADMIN_A))
        .expect("révocation valide");
    let key_change = registry.apply(key_revocation);
    assert!(key_change.keys.contains(&NODE.public()));
}

fn built(ops: &[VerifiedOp]) -> Registry {
    let mut registry = registry();
    for op in ops {
        let _ = registry.admit(op);
    }
    registry
}

fn merged(mut left: Registry, right: &Registry) -> Registry {
    left.merge(right).expect("même théâtre et même ancre");
    left
}

fn acl_answers(registry: &Registry) -> Vec<bool> {
    let mut answers = Vec::new();
    for key in [NODE, OTHER_NODE, OUTSIDER] {
        for name in [
            "/t1/c42/obs/track/a",
            "/t1/c42/state/track/a",
            "/t1/c7/obs/track/a",
            "/t1/c42/state/track/other",
        ] {
            for hlc in [0, 1, 4, 5, 6, 10, 11, 20, 21, 500, 1_000, u64::MAX] {
                answers.push(registry.can_write(&key.public(), &entity(name), Hlc::from_raw(hlc)));
            }
        }
    }
    answers
}

const ACL_HLCS: [u64; 4] = [0, 5, 10, 20];
const ACL_PREFIXES: [&str; 4] = ["", "c42", "c42/state", "c7"];

fn acl_pool() -> &'static [VerifiedOp] {
    static POOL: OnceLock<Vec<VerifiedOp>> = OnceLock::new();
    POOL.get_or_init(|| {
        let mut ops = Vec::new();
        for author in [ADMIN_A, ADMIN_B] {
            for target in [NODE, OTHER_NODE, ADMIN_A, ADMIN_B] {
                for horizon in ACL_HLCS {
                    ops.push(revocation(target, horizon).signed_by(author));
                }
            }
            for target in [NODE, OTHER_NODE] {
                ops.push(enrolment(target).at(1).signed_by(author));
                for prefix in ACL_PREFIXES {
                    for hlc in ACL_HLCS {
                        ops.push(acl_grant(target, prefix).at(hlc).signed_by(author));
                        ops.push(
                            acl_retraction(target, prefix, hlc)
                                .at(1_000)
                                .signed_by(author),
                        );
                    }
                }
            }
        }
        ops
    })
}

fn acl_picked() -> impl Strategy<Value = Vec<VerifiedOp>> {
    proptest::sample::subsequence(acl_pool().to_vec(), 0..=10)
}

fn acl_two_orders() -> impl Strategy<Value = (Vec<VerifiedOp>, Vec<VerifiedOp>)> {
    acl_picked().prop_flat_map(|ops| (Just(ops.clone()), Just(ops).prop_shuffle()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn acl_state_merges_commutatively_associatively_and_idempotently(
        a in acl_picked(),
        b in acl_picked(),
        c in acl_picked(),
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
        let all: Vec<VerifiedOp> = a.iter().chain(&b).chain(&c).cloned().collect();
        let union = built(&all);
        prop_assert_eq!(acl_answers(&union), acl_answers(&merged(ab, &rc)));
        prop_assert_eq!(union.fingerprint(), merged(merged(ra.clone(), &rb), &rc).fingerprint());
        prop_assert_eq!(union, merged(merged(ra.clone(), &rb), &rc));
    }

    #[test]
    fn acl_answers_converge_whatever_the_reception_order((ops, shuffled) in acl_two_orders()) {
        let forward = built(&ops);
        let backward = built(&shuffled);
        prop_assert_eq!(acl_answers(&forward), acl_answers(&backward));
        prop_assert_eq!(&forward, &backward);
    }
}

#[test]
fn the_fingerprint_covers_every_acl_difference() {
    let mut base = registry();
    for key in [NODE, OTHER_NODE] {
        base.admit(&enrolment(key).signed_by(ADMIN_A))
            .expect("enrôlement valide");
    }
    let grant = |prefix: &str, author: Key, hlc: u64| {
        let mut registry = base.clone();
        registry
            .admit(&acl_grant(NODE, prefix).at(hlc).signed_by(author))
            .expect("octroi valide");
        registry
    };
    let retraction = |prefix: &str, horizon: u64, author: Key, hlc: u64| {
        let mut registry = grant(prefix, ADMIN_A, 1_000);
        registry
            .admit(
                &acl_retraction(NODE, prefix, horizon)
                    .at(hlc)
                    .signed_by(author),
            )
            .expect("retrait valide");
        registry
    };
    let grant_other = || {
        let mut registry = base.clone();
        registry
            .admit(&acl_grant(OTHER_NODE, "c42").signed_by(ADMIN_A))
            .expect("octroi valide");
        registry
    };
    let fingerprints = vec![
        base.fingerprint(),
        grant("c42", ADMIN_A, 1_000).fingerprint(),
        grant_other().fingerprint(),
        grant("c7", ADMIN_A, 1_000).fingerprint(),
        grant("c42", ADMIN_B, 1_000).fingerprint(),
        grant("c42", ADMIN_A, 2_000).fingerprint(),
        retraction("c42", 500, ADMIN_A, 1_001).fingerprint(),
        retraction("c42", 600, ADMIN_A, 1_001).fingerprint(),
        retraction("c7", 500, ADMIN_A, 1_001).fingerprint(),
        retraction("c42", 500, ADMIN_B, 1_001).fingerprint(),
        retraction("c42", 500, ADMIN_A, 1_002).fingerprint(),
    ];
    for (index, first) in fingerprints.iter().enumerate() {
        for second in fingerprints.iter().skip(index + 1) {
            assert_ne!(first, second, "{index} et un autre vecteur d'ACL");
        }
    }
}

#[test]
fn affected_by_revocation_lists_targets_of_enrolments_grants_and_retractions_signed_by_the_admin() {
    let mut registry = registry();
    registry
        .admit(&enrolment(OUTSIDER).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    registry
        .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_B))
        .expect("enrôlement valide");
    registry
        .admit(&acl_grant(OTHER_NODE, "c7").signed_by(ADMIN_B))
        .expect("octroi valide");
    registry
        .admit(&acl_retraction(OTHER_NODE, "c7", 500).signed_by(ADMIN_A))
        .expect("retrait valide");
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_B))
        .expect("enrôlement valide");
    registry
        .admit(&acl_grant(NODE, "c42").signed_by(ADMIN_A))
        .expect("octroi valide");

    assert_eq!(
        registry.affected_by_revocation(&ADMIN_A.public()),
        vec![OTHER_NODE.public(), OUTSIDER.public(), NODE.public()]
    );
    assert_eq!(
        registry.affected_by_revocation(&ADMIN_B.public()),
        vec![OTHER_NODE.public(), NODE.public()]
    );
    assert!(registry
        .affected_by_revocation(&mx_core::PublicKey([0; 32]))
        .is_empty());
}
