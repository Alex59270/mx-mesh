//! Nom d'entité tiré d'un UID CoT. Les identifiants attendus sont calculés hors du crate
//! (`hashlib.sha256` puis `base64.b32encode` de Python).

use mx_adapter_cot::{AreaError, EntityArea, Field, FieldError, Uid};
use mx_core::NameError;

fn uid(text: &str) -> Uid {
    Uid::new(text).expect("UID dans les bornes")
}

#[test]
fn a_uid_always_gives_the_same_frozen_name() {
    let area = EntityArea::new("t1", "c42").expect("espace");
    let longest = "a".repeat(64);
    for (text, id) in [
        ("ANDROID-589520ccfcd20f01", "3lkeuqlrqhj7qv3vbmjfhjhz"),
        (
            "550e8400-e29b-41d4-a716-446655440000",
            "uou6d3mxglflfcdicj56ady4",
        ),
        ("éclaireur-Ω-7", "mfqid7w2eumahtgqxexneu7f"),
        ("a", "zklycewkdo64v6wcggzzui64"),
        (longest.as_str(), "77qfj7t24dfw3rs4hl43mhks"),
    ] {
        let name = area.entity(&uid(text)).expect("nom");
        assert_eq!(name.as_str(), format!("/t1/c42/obs/cot/{id}"), "{text}");
        assert_eq!(area.entity(&uid(text)), Ok(name), "{text}");
    }
}

#[test]
fn a_uid_holds_1_to_64_bytes() {
    let length = |len| FieldError::TextLength {
        field: Field::Uid,
        len,
        max: 64,
    };
    assert_eq!(Uid::new(""), Err(length(0)));
    assert_eq!(uid("a").as_str(), "a");
    assert_eq!(uid(&"a".repeat(64)).as_str().len(), 64);
    assert_eq!(Uid::new(&"a".repeat(65)), Err(length(65)));
    // 33 caractères de 2 octets : la borne porte sur les octets.
    assert_eq!(Uid::new(&"é".repeat(33)), Err(length(66)));
}

#[test]
fn an_area_giving_a_40_byte_name_is_accepted_and_41_is_refused() {
    let longest = EntityArea::new("t1", "c42").expect("40 octets");
    assert_eq!(longest.entity(&uid("a")).expect("nom").as_str().len(), 40);
    assert_eq!(
        EntityArea::new("t1", "c423"),
        Err(AreaError::Name(NameError::TooLong { len: 41 }))
    );
    assert_eq!(
        EntityArea::new("t12", "c42"),
        Err(AreaError::Name(NameError::TooLong { len: 41 }))
    );
}

#[test]
fn an_area_refuses_a_segment_that_is_not_one_name_segment() {
    assert_eq!(
        EntityArea::new("T1", "c"),
        Err(AreaError::Name(NameError::InvalidCharacter {
            index: 0,
            character: 'T'
        }))
    );
    assert_eq!(
        EntityArea::new("t", ""),
        Err(AreaError::Name(NameError::SegmentLength {
            index: 1,
            len: 0
        }))
    );
    assert_eq!(
        EntityArea::new("t/a", "c"),
        Err(AreaError::Name(NameError::SegmentCount(6)))
    );
}

#[test]
fn an_area_refuses_the_registry_cell_and_no_other() {
    assert_eq!(EntityArea::new("t1", "_mx"), Err(AreaError::ReservedCell));
    assert!(EntityArea::new("t1", "_m").is_ok());
    assert!(EntityArea::new("t1", "mx").is_ok());
    assert!(EntityArea::new("_mx", "c").is_ok());
}
