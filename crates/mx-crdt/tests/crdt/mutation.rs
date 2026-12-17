use mx_crdt::{validate_payload, Mutation, MutationError};
use proptest::prelude::*;

use crate::support::{name, OBS, STATE};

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
