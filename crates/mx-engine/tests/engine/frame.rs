use mx_core::{
    AuthorFingerprint, CodecError, EntityName, Envelope, Hlc, ParentPrefix, ShortNameId,
};
use mx_crypto::{author_fingerprint, name_short_id, sign_custody_ack, Ed25519Signer};
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_custody_ack_frame, encode_envelope_frame,
    encode_frame_body, encode_name_hint_frame, encode_parents_request_frame,
    encode_registry_fingerprint_frame, encode_sync_frame, FrameBody, FrameError, NameHint,
    NameHintError, ParentsRequest, MAX_ENVELOPE_TAG_LEN, MAX_REQUEST_REFS,
};
use mx_ports::{Frame, Reconciler, Signer, SyncMessage};
use mx_store_mem::MemStore;
use mx_sync::RangeReconciler;

use crate::hex::block;
use crate::support::{
    host, name, reference_obs, registry_enrolling, registry_enrolling_with_expiry, revocation_op,
    sealed, verified, ADMIN_SEED, REFERENCE_NAME, REFERENCE_SEED,
};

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

fn tagged(body: &[u8]) -> Frame {
    Frame {
        bytes: [&[0x00][..], body].concat(),
    }
}

#[test]
fn a_frame_carrying_a_compressed_unit_decodes_to_it() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let unit = mx_crypto::compress_short(&envelope).expect("compressible");
    assert_eq!(
        decode_frame(&tagged(&unit.encode())),
        Ok(FrameBody::CompressedUnit(unit))
    );
}

#[test]
fn a_frame_carrying_a_compressed_batch_decodes_to_it() {
    let signer = crate::support::signer(REFERENCE_SEED);
    let batch = mx_crypto::seal_batch(&[reference_obs()], &signer).expect("lot");
    let compressed = mx_crypto::compress_batch(&batch).expect("compressible");
    assert_eq!(
        decode_frame(&tagged(&compressed.encode())),
        Ok(FrameBody::CompressedBatch(compressed))
    );
}

#[test]
fn a_frame_carrying_a_compressed_proof_decodes_to_it() {
    let signer = crate::support::signer(REFERENCE_SEED);
    let proof = mx_crypto::seal_batch_proof(&[reference_obs()], 0, &signer).expect("preuve");
    let compressed = mx_crypto::compress_proof(&proof).expect("compressible");
    assert_eq!(
        decode_frame(&tagged(&compressed.encode())),
        Ok(FrameBody::CompressedProof(compressed))
    );
}

#[test]
fn a_compressed_unit_frame_is_the_tag_then_the_unit_within_the_budget() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let unit = mx_crypto::compress_short(&envelope).expect("compressible");
    let len = unit.encode().len() + 1;
    assert_eq!(
        encode_compressed_frame(&unit, len),
        Ok(tagged(&unit.encode()))
    );
    assert_eq!(
        encode_compressed_frame(&unit, len - 1),
        Err(FrameError::TooLarge {
            len,
            budget: len - 1
        })
    );
}

#[test]
fn a_compressed_frame_with_a_byte_too_many_is_refused() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let unit = mx_crypto::compress_short(&envelope).expect("compressible");
    let mut body = unit.encode();
    body.push(0x00);
    assert!(matches!(
        decode_frame(&tagged(&body)),
        Err(FrameError::Envelope(_))
    ));
}

fn request(prefixes: &[u8], names: &[u8]) -> ParentsRequest {
    ParentsRequest::new(
        prefixes
            .iter()
            .map(|&byte| ParentPrefix([byte; 16]))
            .collect(),
        names.iter().map(|&byte| ShortNameId([byte; 8])).collect(),
    )
    .expect("demande valide")
}

