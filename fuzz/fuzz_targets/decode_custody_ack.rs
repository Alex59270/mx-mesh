#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::CustodyAck;

fuzz_target!(|data: &[u8]| {
    if let Ok(ack) = CustodyAck::decode(data) {
        assert_eq!(ack.encode(), data);
    }
});
