#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_custody_ack_frame, encode_envelope_frame,
    encode_frame_body, encode_name_hint_frame, encode_parents_request_frame,
    encode_registry_fingerprint_frame, encode_sync_frame, FrameBody,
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
        Ok(FrameBody::CustodyAck(ack)) => encode_custody_ack_frame(&ack, usize::MAX),
        Ok(FrameBody::NameHint(hint)) => encode_name_hint_frame(&hint, usize::MAX),
        Ok(FrameBody::RegistryFingerprint(fingerprint)) => {
            encode_registry_fingerprint_frame(&fingerprint, usize::MAX)
        }
        Ok(FrameBody::Sync(message)) => encode_sync_frame(&message, usize::MAX),
        Ok(FrameBody::Composite(items)) => {
            let mut bytes = vec![0x02];
            for item in &items {
                let Ok(simple) = encode_frame_body(item, usize::MAX) else {
                    return;
                };
                let Some((&tag, body)) = simple.bytes.split_first() else {
                    return;
                };
                let Ok(len) = u16::try_from(body.len()) else {
                    return;
                };
                bytes.push(tag);
                bytes.extend_from_slice(&len.to_be_bytes());
                bytes.extend_from_slice(body);
            }
            Ok(Frame { bytes })
        }
        _ => return,
    };
    assert_eq!(again.map(|frame| frame.bytes), Ok(data.to_vec()));
});
