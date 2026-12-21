#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::EquivocationProof;

fuzz_target!(|data: &[u8]| {
    if let Ok(proof) = EquivocationProof::decode(data) {
        assert_eq!(proof.encode(), data);
    }
});
