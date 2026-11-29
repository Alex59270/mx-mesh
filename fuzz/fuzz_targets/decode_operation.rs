#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Operation;

fuzz_target!(|data: &[u8]| {
    if let Ok(operation) = Operation::decode(data) {
        let encoded = operation
            .encode()
            .expect("une opération décodée se ré-encode");
        assert_eq!(encoded, data);
    }
});
