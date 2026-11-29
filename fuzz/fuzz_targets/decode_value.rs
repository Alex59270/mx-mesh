#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Value;

fuzz_target!(|data: &[u8]| {
    if let Ok(value) = Value::decode(data) {
        let encoded = value.encode().expect("une valeur décodée se ré-encode");
        assert_eq!(encoded, data);
    }
});
