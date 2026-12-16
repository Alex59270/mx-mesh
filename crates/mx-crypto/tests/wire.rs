use mx_core::{
    AuthorFingerprint, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey,
    Resolver, ShortNameId, TryResolver, WireEnvelope,
};
use mx_crypto::{
    compress, compress_batch, compress_batch_short, compress_proof, compress_proof_short,
    compress_short, name_short_id, open, open_wire, open_wire_limited, seal, seal_batch,
    seal_batch_proof, seal_verified, BatchResolveError, Ed25519Signer, MissingRefs, OpenError,
    ResolveError, SealError, WireOpenError, WireOpened, MAX_RESOLUTION_TRIES,
};
use mx_ports::Signer;

fn sample_op(author: PublicKey, name: &str, parents: Vec<OpId>, payload: &[u8]) -> Operation {
    let entity: EntityName = name.parse().unwrap();
    Operation::new(
        entity,
        parents,
        Hlc::from_raw(1_000),
        author,
        Priority::Routine,
        payload.to_vec(),
    )
    .unwrap()
}

struct MemoryResolver {
    authors: Vec<PublicKey>,
    names: Vec<EntityName>,
    parents: Vec<OpId>,
}

impl Resolver for MemoryResolver {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.authors
            .iter()
            .copied()
            .filter(|key| mx_crypto::author_fingerprint(key) == fingerprint)
            .collect()
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names
            .iter()
            .filter(|name| name_short_id(name) == short)
            .cloned()
            .collect()
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.parents
            .iter()
            .copied()
            .filter(|id| id.prefix() == prefix)
            .collect()
    }
}

#[test]
fn seal_verified_produces_envelope_and_verified_op_matching_open() {
    let signer = Ed25519Signer::from_seed([7; 32]);
    let op = sample_op(signer.public_key(), "/t1/c1/state/track/1", vec![], b"v1");

    let (envelope, verified) = seal_verified(op.clone(), &signer).unwrap();
    let reopened = open(envelope).unwrap();
    assert_eq!(verified, reopened);

    let other_signer = Ed25519Signer::from_seed([8; 32]);
    let err = seal_verified(op, &other_signer).unwrap_err();
    assert_eq!(
        err,
        SealError::AuthorMismatch {
            author: signer.public_key(),
            signer: other_signer.public_key(),
        }
    );
}

#[test]
fn open_wire_verifies_all_six_forms() {
    let signer = Ed25519Signer::from_seed([11; 32]);
    let op1 = sample_op(signer.public_key(), "/t1/c1/state/track/a", vec![], b"a");
    let (env_unit, verified1) = seal_verified(op1.clone(), &signer).unwrap();
    let op2 = sample_op(
        signer.public_key(),
        "/t1/c1/state/track/a",
        vec![verified1.id()],
        b"b",
    );

    let env_batch = seal_batch(&[op1.clone(), op2.clone()], &signer).unwrap();
    let env_proof = seal_batch_proof(&[op1.clone(), op2.clone()], 1, &signer).unwrap();

    let comp_unit = compress_short(&env_unit).unwrap();
    let comp_batch = compress_batch_short(&env_batch).unwrap();
    let comp_proof = compress_proof_short(&env_proof).unwrap();

    let resolver = MemoryResolver {
        authors: vec![signer.public_key()],
        names: vec!["/t1/c1/state/track/a".parse().unwrap()],
        parents: vec![verified1.id()],
    };

    let cases: Vec<(WireEnvelope, usize)> = vec![
        (WireEnvelope::Canonical(env_unit), 1),
        (WireEnvelope::Canonical(env_batch), 2),
        (WireEnvelope::Canonical(env_proof), 1),
        (WireEnvelope::CompressedUnit(comp_unit), 1),
        (WireEnvelope::CompressedBatch(comp_batch), 2),
        (WireEnvelope::CompressedProof(comp_proof), 1),
    ];

    for (wire, expected_count) in cases {
        let Ok(WireOpened::Verified(ops)) = open_wire(wire, &resolver) else {
            panic!("expected verified ops");
        };
        assert_eq!(ops.len(), expected_count);
    }
}

