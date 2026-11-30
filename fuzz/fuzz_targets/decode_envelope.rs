#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Envelope;

fuzz_target!(|data: &[u8]| {
    if let Ok(envelope) = Envelope::decode(data) {
        assert_eq!(envelope.encode().as_deref(), Ok(data));
    }
});
