use super::support::{
    enrol_payload, enrolment, enrolment_of, fingerprint_hex, name, public_key, registry,
    revocation_of, Draft, Key, ADMIN_A, ADMIN_B, NODE, OTHER_NODE, OUTSIDER, WEAK_KEYS,
};
use mx_core::{DataClass, Hlc, NameError, Priority, PublicKey, Value};
use mx_crypto::KeyError;
use mx_registry::{Registry, RegistryError};

/// La violation est refusée avec cette erreur, et le registre reste tel qu'il était.
#[track_caller]
fn refused(draft: Draft, author: Key, expected: RegistryError) {
    let mut registry = registry();
    registry
        .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    let before = registry.clone();
    assert_eq!(registry.admit(&draft.signed_by(author)), Err(expected));
    assert_eq!(registry, before);
    assert!(!registry.is_authorized(&NODE.public(), Hlc::from_raw(1_000)));
}

fn with_payload(payload: &[u8]) -> Draft {
    Draft {
        payload: payload.to_vec(),
        ..enrolment(NODE)
    }
}

fn with_name(name: String) -> Draft {
    Draft {
        name,
        ..enrolment(NODE)
    }
}

#[test]
fn a_theatre_that_is_not_a_name_segment_is_refused_at_construction() {
    for theatre in ["", "T1", "a/b", "a b"] {
        assert!(
            matches!(
                Registry::new(theatre, [ADMIN_A.public()]),
                Err(RegistryError::InvalidTheatre(_))
            ),
            "théâtre {theatre:?}"
        );
    }
}

#[test]
fn a_theatre_of_more_than_eight_bytes_is_refused_and_a_registry_name_stays_within_40() {
    assert_eq!(
        Registry::new("abcdefghi", [ADMIN_A.public()]).unwrap_err(),
        RegistryError::TheatreTooLong { max: 8, found: 9 }
    );
    for found in [64, 65, 1_000] {
        assert_eq!(
            Registry::new(&"a".repeat(found), [ADMIN_A.public()]).unwrap_err(),
            RegistryError::TheatreTooLong { max: 8, found }
        );
    }
}

#[test]
fn a_registry_operation_of_a_theatre_of_eight_bytes_is_admitted_with_a_name_of_40_bytes() {
    let theatre = "abcdefgh";
    let mut registry = Registry::new(theatre, [ADMIN_A.public()]).expect("8 octets");
    let draft = Draft {
        name: name(theatre, &NODE.public()),
        ..enrolment(NODE)
    };
    assert_eq!(draft.name.len(), 40);
    registry
        .admit(&draft.signed_by(ADMIN_A))
        .expect("enrôlement valide");
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(0)));
}

#[test]
fn the_error_of_an_invalid_theatre_names_the_grammar_violation() {
    assert_eq!(
        Registry::new("T1", [ADMIN_A.public()]).unwrap_err(),
        RegistryError::InvalidTheatre(NameError::InvalidCharacter {
            index: 0,
            character: 'T'
        })
    );
}

#[test]
fn a_name_of_another_theatre_is_refused() {
    refused(
        with_name(name("t2", &NODE.public())),
        ADMIN_A,
        RegistryError::ForeignTheatre {
            expected: "t1".to_owned(),
            found: "t2".to_owned(),
        },
    );
}

#[test]
fn a_name_that_is_not_a_key_entity_of_the_reserved_cell_is_refused() {
    let hex = fingerprint_hex(&NODE.public());
    let names = [
        format!("/t1/c42/state/key/{hex}"),
        format!("/t1/_mx/state/node/{hex}"),
        format!("/t1/_mx/state/key/{}", &hex[..15]),
        format!("/t1/_mx/state/key/{hex}0"),
        format!("/t1/_mx/state/key/{}g", &hex[..15]),
        format!("/t1/_mx/state/key/{}-", &hex[..15]),
    ];
    for text in names {
        let expected = RegistryError::MalformedName(text.parse().expect("nom conforme"));
        refused(with_name(text), ADMIN_A, expected);
    }
}

#[test]
fn a_registry_operation_of_another_class_is_refused() {
    for (class, code) in [(DataClass::Obs, "obs"), (DataClass::Order, "order")] {
        refused(
            with_name(format!(
                "/t1/_mx/{code}/key/{}",
                fingerprint_hex(&NODE.public())
            )),
            ADMIN_A,
            RegistryError::WrongClass(class),
        );
    }
}

