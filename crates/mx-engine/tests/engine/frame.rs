use mx_core::{CodecError, Envelope};
use mx_engine::{decode_frame, encode_envelope_frame, FrameBody, FrameError, MAX_ENVELOPE_TAG_LEN};
use mx_ports::Frame;

use crate::hex::block;
use crate::support::{reference_obs, sealed, REFERENCE_SEED};

#[test]
fn the_envelope_frame_of_the_document_is_the_tag_then_the_unit_envelope() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let frame = encode_envelope_frame(&envelope, 200).expect("tient");
    assert_eq!(frame.bytes, block("trame-enveloppe"));
    assert_eq!(
        frame.bytes,
        [&[0x00][..], &block("obs-enveloppe-0")].concat()
    );
}

#[test]
fn a_frame_carrying_one_envelope_spends_at_most_four_bytes_outside_it() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let frame = encode_envelope_frame(&envelope, 200).expect("tient");
    let outside = frame.bytes.len() - envelope.encode().len();
    assert_eq!(outside, MAX_ENVELOPE_TAG_LEN);
    assert!(outside <= 4);
}

#[test]
fn the_frame_of_the_document_decodes_to_its_envelope() {
    let frame = Frame {
        bytes: block("trame-enveloppe"),
    };
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    assert_eq!(decode_frame(&frame), Ok(FrameBody::Envelope(envelope)));
}

#[test]
fn an_empty_frame_is_refused() {
    let frame = Frame { bytes: Vec::new() };
    assert_eq!(decode_frame(&frame), Err(FrameError::Empty));
}

#[test]
fn an_unknown_frame_type_is_refused_with_its_code() {
    let frame = Frame {
        bytes: [&[0x7f][..], &block("obs-enveloppe-0")].concat(),
    };
    assert_eq!(decode_frame(&frame), Err(FrameError::UnknownType(0x7f)));
}

#[test]
fn a_tagged_frame_with_a_non_canonical_envelope_is_refused() {
    let mut bytes = block("trame-enveloppe");
    bytes.push(0x00);
    let result = decode_frame(&Frame { bytes });
    assert!(matches!(
        result,
        Err(FrameError::Envelope(
            CodecError::Malformed | CodecError::NonCanonical
        ))
    ));
}

#[test]
fn the_envelope_inside_a_frame_is_a_unit_envelope() {
    let Ok(FrameBody::Envelope(envelope)) = decode_frame(&Frame {
        bytes: block("trame-enveloppe"),
    }) else {
        panic!("trame d'enveloppe attendue");
    };
    assert!(matches!(envelope, Envelope::Unit { .. }));
}

#[test]
fn a_frame_is_refused_one_byte_beyond_the_budget_and_accepted_at_it() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    assert_eq!(
        encode_envelope_frame(&envelope, 174),
        Err(FrameError::TooLarge {
            len: 175,
            budget: 174
        })
    );
    assert_eq!(
        encode_envelope_frame(&envelope, 175).map(|frame| frame.bytes.len()),
        Ok(175)
    );
}