#[test]
fn open_wire_reports_missing_refs_and_refusals() {
    let signer = Ed25519Signer::from_seed([19; 32]);
    let op = sample_op(signer.public_key(), "/t1/c1/state/track/m", vec![], b"m");
    let (env_unit, _) = seal_verified(op.clone(), &signer).unwrap();
    let comp_unit = compress_short(&env_unit).unwrap();

    let empty = MemoryResolver {
        authors: vec![],
        names: vec![],
        parents: vec![],
    };

    let Ok(WireOpened::Unresolved(missing)) =
        open_wire(WireEnvelope::CompressedUnit(comp_unit), &empty)
    else {
        panic!("expected unresolved");
    };
    assert_eq!(
        missing,
        MissingRefs {
            names: vec![name_short_id(op.id())],
            authors: vec![mx_crypto::author_fingerprint(&signer.public_key())],
            parents: vec![],
        }
    );

    let mut bad_env = env_unit;
    if let mx_core::Envelope::Unit { signature, .. } = &mut bad_env {
        signature.0[0] ^= 0xff;
    }
    assert_eq!(
        open_wire(WireEnvelope::Canonical(bad_env.clone()), &empty),
        Ok(WireOpened::Refused(WireOpenError::Canonical(
            OpenError::InvalidSignature
        )))
    );

    let bad_comp = compress_short(&bad_env).unwrap();
    let full = MemoryResolver {
        authors: vec![signer.public_key()],
        names: vec![op.id().clone()],
        parents: vec![],
    };
    assert_eq!(
        open_wire(WireEnvelope::CompressedUnit(bad_comp), &full),
        Ok(WireOpened::Refused(WireOpenError::Compressed(
            ResolveError::InvalidSignature
        )))
    );
}

#[test]
fn open_wire_propagates_resolver_error_without_refcell() {
    #[derive(Debug, PartialEq, Eq)]
    struct StorageDown;

    struct FailingResolver;
    impl TryResolver for FailingResolver {
        type Error = StorageDown;
        fn author_candidates(&self, _: AuthorFingerprint) -> Result<Vec<PublicKey>, Self::Error> {
            Ok(vec![])
        }
        fn name_candidates(&self, _: ShortNameId) -> Result<Vec<EntityName>, Self::Error> {
            Ok(vec![])
        }
        fn parent_candidates(&self, _: ParentPrefix) -> Result<Vec<OpId>, Self::Error> {
            Err(StorageDown)
        }
    }

    let signer = Ed25519Signer::from_seed([23; 32]);
    let op = sample_op(
        signer.public_key(),
        "/t1/c1/state/track/f",
        vec![OpId([0x42; 32])],
        b"f",
    );
    let (env_unit, _) = seal_verified(op, &signer).unwrap();
    let comp_unit = compress_short(&env_unit).unwrap();

    assert_eq!(
        open_wire(WireEnvelope::CompressedUnit(comp_unit), &FailingResolver),
        Err(StorageDown)
    );
}

