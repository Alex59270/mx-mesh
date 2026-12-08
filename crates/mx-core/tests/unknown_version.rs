//! D-108 : un décodeur v1 refuse toute version inconnue, pour chacune des six formes sur le
//! fil, avec une erreur typée et sans paniquer. La version est jugée avant le reste : un corps
//! absurde ne change pas le verdict.

use mx_core::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, Envelope, Value,
};
use proptest::prelude::*;

fn with_version(version: u64, form: u64) -> Vec<u8> {
    Value::Array(vec![
        Value::Unsigned(version),
        Value::Unsigned(form),
        Value::Null,
    ])
    .encode()
    .expect("profondeur")
}

fn refusals(version: u64, form: u64) -> [Result<(), CodecError>; 4] {
    let bytes = with_version(version, form);
    [
        Envelope::decode(&bytes).map(drop),
        CompressedUnit::decode(&bytes).map(drop),
        CompressedBatch::decode(&bytes).map(drop),
        CompressedBatchProof::decode(&bytes).map(drop),
    ]
}

proptest! {
    #[test]
    fn every_form_refuses_an_unknown_version_with_a_typed_error(
        version in prop_oneof![Just(0), 2..=u64::MAX],
        form in 0..=5_u64,
    ) {
        for result in refusals(version, form) {
            prop_assert_eq!(result, Err(CodecError::UnsupportedVersion(version)));
        }
    }
}

#[test]
fn the_known_version_is_not_refused_as_a_version() {
    for form in 0..=5 {
        for result in refusals(1, form) {
            assert!(!matches!(result, Err(CodecError::UnsupportedVersion(_))));
        }
    }
}
