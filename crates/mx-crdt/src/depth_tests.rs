//! Le décodeur de mutations rend sous sa borne le verdict qu'il rendait sous [`MAX_DEPTH`].

use alloc::vec;

use mx_core::{CodecError, MAX_DEPTH};
use proptest::prelude::*;

use crate::{Mutation, MutationError};

#[path = "../../mx-core/tests/support/depth.rs"]
mod support;

use support::{same_verdict, variants};

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn the_mutation_decoder_keeps_its_verdicts(
        bytes in variants(
            [
                Mutation::Set(vec![1; 30]),
                Mutation::Add(vec![2]),
                Mutation::Remove(vec![3]),
                Mutation::RemoveKey { key: vec![4] },
                Mutation::Put { key: vec![5], value: vec![6] },
                Mutation::AddTo { key: vec![7], element: vec![8] },
                Mutation::DropFrom { key: vec![9], element: vec![10] },
            ]
            .map(|mutation| mutation.encode().expect("encodable"))
            .into(),
        )
    ) {
        same_verdict(
            &Mutation::decode_within(&bytes, MAX_DEPTH),
            &Mutation::decode(&bytes),
            &[MutationError::Codec(CodecError::TooDeep)],
        )?;
    }
}
