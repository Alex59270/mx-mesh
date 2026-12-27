use mx_crdt::{validate_payload, Mutation, MutationError};
use proptest::prelude::*;

use crate::support::{name, MAP, MAPSET, OBS, SET, STATE};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_096))]

    #[test]
    fn a_mutation_that_decodes_encodes_back_to_the_same_bytes(bytes in prop::collection::vec(any::<u8>(), 0..24)) {
        if let Ok(mutation) = Mutation::decode(&bytes) {
            prop_assert_eq!(mutation.encode(), Ok(bytes));
        }
    }

    #[test]
    fn any_set_survives_a_round_trip(value in prop::collection::vec(any::<u8>(), 0..300)) {
        let mutation = Mutation::Set(value);
        let bytes = mutation.encode().expect("encodable");
        prop_assert_eq!(Mutation::decode(&bytes), Ok(mutation));
    }
}

#[test]
fn only_state_content_is_checked_the_content_of_an_obs_is_opaque() {
    assert_eq!(validate_payload(&name(OBS), &[0xff, 0x00]), Ok(()));
    assert!(matches!(
        validate_payload(&name(STATE), &[0xff, 0x00]),
        Err(MutationError::Codec(_))
    ));
    assert_eq!(validate_payload(&name(STATE), &[]), Ok(()));
}

#[test]
fn add_and_remove_are_canonical_tagged_pairs() {
    assert_eq!(
        Mutation::Add(b"x".to_vec()).encode(),
        Ok(vec![0x82, 0x01, 0x41, b'x'])
    );
    assert_eq!(
        Mutation::Remove(b"x".to_vec()).encode(),
        Ok(vec![0x82, 0x02, 0x41, b'x'])
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x01, 0x40]),
        Ok(Mutation::Add(Vec::new()))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x02, 0x40]),
        Ok(Mutation::Remove(Vec::new()))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x07, 0x40]),
        Err(MutationError::UnknownTag(7))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x01, 0x01]),
        Err(MutationError::Shape)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_096))]

    #[test]
    fn any_add_or_remove_survives_a_round_trip(value in prop::collection::vec(any::<u8>(), 0..300), add in any::<bool>()) {
        let mutation = if add { Mutation::Add(value) } else { Mutation::Remove(value) };
        let bytes = mutation.encode().expect("encodable");
        prop_assert_eq!(Mutation::decode(&bytes), Ok(mutation));
    }
}

#[test]
fn a_mutation_must_belong_to_the_type_fixed_by_the_name() {
    let set = Mutation::Set(b"v".to_vec()).encode().expect("encodable");
    let add = Mutation::Add(b"v".to_vec()).encode().expect("encodable");
    let remove = Mutation::Remove(b"v".to_vec()).encode().expect("encodable");
    assert_eq!(validate_payload(&name(STATE), &set), Ok(()));
    assert_eq!(validate_payload(&name(SET), &add), Ok(()));
    assert_eq!(validate_payload(&name(SET), &remove), Ok(()));
    assert_eq!(validate_payload(&name(SET), &[]), Ok(()));
    for refused in [&add, &remove] {
        assert_eq!(
            validate_payload(&name(STATE), refused),
            Err(MutationError::WrongType)
        );
    }
    assert_eq!(
        validate_payload(&name(SET), &set),
        Err(MutationError::WrongType)
    );
}

#[test]
fn only_a_prefix_of_the_type_segment_makes_a_set() {
    let add = Mutation::Add(b"v".to_vec()).encode().expect("encodable");
    for lww in [
        "/t1/c42/state/tags-set/7f3a",
        "/t1/c42/state/set/7f3a",
        "/t1/c42/state/sets/7f3a",
    ] {
        assert_eq!(
            validate_payload(&name(lww), &add),
            Err(MutationError::WrongType),
            "{lww}"
        );
    }
    assert_eq!(
        validate_payload(&name("/t1/c42/state/set-/7f3a"), &add),
        Ok(())
    );
    assert_eq!(
        validate_payload(&name("/set-x/set-y/state/track/set-z"), &add),
        Err(MutationError::WrongType)
    );
}

fn put(key: &[u8], value: &[u8]) -> Mutation {
    Mutation::Put {
        key: key.to_vec(),
        value: value.to_vec(),
    }
}

fn add_to(key: &[u8], element: &[u8]) -> Mutation {
    Mutation::AddTo {
        key: key.to_vec(),
        element: element.to_vec(),
    }
}

fn drop_from(key: &[u8], element: &[u8]) -> Mutation {
    Mutation::DropFrom {
        key: key.to_vec(),
        element: element.to_vec(),
    }
}

fn remove_key(key: &[u8]) -> Mutation {
    Mutation::RemoveKey { key: key.to_vec() }
}

#[test]
fn a_map_mutation_carries_only_the_touched_key() {
    assert_eq!(
        put(b"k", b"v").encode(),
        Ok(vec![0x83, 0x03, 0x41, b'k', 0x41, b'v'])
    );
    assert_eq!(
        add_to(b"k", b"e").encode(),
        Ok(vec![0x83, 0x04, 0x41, b'k', 0x41, b'e'])
    );
    assert_eq!(
        drop_from(b"k", b"e").encode(),
        Ok(vec![0x83, 0x05, 0x41, b'k', 0x41, b'e'])
    );
    assert_eq!(remove_key(b"k").encode(), Ok(vec![0x82, 0x06, 0x41, b'k']));
}

