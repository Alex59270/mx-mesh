use super::support::{
    enrolment, name, public_key, registry, Draft, Key, ADMIN_A, ADMIN_B, NODE, OTHER_NODE,
    OUTSIDER, WEAK_KEYS,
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
    for theatre in ["", "T1", "a/b", "a b", &"a".repeat(65)] {
        assert!(
            matches!(
                Registry::new(theatre, [ADMIN_A.public()]),
                Err(RegistryError::InvalidTheatre(_))
            ),
            "théâtre {theatre:?}"
        );
    }
    assert!(Registry::new(&"a".repeat(64), [ADMIN_A.public()]).is_ok());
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
        with_name(name("t2", NODE.hex())),
        ADMIN_A,
        RegistryError::ForeignTheatre {
            expected: "t1".to_owned(),
            found: "t2".to_owned(),
        },
    );
}

#[test]
fn a_name_that_is_not_a_key_entity_of_the_reserved_cell_is_refused() {
    let hex = NODE.hex();
    let names = [
        format!("/t1/c42/state/key/{hex}"),
        format!("/t1/_mx/state/node/{hex}"),
        format!("/t1/_mx/state/key/{}", &hex[..63]),
        format!("/t1/_mx/state/key/{}g", &hex[..63]),
        format!("/t1/_mx/state/key/{}-", &hex[..63]),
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
            with_name(format!("/t1/_mx/{code}/key/{}", NODE.hex())),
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
            with_name(name("t1", weak)),
            ADMIN_A,
            RegistryError::Key(KeyError::Weak(public_key(weak))),
        );
    }
}

#[test]
fn a_target_key_that_is_not_a_curve_point_is_refused() {
    let mut bytes = [0; 32];
    bytes[0] = 2;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    refused(
        with_name(name("t1", &hex)),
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
