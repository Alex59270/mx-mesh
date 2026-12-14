use std::convert::Infallible;

use mx_core::{
    AuthorFingerprint, CodecError, CompressedBatch, CompressedBatchProof, CompressedOp,
    CompressedUnit, EntityName, Envelope, Hlc, NameRef, OpId, Operation, ParentPrefix, Priority,
    PublicKey, Resolver, ShortNameId, Signature, TryResolver, Value, WireEnvelope,
};

fn sample_op() -> Operation {
    let entity: EntityName = "/t1/c1/state/track/1".parse().unwrap();
    Operation::new(
        entity,
        vec![OpId([0x11; 32])],
        Hlc::from_raw(1_000),
        PublicKey([0x22; 32]),
        Priority::Routine,
        b"payload".to_vec(),
    )
    .unwrap()
}

fn sample_compressed_op() -> CompressedOp {
    CompressedOp::new(
        &sample_op(),
        NameRef::Short(ShortNameId([0x33; 8])),
        AuthorFingerprint([0x44; 4]),
    )
}

#[test]
fn decodes_and_round_trips_all_six_wire_forms() {
    let op = sample_op();
    let sig = Signature([0xaa; 64]);

    let forms = vec![
        (
            WireEnvelope::Canonical(Envelope::Unit {
                op: op.clone(),
                signature: sig,
            }),
            Envelope::Unit {
                op: op.clone(),
                signature: sig,
            }
            .encode(),
        ),
        (
            WireEnvelope::Canonical(Envelope::Batch {
                ops: vec![op.clone()],
                root_signature: sig,
            }),
            Envelope::Batch {
                ops: vec![op.clone()],
                root_signature: sig,
            }
            .encode(),
        ),
        (
            WireEnvelope::Canonical(Envelope::BatchProof {
                op: op.clone(),
                position: 0,
                batch_size: 2,
                siblings: vec![[0x55; 32]],
                root_signature: sig,
            }),
            Envelope::BatchProof {
                op: op.clone(),
                position: 0,
                batch_size: 2,
                siblings: vec![[0x55; 32]],
                root_signature: sig,
            }
            .encode(),
        ),
        (
            WireEnvelope::CompressedUnit(CompressedUnit::new(
                &op,
                NameRef::Short(ShortNameId([0x33; 8])),
                AuthorFingerprint([0x44; 4]),
                sig,
            )),
            CompressedUnit::new(
                &op,
                NameRef::Short(ShortNameId([0x33; 8])),
                AuthorFingerprint([0x44; 4]),
                sig,
            )
            .encode(),
        ),
        (
            WireEnvelope::CompressedBatch(
                CompressedBatch::new(vec![sample_compressed_op()], sig).unwrap(),
            ),
            CompressedBatch::new(vec![sample_compressed_op()], sig)
                .unwrap()
                .encode(),
        ),
        (
            WireEnvelope::CompressedProof(
                CompressedBatchProof::new(sample_compressed_op(), 0, 2, vec![[0x55; 32]], sig)
                    .unwrap(),
            ),
            CompressedBatchProof::new(sample_compressed_op(), 0, 2, vec![[0x55; 32]], sig)
                .unwrap()
                .encode(),
        ),
    ];

    for (expected, bytes) in forms {
        assert_eq!(expected.encode(), bytes);
        assert_eq!(WireEnvelope::decode(&bytes), Ok(expected));
    }
}

#[test]
fn rejects_unknown_version_and_form() {
    let bad_version = Value::Array(vec![Value::Unsigned(2), Value::Unsigned(0)])
        .encode()
        .unwrap();
    assert_eq!(
        WireEnvelope::decode(&bad_version),
        Err(CodecError::UnsupportedVersion(2))
    );

    let bad_form = Value::Array(vec![Value::Unsigned(1), Value::Unsigned(6)])
        .encode()
        .unwrap();
    assert_eq!(
        WireEnvelope::decode(&bad_form),
        Err(CodecError::UnsupportedForm(6))
    );

    let empty = Value::Array(vec![]).encode().unwrap();
    assert_eq!(WireEnvelope::decode(&empty), Err(CodecError::Malformed));
}

#[test]
fn infallible_resolver_implements_try_resolver_and_fallible_propagates_error() {
    let expected_author = PublicKey([0xaa; 32]);
    let expected_name: EntityName = "/t1/c1/state/track/1".parse().unwrap();
    let expected_parent = OpId([0xbb; 32]);

    struct Fixed {
        author: PublicKey,
        name: EntityName,
        parent: OpId,
    }
    impl Resolver for Fixed {
        fn author_candidates(&self, _: AuthorFingerprint) -> Vec<PublicKey> {
            vec![self.author]
        }
        fn name_candidates(&self, _: ShortNameId) -> Vec<EntityName> {
            vec![self.name.clone()]
        }
        fn parent_candidates(&self, _: ParentPrefix) -> Vec<OpId> {
            vec![self.parent]
        }
    }

    type Resolved = (Vec<PublicKey>, Vec<EntityName>, Vec<OpId>);

    fn call_try<R: TryResolver>(resolver: &R) -> Result<Resolved, R::Error> {
        let authors = resolver.author_candidates(AuthorFingerprint([0; 4]))?;
        let names = resolver.name_candidates(ShortNameId([0; 8]))?;
        let parents = resolver.parent_candidates(ParentPrefix([0; 16]))?;
        Ok((authors, names, parents))
    }

    let fixed = Fixed {
        author: expected_author,
        name: expected_name.clone(),
        parent: expected_parent,
    };
    let ok: Result<_, Infallible> = call_try(&fixed);
    assert_eq!(
        ok,
        Ok((
            vec![expected_author],
            vec![expected_name],
            vec![expected_parent]
        ))
    );

    struct Failing;
    impl TryResolver for Failing {
        type Error = &'static str;
        fn author_candidates(&self, _: AuthorFingerprint) -> Result<Vec<PublicKey>, Self::Error> {
            Ok(Vec::new())
        }
        fn name_candidates(&self, _: ShortNameId) -> Result<Vec<EntityName>, Self::Error> {
            Ok(Vec::new())
        }
        fn parent_candidates(&self, _: ParentPrefix) -> Result<Vec<OpId>, Self::Error> {
            Err("store down")
        }
    }

    assert_eq!(call_try(&Failing), Err("store down"));
}
