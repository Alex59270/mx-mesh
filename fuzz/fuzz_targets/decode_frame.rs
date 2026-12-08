#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_engine::{decode_frame, encode_envelope_frame, FrameBody};
use mx_ports::Frame;

fuzz_target!(|data: &[u8]| {
    let frame = Frame {
        bytes: data.to_vec(),
    };
    if let Ok(FrameBody::Envelope(envelope)) = decode_frame(&frame) {
        assert_eq!(
            encode_envelope_frame(&envelope, usize::MAX).map(|frame| frame.bytes),
            Ok(data.to_vec())
        );
    }
});