#[test]
fn a_registry_operation_below_flash_priority_is_refused() {
    for priority in [Priority::Routine, Priority::Immediate] {
        refused(
            Draft {
                priority,
                ..enrolment(NODE)
            },
            ADMIN_A,
            RegistryError::WrongPriority(priority),
        );
    }
}

#[test]
fn an_author_outside_the_anchor_is_refused() {
    for author in [OUTSIDER, OTHER_NODE] {
        refused(
            enrolment(NODE),
            author,
            RegistryError::AuthorOutsideAnchor(author.public()),
        );
    }
}

#[test]
fn a_content_that_is_neither_the_enrolment_nor_the_revocation_map_is_refused() {
    let contents: [&[u8]; 12] = [
        &[],
        &[0x00],
        &[0xa0],
        &[0xa1, 0x00, 0x01],
        &[0xa1, 0x01, 0x00],
        &[0xa1, 0x00, 0xf6],
        &[0xa2, 0x00, 0x00, 0x01, 0x00],
        &[0xa2, 0x00, 0x00, 0x01, 0x05],
        &[0xa2, 0x00, 0x01, 0x01, 0xf6],
        &[0xa2, 0x00, 0x01, 0x01, 0x20],
        &[0xa3, 0x00, 0x01, 0x01, 0x05, 0x02, 0x00],
        &[0xa2, 0x00, 0x01, 0x02, 0x05],
    ];
    for content in contents {
        let refusal = refused_content(content);
        assert!(
            matches!(
                refusal,
                RegistryError::InvalidContent(_) | RegistryError::UnknownContent(_)
            ),
            "contenu {content:02x?} : {refusal:?}"
        );
    }
}

/// Le contenu est refusé et le registre reste inchangé ; rend l'erreur.
fn refused_content(content: &[u8]) -> RegistryError {
    let mut registry = registry();
    let before = registry.clone();
    let error = registry
        .admit(&with_payload(content).signed_by(ADMIN_A))
        .expect_err("contenu refusé");
    assert_eq!(registry, before);
    error
}

fn single_entry(key: u64, value: u64) -> Value {
    Value::Map(
        [(Value::Unsigned(key), Value::Unsigned(value))]
            .into_iter()
            .collect(),
    )
}

#[test]
fn undecodable_content_and_unknown_content_are_told_apart() {
    assert!(matches!(
        refused_content(&[]),
        RegistryError::InvalidContent(_)
    ));
    assert!(matches!(
        refused_content(&[0xa1, 0x18, 0x00, 0x00]),
        RegistryError::InvalidContent(_)
    ));
    assert_eq!(
        refused_content(&[0xa1, 0x01, 0x00]),
        RegistryError::UnknownContent(single_entry(1, 0))
    );
    assert_eq!(
        refused_content(&[0xa1, 0x00, 0x01]),
        RegistryError::UnknownContent(single_entry(0, 1))
    );
    assert_eq!(
        refused_content(&[0x00]),
        RegistryError::UnknownContent(Value::Unsigned(0))
    );
}

#[test]
fn a_weak_target_key_is_refused() {
    for weak in WEAK_KEYS {
        refused(
            enrolment_of(&public_key(weak)),
            ADMIN_A,
            RegistryError::Key(KeyError::Weak(public_key(weak))),
        );
    }
}

#[test]
fn a_target_key_that_is_not_a_curve_point_is_refused() {
    let mut bytes = [0; 32];
    bytes[0] = 2;
    refused(
        enrolment_of(&PublicKey(bytes)),
        ADMIN_A,
        RegistryError::Key(KeyError::Invalid(PublicKey(bytes))),
    );
}

#[test]
fn enrolling_an_administration_key_is_refused() {
    refused(
        enrolment(ADMIN_B),
        ADMIN_A,
        RegistryError::AdministrationKey(ADMIN_B.public()),
    );
    refused(
        enrolment(ADMIN_A),
        ADMIN_A,
        RegistryError::AdministrationKey(ADMIN_A.public()),
    );
}

#[test]
fn an_administration_key_is_never_authorized() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    for admin in [ADMIN_A, ADMIN_B] {
        assert!(!registry.is_authorized(&admin.public(), Hlc::from_raw(1_000)));
    }
}

#[test]
fn parents_are_ignored() {
    let mut registry = registry();
    let draft = Draft {
        parents: vec![mx_core::OpId([0x33; 32])],
        ..enrolment(NODE)
    };
    registry
        .admit(&draft.signed_by(ADMIN_B))
        .expect("parents ignorés");
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(0)));
}