#[test]
fn the_parents_requests_of_the_document_are_encoded_and_decoded_byte_for_byte() {
    let cases = [
        ("demande-prefixe", request(&[0x11], &[])),
        ("demande-nom", request(&[], &[0x22])),
        ("demande-mixte", request(&[0x11, 0x12], &[0x22])),
    ];
    for (tag, expected) in cases {
        let bytes = block(tag);
        assert_eq!(
            decode_frame(&Frame {
                bytes: bytes.clone()
            }),
            Ok(FrameBody::ParentsRequest(expected.clone())),
            "{tag}"
        );
        assert_eq!(
            encode_parents_request_frame(&expected, 200).map(|frame| frame.bytes),
            Ok(bytes),
            "{tag}"
        );
    }
}

#[test]
fn the_custody_ack_of_the_document_is_encoded_and_decoded_byte_for_byte() {
    let signer = Ed25519Signer::from_seed([0x11; 32]);
    assert_eq!(
        author_fingerprint(&signer.public_key()),
        AuthorFingerprint([0x71, 0x10, 0xad, 0xa8])
    );
    let ack = sign_custody_ack(
        Hlc::from_raw(0x019b_76da_a800_0000),
        vec![ParentPrefix([0x12; 16]), ParentPrefix([0x11; 16])],
        &signer,
    )
    .expect("accusé");
    let bytes = block("trame-accuse-gardien");
    assert_eq!(
        encode_custody_ack_frame(&ack, 200).map(|frame| frame.bytes),
        Ok(bytes.clone())
    );
    assert_eq!(
        decode_frame(&Frame { bytes }),
        Ok(FrameBody::CustodyAck(ack))
    );
}

#[test]
fn a_request_is_sorted_and_deduplicated_when_built() {
    let built = request(&[0x12, 0x11, 0x12], &[0x22, 0x22]);
    assert_eq!(built, request(&[0x11, 0x12], &[0x22]));
}

#[test]
fn an_empty_request_or_one_with_more_than_the_maximum_references_cannot_be_built() {
    assert_eq!(
        ParentsRequest::new(Vec::new(), Vec::new()),
        Err(FrameError::EmptyRequest)
    );
    let many: Vec<ParentPrefix> = (0..=u8::try_from(MAX_REQUEST_REFS).expect("petit"))
        .map(|byte| ParentPrefix([byte; 16]))
        .collect();
    assert_eq!(
        ParentsRequest::new(many, Vec::new()),
        Err(FrameError::TooManyRefs(MAX_REQUEST_REFS + 1))
    );
}

#[test]
fn the_largest_request_fits_in_the_default_budget() {
    let prefixes: Vec<ParentPrefix> = (0..8).map(|byte| ParentPrefix([byte; 16])).collect();
    let built = ParentsRequest::new(prefixes, Vec::new()).expect("huit références");
    let frame = encode_parents_request_frame(&built, 200).expect("tient");
    assert_eq!(frame.bytes.len(), 140);
}

#[test]
fn a_request_beyond_the_budget_is_refused() {
    let frame = encode_parents_request_frame(&request(&[0x11], &[]), 20);
    assert_eq!(
        frame,
        Err(FrameError::TooLarge {
            len: 21,
            budget: 20
        })
    );
}

#[test]
fn malformed_requests_are_refused() {
    let valid = block("demande-mixte");
    let mut trailing = valid.clone();
    trailing.push(0x00);
    let empty = vec![0x01, 0x82, 0x80, 0x80];
    let twice = [
        &[0x01, 0x82, 0x82][..],
        &[0x50],
        &[0x11; 16],
        &[0x50],
        &[0x11; 16],
        &[0x80],
    ]
    .concat();
    let decreasing = [
        &[0x01, 0x82, 0x82][..],
        &[0x50],
        &[0x12; 16],
        &[0x50],
        &[0x11; 16],
        &[0x80],
    ]
    .concat();
    let short_prefix = [&[0x01, 0x82, 0x81][..], &[0x4f], &[0x11; 15], &[0x80]].concat();
    let nine = {
        let mut bytes = vec![0x01, 0x82, 0x89];
        for byte in 0..9_u8 {
            bytes.push(0x50);
            bytes.extend([byte; 16]);
        }
        bytes.push(0x80);
        bytes
    };
    let cases = [
        ("trailing", trailing, FrameError::NonCanonicalRequest),
        ("empty", empty, FrameError::EmptyRequest),
        ("twice", twice, FrameError::NonCanonicalRequest),
        ("decreasing", decreasing, FrameError::NonCanonicalRequest),
        ("short", short_prefix, FrameError::NonCanonicalRequest),
        ("nine", nine, FrameError::TooManyRefs(9)),
    ];
    for (label, bytes, error) in cases {
        assert_eq!(decode_frame(&Frame { bytes }), Err(error), "{label}");
    }
}

