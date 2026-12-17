use mx_crdt::{validate_payload, Mutation, MutationError};
use proptest::prelude::*;

use crate::support::{name, OBS, SET, STATE};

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
        Mutation::decode(&[0x82, 0x03, 0x40]),
        Err(MutationError::UnknownTag(3))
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
