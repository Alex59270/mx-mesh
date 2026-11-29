#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Operation;

fuzz_target!(|data: &[u8]| {
    if let Ok(operation) = Operation::decode(data) {
        assert_eq!(operation.encode(), data);
    }
});