#[test]
fn a_request_exposes_its_sorted_references_and_fits_a_budget_of_exactly_its_size() {
    let built = request(&[0x12, 0x11], &[0x22]);
    assert_eq!(
        built.prefixes(),
        [ParentPrefix([0x11; 16]), ParentPrefix([0x12; 16])]
    );
    assert_eq!(built.names(), [ShortNameId([0x22; 8])]);
    let size = block("demande-mixte").len();
    assert_eq!(
        encode_parents_request_frame(&built, size).map(|frame| frame.bytes.len()),
        Ok(size)
    );
}

fn reference_fingerprint() -> mx_registry::RegistryFingerprint {
    registry_enrolling(&[crate::support::signer(REFERENCE_SEED).public_key()]).fingerprint()
}

#[test]
fn the_registry_fingerprint_frame_of_the_document_is_encoded_and_decoded_byte_for_byte() {
    let fingerprint = reference_fingerprint();
    let bytes = block("trame-empreinte-registre");
    assert_eq!(bytes.len(), 35);
    assert_eq!(
        encode_registry_fingerprint_frame(&fingerprint, 200).map(|frame| frame.bytes),
        Ok(bytes.clone())
    );
    assert_eq!(
        decode_frame(&Frame { bytes }),
        Ok(FrameBody::RegistryFingerprint(fingerprint))
    );
}

#[test]
fn the_expiring_registry_fingerprint_frame_of_the_document_is_encoded_and_decoded() {
    let fingerprint = registry_enrolling_with_expiry(
        &[crate::support::signer(REFERENCE_SEED).public_key()],
        2_000,
    )
    .fingerprint();
    let bytes = block("trame-empreinte-registre-expirant");
    assert_eq!(bytes.len(), 35);
    assert_eq!(
        encode_registry_fingerprint_frame(&fingerprint, 200).map(|frame| frame.bytes),
        Ok(bytes.clone())
    );
    assert_eq!(
        decode_frame(&Frame { bytes }),
        Ok(FrameBody::RegistryFingerprint(fingerprint))
    );
}

#[test]
fn the_revoked_registry_fingerprint_frame_of_the_document_is_encoded_and_decoded() {
    let target = crate::support::signer(REFERENCE_SEED).public_key();
    let mut registry = registry_enrolling(&[target]);
    let revocation = revocation_op(&target, 500, 1_000, Vec::new());
    registry
        .admit(&verified(&revocation, ADMIN_SEED))
        .expect("révocation valide");
    let fingerprint = registry.fingerprint();
    let bytes = block("trame-empreinte-registre-revocation");
    assert_eq!(bytes.len(), 35);
    assert_eq!(
        encode_registry_fingerprint_frame(&fingerprint, 200).map(|frame| frame.bytes),
        Ok(bytes.clone())
    );
    assert_eq!(
        decode_frame(&Frame { bytes }),
        Ok(FrameBody::RegistryFingerprint(fingerprint))
    );
}

#[test]
fn a_registry_fingerprint_frame_is_refused_one_byte_beyond_the_budget() {
    let fingerprint = reference_fingerprint();
    let len = block("trame-empreinte-registre").len();
    assert_eq!(
        encode_registry_fingerprint_frame(&fingerprint, len - 1),
        Err(FrameError::TooLarge {
            len,
            budget: len - 1
        })
    );
    assert_eq!(
        encode_registry_fingerprint_frame(&fingerprint, len).map(|frame| frame.bytes.len()),
        Ok(len)
    );
}

