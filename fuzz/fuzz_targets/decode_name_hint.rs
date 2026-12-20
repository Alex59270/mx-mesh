#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_engine::NameHint;

fuzz_target!(|data: &[u8]| {
    if let Ok(hint) = NameHint::decode(data) {
        assert_eq!(hint.encode(), Ok(data.to_vec()));
    }
});