#[test]
fn admitting_the_same_operation_twice_changes_nothing() {
    let mut registry = registry();
    let op = enrolment(NODE).signed_by(ADMIN_A);
    registry.admit(&op).expect("enrôlement valide");
    let once = registry.clone();
    registry.admit(&op).expect("enrôlement valide");
    assert_eq!(registry, once);
}

#[test]
fn a_key_whose_fingerprint_is_not_the_name_segment_is_refused() {
    let named = name("t1", &NODE.public());
    let mismatched = [
        Draft {
            name: named.clone(),
            ..enrolment(OTHER_NODE)
        },
        Draft {
            name: named.clone(),
            ..revocation_of(&OTHER_NODE.public(), 5)
        },
    ];
    for draft in mismatched {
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
fn a_content_with_an_unknown_key_or_value_is_refused() {
    let key = NODE.public();
    let long = [&[0x58, 0x21][..], &[0x11; 33]].concat();
    let short = [&[0x58, 0x1f][..], &[0x11; 31]].concat();
    let enrol = |entry: &[u8]| [&[0xa2, 0x00, 0x00][..], entry].concat();
    let cases: [Vec<u8>; 9] = [
        vec![0xa1, 0x00, 0x00],
        enrol(&[0x02, 0x00]),
        enrol(&[0x02, 0x60]),
        enrol(&[&[0x02][..], &short].concat()),
        enrol(&[&[0x02][..], &long].concat()),
        enrol(&[0x03, 0x60]),
        [
            &[0xa3, 0x00, 0x00, 0x01, 0x05][..],
            &enrol_payload(&key)[3..],
        ]
        .concat(),
        vec![0xa3, 0x00, 0x01, 0x01, 0x05, 0x03, 0x00],
        [&[0xa2, 0x00, 0x01, 0x02, 0x58, 0x20][..], &key.0].concat(),
    ];
    for content in cases {
        let refusal = refused_content(&content);
        assert!(
            matches!(refusal, RegistryError::UnknownContent(_)),
            "contenu {content:02x?} : {refusal:?}"
        );
    }
}

proptest::proptest! {
    #[test]
    fn a_key_and_a_name_that_disagree_are_refused_whatever_the_operation(
        named in proptest::array::uniform32(proptest::prelude::any::<u8>()),
        carried in proptest::array::uniform32(proptest::prelude::any::<u8>()),
        horizon in proptest::prelude::any::<u64>(),
        revoke in proptest::prelude::any::<bool>(),
    ) {
        let (named, carried) = (PublicKey(named), PublicKey(carried));
        proptest::prop_assume!(mx_crypto::key_fingerprint(&named) != mx_crypto::key_fingerprint(&carried));
        let name = name("t1", &named);
        let draft = if revoke {
            Draft { name: name.clone(), ..revocation_of(&carried, horizon) }
        } else {
            Draft { name: name.clone(), ..enrolment_of(&carried) }
        };
        let mut registry = registry();
        let before = registry.clone();
        proptest::prop_assert_eq!(
            registry.admit(&draft.signed_by(ADMIN_A)),
            Err(RegistryError::KeyMismatch { name: name.parse().expect("nom conforme"), key: carried })
        );
        proptest::prop_assert_eq!(registry, before);
    }
}

#[test]
fn only_the_anchor_keys_are_anchor_keys() {
    let mut registry = registry();
    registry
        .admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    assert!(registry.is_anchor(&ADMIN_A.public()));
    assert!(registry.is_anchor(&ADMIN_B.public()));
    assert!(!registry.is_anchor(&NODE.public()));
    assert!(!registry.is_anchor(&OUTSIDER.public()));
}

#[test]
fn validate_then_apply_matches_admit_without_mutating_before_apply() {
    let enrol_op = enrolment(NODE).signed_by(ADMIN_A);
    let revoke_op = revocation_of(&NODE.public(), 5_000).signed_by(ADMIN_A);
    let invalid_op = enrolment(NODE).signed_by(OUTSIDER);

    let mut via_admit = registry();
    via_admit.admit(&enrol_op).expect("enrôlement");
    via_admit.admit(&revoke_op).expect("révocation");

    let mut via_validate = registry();
    assert_eq!(
        via_validate.validate(&invalid_op),
        Err(RegistryError::AuthorOutsideAnchor(OUTSIDER.public()))
    );
    let enrol_update = via_validate.validate(&enrol_op).expect("enrôlement valide");
    assert!(!via_validate.knows_author(&NODE.public()));
    via_validate.apply(enrol_update);
    assert!(via_validate.is_authorized(&NODE.public(), Hlc::from_raw(6_000)));

    let revoke_update = via_validate
        .validate(&revoke_op)
        .expect("révocation valide");
    assert!(via_validate.is_authorized(&NODE.public(), Hlc::from_raw(6_000)));
    via_validate.apply(revoke_update);
    assert!(!via_validate.is_authorized(&NODE.public(), Hlc::from_raw(6_000)));

    assert_eq!(via_validate, via_admit);
}

#[test]
fn pure_constructors_produce_admissible_enrolment_and_revocation() {
    let (enrol_name, enrol_bytes) =
        mx_registry::enrolment("t1", &NODE.public()).expect("enrôlement");
    let (revoke_name, revoke_bytes) =
        mx_registry::revocation("t1", &NODE.public(), Hlc::from_raw(5_000)).expect("révocation");
    assert_eq!(enrol_name, revoke_name);
    assert_eq!(
        enrol_name,
        mx_registry::key_entity_name("t1", &NODE.public()).expect("nom")
    );
    assert_eq!(
        enrol_bytes,
        mx_registry::enrolment_payload(&NODE.public()).expect("contenu")
    );
    assert_eq!(
        revoke_bytes,
        mx_registry::revocation_payload(&NODE.public(), Hlc::from_raw(5_000)).expect("contenu")
    );

    assert!(matches!(
        mx_registry::key_entity_name("123456789", &NODE.public()),
        Err(RegistryError::TheatreTooLong { max: 8, found: 9 })
    ));
    assert!(matches!(
        mx_registry::key_entity_name("BAD", &NODE.public()),
        Err(RegistryError::InvalidTheatre(_))
    ));

    let enrol_op = Draft {
        name: enrol_name.as_str().to_owned(),
        payload: enrol_bytes,
        ..enrolment(NODE)
    }
    .signed_by(ADMIN_A);
    let revoke_op = Draft {
        name: revoke_name.as_str().to_owned(),
        payload: revoke_bytes,
        ..enrolment(NODE)
    }
    .signed_by(ADMIN_A);

    let mut reg = registry();
    reg.admit(&enrol_op).expect("enrôlement admis");
    assert!(reg.is_authorized(&NODE.public(), Hlc::from_raw(5_000)));
    assert!(reg.is_authorized(&NODE.public(), Hlc::from_raw(5_001)));
    reg.admit(&revoke_op).expect("révocation admise");
    assert!(reg.is_authorized(&NODE.public(), Hlc::from_raw(5_000)));
    assert!(!reg.is_authorized(&NODE.public(), Hlc::from_raw(5_001)));
}

proptest::proptest! {
    #[test]
    fn prop_revocation_constructor_roundtrips_through_validate_and_apply(
        horizon in proptest::prelude::any::<u64>(),
    ) {
        let (enrol_name, enrol_bytes) =
            mx_registry::enrolment("t1", &NODE.public()).expect("enrôlement");
        let (revoke_name, revoke_bytes) =
            mx_registry::revocation("t1", &NODE.public(), Hlc::from_raw(horizon))
                .expect("révocation");
        let enrol_op = Draft {
            name: enrol_name.as_str().to_owned(),
            payload: enrol_bytes,
            ..enrolment(NODE)
        }
        .signed_by(ADMIN_A);
        let revoke_op = Draft {
            name: revoke_name.as_str().to_owned(),
            payload: revoke_bytes,
            ..enrolment(NODE)
        }
        .signed_by(ADMIN_A);

        let mut reg = registry();
        let u1 = reg.validate(&enrol_op).expect("enrôlement valide");
        reg.apply(u1);
        let u2 = reg.validate(&revoke_op).expect("révocation valide");
        reg.apply(u2);

        if horizon == 0 {
            proptest::prop_assert!(!reg.is_authorized(&NODE.public(), Hlc::from_raw(0)));
        } else {
            proptest::prop_assert!(reg.is_authorized(&NODE.public(), Hlc::from_raw(horizon)));
            if let Some(after) = horizon.checked_add(1) {
                proptest::prop_assert!(!reg.is_authorized(&NODE.public(), Hlc::from_raw(after)));
            }
        }
    }
}