#[test]
fn malformed_registry_fingerprint_frames_are_refused() {
    let valid = block("trame-empreinte-registre");
    let mut trailing = valid.clone();
    trailing.push(0x00);
    let mut truncated = valid.clone();
    truncated.pop();
    let short_body = [&[0x05, 0x58, 0x1f][..], &[0x11; 31][..]].concat();
    let empty_body = vec![0x05, 0x40];
    let long_body = [&[0x05, 0x58, 0x21][..], &[0x11; 33][..]].concat();
    let non_canonical = [&[0x05, 0x59, 0x00, 0x20][..], &[0x11; 32][..]].concat();
    let wrong_type = [&[0x05, 0x80][..]].concat();
    let cases = [
        vec![0x05],
        trailing,
        truncated,
        short_body,
        empty_body,
        long_body,
        non_canonical,
        wrong_type,
    ];
    for bytes in cases {
        assert_eq!(
            decode_frame(&Frame {
                bytes: bytes.clone()
            }),
            Err(FrameError::MalformedFingerprint),
            "{bytes:02x?}"
        );
    }
}

#[test]
fn a_composite_frame_carries_the_registry_fingerprint_element() {
    let fingerprint = reference_fingerprint();
    let frame = encode_registry_fingerprint_frame(&fingerprint, 200).expect("tient");
    let body = frame.bytes.get(1..).expect("étiquette");
    assert_eq!(
        decode_frame(&composite(&[(0x05, body)])),
        Ok(FrameBody::Composite(vec![FrameBody::RegistryFingerprint(
            fingerprint
        )]))
    );
}

fn composite_item(tag: u8, body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len()).expect("corps court");
    let mut item = vec![tag];
    item.extend_from_slice(&len.to_be_bytes());
    item.extend_from_slice(body);
    item
}

fn composite(items: &[(u8, &[u8])]) -> Frame {
    let mut bytes = vec![0x02];
    for (tag, body) in items {
        bytes.extend(composite_item(*tag, body));
    }
    Frame { bytes }
}

#[test]
fn a_composite_frame_decodes_its_items_in_order() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let unit = mx_crypto::compress_short(&envelope).expect("compressible");
    let body = unit.encode();
    let frame = composite(&[(0x00, &body), (0x00, &body)]);
    assert_eq!(
        decode_frame(&frame),
        Ok(FrameBody::Composite(vec![
            FrameBody::CompressedUnit(unit.clone()),
            FrameBody::CompressedUnit(unit),
        ]))
    );
}

#[test]
fn malformed_composite_frames_are_refused() {
    let request_body = block("demande-prefixe");
    let request_body = request_body.get(1..).expect("corps de demande");
    let mut too_many = vec![0x02];
    for _ in 0..9 {
        too_many.extend(composite_item(0x01, request_body));
    }
    let truncated = vec![0x02, 0x00, 0x00, 0x05, 0x01];
    let nested = composite(&[(0x02, &[0x02])]);
    let unknown = composite(&[(0x7f, &[0x00])]);
    let cases = [
        (vec![0x02], FrameError::EmptyComposite),
        (too_many, FrameError::TooManyCompositeItems(9)),
        (truncated, FrameError::TruncatedComposite),
        (nested.bytes, FrameError::NestedComposite),
        (unknown.bytes, FrameError::UnknownType(0x7f)),
    ];
    for (bytes, expected) in cases {
        assert_eq!(decode_frame(&Frame { bytes }), Err(expected));
    }
}