#[test]
fn map_mutations_are_read_back_and_malformed_ones_refused() {
    assert_eq!(
        Mutation::decode(&[0x83, 0x03, 0x41, b'k', 0x40]),
        Ok(put(b"k", b""))
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x04, 0x41, b'k', 0x41, b'e']),
        Ok(add_to(b"k", b"e"))
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x05, 0x41, b'k', 0x41, b'e']),
        Ok(drop_from(b"k", b"e"))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x06, 0x41, b'k']),
        Ok(remove_key(b"k"))
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x07, 0x40, 0x40]),
        Err(MutationError::UnknownTag(7))
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x07, 0x01, 0x01]),
        Err(MutationError::UnknownTag(7))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x03, 0x40]),
        Err(MutationError::Shape)
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x01, 0x40, 0x40]),
        Err(MutationError::Shape)
    );
    assert_eq!(
        Mutation::decode(&[0x83, 0x03, 0x40, 0x01]),
        Err(MutationError::Shape)
    );
    assert_eq!(
        Mutation::decode(&[0x84, 0x03, 0x40, 0x40, 0x40]),
        Err(MutationError::Shape)
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(4_096))]

    #[test]
    fn any_map_mutation_survives_a_round_trip(
        key in prop::collection::vec(any::<u8>(), 0..40),
        value in prop::collection::vec(any::<u8>(), 0..300),
        which in 0..4_u8,
    ) {
        let mutation = match which {
            0 => Mutation::Put { key, value },
            1 => Mutation::AddTo { key, element: value },
            2 => Mutation::DropFrom { key, element: value },
            _ => Mutation::RemoveKey { key },
        };
        let bytes = mutation.encode().expect("encodable");
        prop_assert_eq!(Mutation::decode(&bytes), Ok(mutation));
    }
}

#[test]
fn a_map_admits_put_and_remove_key_a_mapset_admits_add_drop_and_remove_key() {
    let admitted = |entity: &str, mutation: &Mutation| {
        validate_payload(&name(entity), &mutation.encode().expect("encodable"))
    };
    let all = [
        put(b"k", b"v"),
        add_to(b"k", b"e"),
        drop_from(b"k", b"e"),
        remove_key(b"k"),
        Mutation::Set(b"v".to_vec()),
        Mutation::Add(b"v".to_vec()),
        Mutation::Remove(b"v".to_vec()),
    ];
    let map: Vec<bool> = all.iter().map(|m| admitted(MAP, m).is_ok()).collect();
    assert_eq!(map, [true, false, false, true, false, false, false]);
    let mapset: Vec<bool> = all.iter().map(|m| admitted(MAPSET, m).is_ok()).collect();
    assert_eq!(mapset, [false, true, true, true, false, false, false]);
    assert_eq!(
        admitted(MAP, &add_to(b"k", b"e")),
        Err(MutationError::WrongType)
    );
    assert_eq!(validate_payload(&name(MAP), &[]), Ok(()));
    assert_eq!(validate_payload(&name(MAPSET), &[]), Ok(()));
    for register_or_set in [STATE, SET] {
        for mutation in [put(b"k", b"v"), remove_key(b"k")] {
            assert_eq!(
                admitted(register_or_set, &mutation),
                Err(MutationError::WrongType)
            );
        }
    }
}

#[test]
fn only_a_prefix_of_the_type_segment_makes_a_map() {
    let put = put(b"k", b"v").encode().expect("encodable");
    for lww in [
        "/t1/c42/state/attrs-map/7f3a",
        "/t1/c42/state/map/7f3a",
        "/t1/c42/state/maps/7f3a",
        "/t1/c42/state/mapsets/7f3a",
    ] {
        assert_eq!(
            validate_payload(&name(lww), &put),
            Err(MutationError::WrongType),
            "{lww}"
        );
    }
    assert_eq!(
        validate_payload(&name("/t1/c42/state/map-/7f3a"), &put),
        Ok(())
    );
    assert_eq!(
        validate_payload(&name("/map-x/map-y/state/track/map-z"), &put),
        Err(MutationError::WrongType)
    );
    let add = add_to(b"k", b"e").encode().expect("encodable");
    assert_eq!(
        validate_payload(&name("/t1/c42/state/mapset-/7f3a"), &add),
        Ok(())
    );
}

/// Une mutation est un tableau à un niveau : une valeur emboîtée en ouvre un second.
#[test]
fn a_mutation_is_one_level_deep() {
    assert_eq!(
        Mutation::decode(&[0x82, 0x00, 0x41, 0x07]),
        Ok(Mutation::Set(vec![7]))
    );
    assert_eq!(
        Mutation::decode(&[0x82, 0x00, 0x81, 0x07]),
        Err(MutationError::Codec(mx_core::CodecError::TooDeep))
    );
}
