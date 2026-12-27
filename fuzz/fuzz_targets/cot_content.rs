#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_adapter_cot::CotObservation;

fuzz_target!(|data: &[u8]| {
    if let Ok(observation) = CotObservation::decode(data) {
        assert_eq!(observation.encode().as_deref(), Ok(data));
    }
});