#[test]
fn encode_frame_body_round_trips_every_element_type() {
    let envelope = sealed(&reference_obs(), REFERENCE_SEED);
    let signer = crate::support::signer(REFERENCE_SEED);
    let batch = mx_crypto::seal_batch(&[reference_obs()], &signer).expect("lot");
    let compressed_batch = mx_crypto::compress_batch(&batch).expect("compressible");
    let proof = mx_crypto::seal_batch_proof(&[reference_obs()], 0, &signer).expect("preuve");
    let compressed_proof = mx_crypto::compress_proof(&proof).expect("compressible");
    let request = request(&[0x11], &[]);
    let entity = name(REFERENCE_NAME);
    let hint = NameHint::new(name_short_id(&entity), entity).expect("indice cohérent");
    let fingerprint = reference_fingerprint();
    let frames = [
        encode_envelope_frame(&envelope, 400).expect("tient"),
        encode_compressed_frame(
            &mx_crypto::compress_short(&envelope).expect("compressible"),
            400,
        )
        .expect("tient"),
        tagged(&compressed_batch.encode()),
        tagged(&compressed_proof.encode()),
        encode_parents_request_frame(&request, 400).expect("tient"),
        encode_name_hint_frame(&hint, 400).expect("tient"),
        encode_registry_fingerprint_frame(&fingerprint, 400).expect("tient"),
    ];
    for frame in frames {
        let body = decode_frame(&frame).expect("trame valide");
        assert_eq!(
            encode_frame_body(&body, usize::MAX),
            Ok(frame.clone()),
            "{body:?}"
        );
        let len = frame.bytes.len();
        assert_eq!(
            encode_frame_body(&body, len - 1),
            Err(FrameError::TooLarge {
                len,
                budget: len - 1
            })
        );
    }
    assert_eq!(
        encode_frame_body(&FrameBody::Composite(Vec::new()), 200),
        Err(FrameError::NestedComposite)
    );
}

fn reference_name_hint() -> NameHint {
    let entity = name(REFERENCE_NAME);
    NameHint::new(name_short_id(&entity), entity).expect("indice cohérent")
}

fn raw_hint_body(short: &[u8], entity: &str) -> Vec<u8> {
    mx_core::Value::Array(vec![
        mx_core::Value::Bytes(short.to_vec()),
        mx_core::Value::Text(entity.to_owned()),
    ])
    .encode()
    .expect("CBOR")
}

#[test]
fn the_name_hint_of_the_document_is_encoded_and_decoded_byte_for_byte() {
    let hint = reference_name_hint();
    assert_eq!(
        hint.short(),
        ShortNameId([0xf1, 0x51, 0xff, 0x93, 0x25, 0xf1, 0xea, 0xe6])
    );
    assert_eq!(hint.name(), &name(REFERENCE_NAME));
    let bytes = block("trame-indice-nom");
    assert_eq!(bytes.len(), 34);
    assert_eq!(
        encode_name_hint_frame(&hint, 200).map(|frame| frame.bytes),
        Ok(bytes.clone())
    );
    assert_eq!(
        decode_frame(&Frame { bytes }),
        Ok(FrameBody::NameHint(hint))
    );
}

#[test]
fn name_hint_frames_round_trip_in_simple_and_composite_frames() {
    let short_name = name(REFERENCE_NAME);
    let long_name = name("/t1/c42/obs/track/1234567890123456789012");
    for (entity, expected_len) in [(short_name, 34), (long_name, 53)] {
        let hint = NameHint::new(name_short_id(&entity), entity).expect("indice cohérent");
        let frame = encode_name_hint_frame(&hint, 200).expect("tient");
        assert_eq!(frame.bytes.len(), expected_len);
        assert_eq!(decode_frame(&frame), Ok(FrameBody::NameHint(hint.clone())));
        assert_eq!(
            encode_name_hint_frame(&hint, expected_len - 1),
            Err(FrameError::TooLarge {
                len: expected_len,
                budget: expected_len - 1,
            })
        );
    }

    let hint = reference_name_hint();
    let body = hint.encode().expect("CBOR");
    let frame = composite(&[(0x04, &body)]);
    assert_eq!(
        decode_frame(&frame),
        Ok(FrameBody::Composite(vec![FrameBody::NameHint(hint)]))
    );
}

