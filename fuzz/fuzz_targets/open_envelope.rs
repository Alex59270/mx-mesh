#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Envelope;
use mx_crypto::{open, open_batch, open_proof};

fuzz_target!(|data: &[u8]| {
    if let Ok(envelope) = Envelope::decode(data) {
        let _ = open(envelope.clone());
        let _ = open_batch(envelope.clone());
        let _ = open_proof(envelope);
    }
});
