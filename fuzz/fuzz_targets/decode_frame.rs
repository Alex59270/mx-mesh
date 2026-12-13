#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, encode_parents_request_frame,
    FrameBody,
};
use mx_ports::Frame;

fuzz_target!(|data: &[u8]| {
    let frame = Frame {
        bytes: data.to_vec(),
    };
    let again = match decode_frame(&frame) {
        Ok(FrameBody::Envelope(envelope)) => encode_envelope_frame(&envelope, usize::MAX),
        Ok(FrameBody::CompressedUnit(unit)) => encode_compressed_frame(&unit, usize::MAX),
        Ok(FrameBody::CompressedBatch(batch)) => Ok(Frame {
            bytes: [&[0x00][..], &batch.encode()].concat(),
        }),
        Ok(FrameBody::CompressedProof(proof)) => Ok(Frame {
            bytes: [&[0x00][..], &proof.encode()].concat(),
        }),
        Ok(FrameBody::ParentsRequest(request)) => {
            encode_parents_request_frame(&request, usize::MAX)
        }
        _ => return,
    };
    assert_eq!(again.map(|frame| frame.bytes), Ok(data.to_vec()));
});