#[test]
fn a_name_hint_with_a_short_id_that_does_not_match_its_name_is_refused_with_a_reason() {
    let entity = name(REFERENCE_NAME);
    let computed = name_short_id(&entity);
    let claimed = ShortNameId([0xaa; 8]);
    assert_ne!(claimed, computed);

    let error = NameHint::new(claimed, entity.clone()).expect_err("indice incohérent refusé");
    assert_eq!(
        error,
        NameHintError::Mismatch {
            claimed,
            computed,
            name: entity.clone(),
        }
    );
    assert!(error.to_string().contains("ne correspond pas"));

    let bytes = [&[0x04][..], &raw_hint_body(&claimed.0, entity.as_str())].concat();
    let decoded = decode_frame(&Frame { bytes }).expect_err("indice incohérent refusé");
    assert_eq!(
        decoded,
        FrameError::NameHint(NameHintError::Mismatch {
            claimed,
            computed,
            name: entity,
        })
    );
    assert!(decoded.to_string().contains("ne correspond pas"));
}

#[test]
fn malformed_name_hints_are_refused() {
    let entity = name(REFERENCE_NAME);
    let short = name_short_id(&entity);
    let valid = raw_hint_body(&short.0, entity.as_str());

    let mut trailing = valid.clone();
    trailing.push(0x00);
    let non_minimal = [
        &[0x82, 0x58, 0x08][..],
        &short.0,
        &[0x76],
        entity.as_str().as_bytes(),
    ]
    .concat();
    let cases = [
        ("vide", Vec::new(), NameHintError::Malformed),
        (
            "court",
            valid.get(..valid.len() - 1).expect("troncature").to_vec(),
            NameHintError::Malformed,
        ),
        ("en trop", trailing, NameHintError::Malformed),
        ("non minimal", non_minimal, NameHintError::Malformed),
        (
            "pas un tableau",
            mx_core::Value::Unsigned(0).encode().expect("CBOR"),
            NameHintError::Malformed,
        ),
        (
            "trois champs",
            mx_core::Value::Array(vec![
                mx_core::Value::Bytes(short.0.to_vec()),
                mx_core::Value::Text(entity.as_str().to_owned()),
                mx_core::Value::Unsigned(0),
            ])
            .encode()
            .expect("CBOR"),
            NameHintError::Malformed,
        ),
        (
            "mauvais type",
            mx_core::Value::Array(vec![
                mx_core::Value::Unsigned(0),
                mx_core::Value::Text(entity.as_str().to_owned()),
            ])
            .encode()
            .expect("CBOR"),
            NameHintError::Malformed,
        ),
        (
            "identifiant court de 7 o",
            raw_hint_body(&[0x11; 7], entity.as_str()),
            NameHintError::Malformed,
        ),
        (
            "nom invalide",
            raw_hint_body(&short.0, "pas/un/nom"),
            NameHintError::Name(mx_core::NameError::MissingLeadingSlash),
        ),
    ];
    for (label, body, expected) in cases {
        let bytes = [&[0x04][..], &body].concat();
        assert_eq!(
            decode_frame(&Frame { bytes }),
            Err(FrameError::NameHint(expected)),
            "{label}"
        );
    }

    let bad_body = raw_hint_body(&short.0, "pas/un/nom");
    let composite = composite(&[(0x04, &bad_body)]);
    assert!(matches!(
        decode_frame(&composite),
        Err(FrameError::NameHint(NameHintError::Name(_)))
    ));
}

fn reconciliation_message() -> SyncMessage {
    RangeReconciler::default()
        .initiate(&MemStore::new(), &mx_core::NodeId([5; 32]), 200)
        .expect("ouverture")
}

#[test]
fn a_reconciliation_frame_decodes_to_its_message_alone_or_in_a_composite() {
    let message = reconciliation_message();
    let frame = Frame {
        bytes: message.bytes.clone(),
    };
    assert_eq!(decode_frame(&frame), Ok(FrameBody::Sync(message.clone())));
    let body = message.bytes.get(1..).expect("étiquette");
    assert_eq!(
        decode_frame(&composite(&[(0x06, body), (0x06, body)])),
        Ok(FrameBody::Composite(vec![
            FrameBody::Sync(message.clone()),
            FrameBody::Sync(message),
        ]))
    );
}

