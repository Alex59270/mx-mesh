//! Les décodeurs de trame rendent sous leur borne le verdict qu'ils rendaient sous
//! [`MAX_DEPTH`].

use alloc::vec;

use mx_core::{ParentPrefix, ShortNameId, MAX_DEPTH};
use mx_crypto::name_short_id;
use mx_registry::RegistryFingerprint;
use proptest::prelude::*;

use crate::frame::{
    decode_fingerprint_within, encode_frame_body, FrameBody, FrameError, NameHint, NameHintError,
    ParentsRequest,
};
use crate::{decode_frame, encode_parents_request_frame};

#[path = "../../mx-core/tests/support/depth.rs"]
mod support;

use support::{same_verdict, variants};

fn body(body: &FrameBody) -> vec::Vec<u8> {
    let mut frame = encode_frame_body(body, usize::MAX).expect("trame").bytes;
    frame.remove(0);
    frame
}

fn parents_request() -> vec::Vec<u8> {
    let request = ParentsRequest::new(
        vec![ParentPrefix([1; 16]), ParentPrefix([2; 16])],
        vec![ShortNameId([3; 8])],
    )
    .expect("demande");
    let mut frame = encode_parents_request_frame(&request, usize::MAX)
        .expect("trame")
        .bytes;
    frame.remove(0);
    frame
}

fn name_hint() -> vec::Vec<u8> {
    let name = "/t1/c1/state/track/a".parse().expect("nom");
    let hint = NameHint::new(name_short_id(&name), name).expect("indice");
    hint.encode().expect("encodable")
}

fn fingerprint() -> vec::Vec<u8> {
    body(&FrameBody::RegistryFingerprint(RegistryFingerprint::new(
        [4; 32],
    )))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    #[test]
    fn the_parents_request_decoder_keeps_its_verdicts(
        bytes in variants(vec![parents_request()])
    ) {
        let request = |frame: &[u8]| {
            decode_frame(&mx_ports::Frame {
                bytes: [&[mx_sched::TYPE_PARENTS_REQUEST][..], frame].concat(),
            })
        };
        same_verdict::<_, FrameError>(
            &ParentsRequest::decode_within(&bytes, MAX_DEPTH).map(FrameBody::ParentsRequest),
            &request(&bytes),
            &[],
        )?;
    }

    #[test]
    fn the_name_hint_decoder_keeps_its_verdicts(bytes in variants(vec![name_hint()])) {
        same_verdict::<_, NameHintError>(
            &NameHint::decode_within(&bytes, MAX_DEPTH),
            &NameHint::decode(&bytes),
            &[],
        )?;
    }

    #[test]
    fn the_fingerprint_decoder_keeps_its_verdicts(bytes in variants(vec![fingerprint()])) {
        let frame = mx_ports::Frame {
            bytes: [&[mx_sched::TYPE_REGISTRY_FINGERPRINT][..], &bytes].concat(),
        };
        same_verdict::<_, FrameError>(
            &decode_fingerprint_within(&bytes, MAX_DEPTH).map(FrameBody::RegistryFingerprint),
            &decode_frame(&frame),
            &[],
        )?;
    }
}