#[test]
fn open_wire_deduplicates_missing_refs_across_compressed_batch() {
    let signer = Ed25519Signer::from_seed([29; 32]);
    let missing_parent = OpId([0x77; 32]);
    let op1 = sample_op(
        signer.public_key(),
        "/t1/c1/state/track/dup",
        vec![missing_parent],
        b"1",
    );
    let op2 = sample_op(
        signer.public_key(),
        "/t1/c1/state/track/dup",
        vec![missing_parent],
        b"2",
    );
    let batch = seal_batch(&[op1.clone(), op2], &signer).unwrap();
    let compressed = compress_batch_short(&batch).unwrap();

    let author_only = MemoryResolver {
        authors: vec![signer.public_key()],
        names: vec![],
        parents: vec![],
    };
    assert_eq!(
        open_wire(
            WireEnvelope::CompressedBatch(compressed.clone()),
            &author_only
        ),
        Ok(WireOpened::Unresolved(MissingRefs {
            names: vec![name_short_id(op1.id())],
            authors: vec![],
            parents: vec![missing_parent.prefix()],
        }))
    );

    let empty = MemoryResolver {
        authors: vec![],
        names: vec![],
        parents: vec![],
    };
    assert_eq!(
        open_wire(WireEnvelope::CompressedBatch(compressed), &empty),
        Ok(WireOpened::Unresolved(MissingRefs {
            names: vec![name_short_id(op1.id())],
            authors: vec![mx_crypto::author_fingerprint(&signer.public_key())],
            parents: vec![missing_parent.prefix()],
        }))
    );
}

struct AnyAuthors(Vec<PublicKey>);

impl Resolver for AnyAuthors {
    fn author_candidates(&self, _: AuthorFingerprint) -> Vec<PublicKey> {
        self.0.clone()
    }

    fn name_candidates(&self, _: ShortNameId) -> Vec<EntityName> {
        Vec::new()
    }

    fn parent_candidates(&self, _: ParentPrefix) -> Vec<OpId> {
        Vec::new()
    }
}

fn too_many(combinations: usize) -> [WireOpened; 2] {
    [
        WireOpened::Refused(WireOpenError::Compressed(ResolveError::TooManyCandidates {
            combinations,
        })),
        WireOpened::Refused(WireOpenError::CompressedBatch(
            BatchResolveError::TooManyCandidates { combinations },
        )),
    ]
}

#[test]
fn open_wire_limited_lowers_the_resolution_bound_of_every_compressed_form() {
    let signer = Ed25519Signer::from_seed([31; 32]);
    let op = sample_op(signer.public_key(), "/t1/c1/state/track/lim", vec![], b"1");
    let other = sample_op(signer.public_key(), "/t1/c1/state/track/lim", vec![], b"2");
    let unit = seal(&op, &signer).unwrap();
    let batch = seal_batch(&[op.clone(), other.clone()], &signer).unwrap();
    let proof = seal_batch_proof(&[op, other], 0, &signer).unwrap();
    let forms = [
        WireEnvelope::CompressedUnit(compress(&unit).unwrap()),
        WireEnvelope::CompressedBatch(compress_batch(&batch).unwrap()),
        WireEnvelope::CompressedProof(compress_proof(&proof).unwrap()),
    ];
    let decoy = Ed25519Signer::from_seed([32; 32]).public_key();
    let resolver = AnyAuthors(vec![decoy, signer.public_key()]);
    for wire in forms {
        let at_bound = open_wire_limited(wire.clone(), &resolver, 2);
        assert!(
            matches!(at_bound, Ok(WireOpened::Verified(_))),
            "{at_bound:?}"
        );
        let over = open_wire_limited(wire, &resolver, 1).unwrap();
        assert!(too_many(2).contains(&over), "{over:?}");
    }
}

#[test]
fn open_wire_limited_never_relaxes_the_protocol_ceiling() {
    let signer = Ed25519Signer::from_seed([33; 32]);
    let op = sample_op(signer.public_key(), "/t1/c1/state/track/cap", vec![], b"1");
    let unit = compress(&seal(&op, &signer).unwrap()).unwrap();
    let mut authors: Vec<PublicKey> = (1..=MAX_RESOLUTION_TRIES)
        .map(|n| Ed25519Signer::from_seed([u8::try_from(n).unwrap() + 40; 32]).public_key())
        .collect();
    authors.push(signer.public_key());
    let over = open_wire_limited(
        WireEnvelope::CompressedUnit(unit),
        &AnyAuthors(authors),
        usize::MAX,
    )
    .unwrap();
    assert_eq!(over, too_many(MAX_RESOLUTION_TRIES + 1)[0]);
}