#[test]
fn a_reconciliation_frame_is_encoded_within_the_budget_and_round_trips() {
    let message = reconciliation_message();
    let len = message.bytes.len();
    assert_eq!(
        encode_sync_frame(&message, len).map(|frame| frame.bytes),
        Ok(message.bytes.clone())
    );
    assert_eq!(
        encode_sync_frame(&message, len - 1),
        Err(FrameError::TooLarge {
            len,
            budget: len - 1
        })
    );
    let body = FrameBody::Sync(message.clone());
    assert_eq!(
        encode_frame_body(&body, len).map(|frame| frame.bytes),
        Ok(message.bytes)
    );
}

#[test]
fn a_malformed_reconciliation_frame_is_refused() {
    let message = reconciliation_message();
    let mut trailing = message.bytes.clone();
    trailing.push(0x00);
    for bytes in [vec![0x06], vec![0x06, 0xff], trailing] {
        assert_eq!(
            decode_frame(&Frame {
                bytes: bytes.clone()
            }),
            Err(FrameError::MalformedSync),
            "{bytes:?}"
        );
    }
    assert_eq!(
        decode_frame(&composite(&[(0x06, &[0xff])])),
        Err(FrameError::MalformedSync)
    );
}

#[test]
fn a_reconciliation_frame_alone_or_in_a_composite_is_answered_and_stores_nothing() {
    use mx_core::{NodeId, UnixMillis};
    use mx_engine::{Action, Engine, EngineConfig, Event, LinkId};
    let message = reconciliation_message();
    let mut engine = Engine::with_access(
        MemStore::new(),
        crate::support::signer([0x31; 32]),
        registry_enrolling(&[]),
        EngineConfig::default(),
        mx_custody::StaticPolicy::unsecured(),
        mx_ports::AllowAll,
    );
    crate::support::open_link(&mut engine, LinkId(1));
    let alone = Frame {
        bytes: message.bytes.clone(),
    };
    let body = message.bytes.get(1..).expect("étiquette");
    for frame in [alone, composite(&[(0x06, body)])] {
        let output = engine
            .handle(Event::FrameReceived {
                from: LinkId(1),
                peer: NodeId([5; 32]),
                frame,
                now: host(UnixMillis(crate::support::REFERENCE_HLC >> 16)),
            })
            .expect("réception");
        let [Action::Send { frame: reply, .. }] = output.actions.as_slice() else {
            panic!("une réponse de réconciliation attendue, obtenu {output:?}");
        };
        assert!(matches!(decode_frame(reply), Ok(FrameBody::Sync(_))));
        assert!(output.ingestions.is_empty());
    }
    assert_eq!(crate::support::stored(engine.store()), 0);
}

/// Chaque corps a sa profondeur : la demande de parents 2, l'indice de nom 1, l'empreinte 0.
/// Un conteneur de plus est refusé comme toute autre forme fausse.
#[test]
fn frame_bodies_accept_their_depth_and_refuse_one_more() {
    let decode = |tag: u8, body: &[u8]| {
        decode_frame(&Frame {
            bytes: [&[tag][..], body].concat(),
        })
    };
    let prefix = [&[0x50][..], &[1; 16]].concat();
    let request = |item: &[u8]| [&[0x82, 0x81][..], item, &[0x80]].concat();
    assert!(decode(0x01, &request(&prefix)).is_ok());
    assert_eq!(
        decode(0x01, &request(&[&[0x81][..], &prefix].concat())),
        Err(FrameError::NonCanonicalRequest)
    );

    let fingerprint = [&[0x58, 0x20][..], &[2; 32]].concat();
    assert!(decode(0x05, &fingerprint).is_ok());
    assert_eq!(
        decode(0x05, &[&[0x81][..], &fingerprint].concat()),
        Err(FrameError::MalformedFingerprint)
    );

    let name: EntityName = "/t1/c1/state/track/a".parse().expect("nom");
    let hint = NameHint::new(name_short_id(&name), name).expect("indice");
    let body = hint.encode().expect("encodable");
    assert!(decode(0x04, &body).is_ok());
    let mut deeper = body.clone();
    deeper.insert(1, 0x81);
    assert_eq!(
        decode(0x04, &deeper),
        Err(FrameError::NameHint(NameHintError::Malformed))
    );
}
