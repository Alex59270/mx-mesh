//! Scellement, ouverture et relais de la forme 2 (lot avec preuve), vus par l'API publique de
//! `mx-crypto`.

use mx_core::{
    Envelope, Hlc, Operation, Priority, PublicKey, Signature, VerifiedOp, MAX_BATCH_OPS,
};
use mx_crypto::{
    op_id, open, open_batch, open_proof, seal, seal_batch, seal_batch_proof, Ed25519Signer,
    KeyError, OpenError, SealError,
};
use mx_ports::Signer;
use proptest::collection::vec;
use proptest::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn operation(author: PublicKey, index: u32, payload: Vec<u8>) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:x}").parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(u64::from(index)),
        author,
        Priority::Routine,
        payload,
    )
    .expect("obs sans parent")
}

fn operations(signer: &Ed25519Signer, size: u32) -> Vec<Operation> {
    (0..size)
        .map(|index| operation(signer.public_key(), index, index.to_be_bytes().to_vec()))
        .collect()
}

fn max_ops() -> u32 {
    u32::try_from(MAX_BATCH_OPS).expect("tient sur 32 bits")
}

struct Parts {
    op: Operation,
    position: u32,
    batch_size: u32,
    siblings: Vec<[u8; 32]>,
    root_signature: Signature,
}

impl Parts {
    fn of(envelope: Envelope) -> Self {
        let Envelope::BatchProof {
            op,
            position,
            batch_size,
            siblings,
            root_signature,
        } = envelope
        else {
            panic!("forme 2 attendue");
        };
        Self {
            op,
            position,
            batch_size,
            siblings,
            root_signature,
        }
    }

    fn into_envelope(self) -> Envelope {
        Envelope::BatchProof {
            op: self.op,
            position: self.position,
            batch_size: self.batch_size,
            siblings: self.siblings,
            root_signature: self.root_signature,
        }
    }
}

fn sealed(signer: &Ed25519Signer, size: u32, position: u32) -> Parts {
    Parts::of(seal_batch_proof(&operations(signer, size), position, signer).expect("lot"))
}

#[test]
fn a_sealed_proof_opens_to_its_operation_with_the_received_attestation() {
    let signer = signer(1);
    let ops = operations(&signer, 5);
    let envelope = seal_batch_proof(&ops, 3, &signer).expect("lot");
    let verified = open_proof(envelope.clone()).expect("ouverture");
    assert_eq!(verified.op(), &ops[3]);
    assert_eq!(verified.id(), op_id(&ops[3]));
    assert_eq!(verified.to_envelope(), envelope);
}

#[test]
fn a_proof_sealed_alone_equals_the_one_computed_by_opening_the_whole_batch() {
    let signer = signer(1);
    let ops = operations(&signer, 13);
    let whole = open_batch(seal_batch(&ops, &signer).expect("lot")).expect("ouverture");
    for (position, verified) in (0..).zip(&whole) {
        assert_eq!(
            seal_batch_proof(&ops, position, &signer),
            Ok(verified.to_envelope())
        );
    }
}

#[test]
fn a_proof_at_the_maximum_size_seals_and_opens_at_its_ends() {
    let signer = signer(1);
    let ops = operations(&signer, max_ops());
    for position in [0, max_ops() / 2, max_ops() - 1] {
        let envelope = seal_batch_proof(&ops, position, &signer).expect("lot");
        assert!(open_proof(envelope).is_ok(), "position {position}");
    }
}

#[test]
fn sealing_refuses_a_position_outside_the_batch() {
    let signer = signer(1);
    let ops = operations(&signer, 3);
    for position in [3, 4, u32::MAX] {
        assert_eq!(
            seal_batch_proof(&ops, position, &signer),
            Err(SealError::PositionOutOfBatch {
                position,
                batch_size: 3
            })
        );
    }
}

struct CountingSigner {
    inner: Ed25519Signer,
    calls: AtomicUsize,
}

impl Signer for CountingSigner {
    fn public_key(&self) -> PublicKey {
        self.inner.public_key()
    }

    fn sign(&self, msg: &[u8]) -> Signature {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.inner.sign(msg)
    }
}

#[test]
fn a_position_outside_the_batch_is_refused_without_calling_the_signer() {
    let counting = CountingSigner {
        inner: signer(1),
        calls: AtomicUsize::new(0),
    };
    let ops = operations(&counting.inner, 3);
    for position in [3, u32::MAX] {
        assert_eq!(
            seal_batch_proof(&ops, position, &counting),
            Err(SealError::PositionOutOfBatch {
                position,
                batch_size: 3
            })
        );
    }
    assert_eq!(counting.calls.load(Ordering::SeqCst), 0);
    assert!(seal_batch_proof(&ops, 2, &counting).is_ok());
    assert_eq!(counting.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn sealing_a_proof_refuses_what_sealing_the_batch_refuses() {
    let signer = signer(1);
    let stranger = self::signer(2).public_key();
    assert_eq!(
        seal_batch_proof(&[], 0, &signer),
        Err(SealError::BatchSize(0))
    );
    assert_eq!(
        seal_batch_proof(&operations(&signer, max_ops() + 1), 0, &signer),
        Err(SealError::BatchSize(MAX_BATCH_OPS + 1))
    );
    let mut ops = operations(&signer, 3);
    ops[2] = operation(stranger, 9, vec![]);
    assert_eq!(
        seal_batch_proof(&ops, 0, &signer),
        Err(SealError::AuthorMismatch {
            author: stranger,
            signer: signer.public_key()
        })
    );
    let mut ops = operations(&signer, 3);
    ops[2] = ops[0].clone();
    assert_eq!(
        seal_batch_proof(&ops, 0, &signer),
        Err(SealError::DuplicateOpId(op_id(&ops[0])))
    );
}

#[test]
fn a_sibling_count_that_is_not_the_path_length_is_refused() {
    let signer = signer(1);
    for (size, position) in [(1, 0), (2, 1), (3, 2), (5, 4), (8, 3), (10, 9)] {
        let parts = sealed(&signer, size, position);
        let len = parts.siblings.len();
        let invalid = |siblings: Vec<[u8; 32]>| {
            let count = siblings.len();
            let envelope = Parts {
                siblings,
                ..sealed(&signer, size, position)
            }
            .into_envelope();
            assert_eq!(
                open_proof(envelope),
                Err(OpenError::InvalidProof {
                    position,
                    batch_size: size,
                    siblings: count
                }),
                "N = {size}, position {position}, {count} frères"
            );
        };
        let mut one_more = parts.siblings.clone();
        one_more.push([0; 32]);
        invalid(one_more);
        if len > 0 {
            invalid(parts.siblings[..len - 1].to_vec());
        }
        invalid(vec![[0; 32]; len + 2]);
    }
}

#[test]
fn a_position_or_batch_size_outside_the_limits_is_refused() {
    let signer = signer(1);
    let base = sealed(&signer, 3, 1);
    for (position, batch_size) in [
        (3, 3),
        (0, 0),
        (1, 1),
        (0, max_ops() + 1),
        (u32::MAX, u32::MAX),
    ] {
        let envelope = Parts {
            position,
            batch_size,
            siblings: base.siblings.clone(),
            root_signature: base.root_signature,
            op: base.op.clone(),
        }
        .into_envelope();
        assert_eq!(
            open_proof(envelope),
            Err(OpenError::InvalidProof {
                position,
                batch_size,
                siblings: base.siblings.len()
            }),
            "position {position}, N {batch_size}"
        );
    }
}

#[test]
fn a_well_formed_path_in_a_batch_over_the_maximum_size_is_refused() {
    let signer = signer(1);
    let size = max_ops() + 1;
    // Dans un arbre de 1 025 feuilles, la dernière n'a qu'un frère : le sous-arbre des 1 024
    // premières.
    let envelope = Parts {
        position: max_ops(),
        batch_size: size,
        siblings: vec![[0; 32]],
        ..sealed(&signer, 1, 0)
    }
    .into_envelope();
    assert_eq!(
        open_proof(envelope),
        Err(OpenError::InvalidProof {
            position: max_ops(),
            batch_size: size,
            siblings: 1
        })
    );
}

#[test]
fn a_proof_signed_by_someone_else_than_the_author_is_refused() {
    let author = signer(1);
    let other = signer(2);
    let ops = operations(&author, 4);
    let forged = Parts {
        root_signature: Parts::of(
            seal_batch_proof(&operations(&other, 4), 1, &other).expect("lot"),
        )
        .root_signature,
        ..Parts::of(seal_batch_proof(&ops, 1, &author).expect("lot"))
    };
    assert_eq!(
        open_proof(forged.into_envelope()),
        Err(OpenError::InvalidSignature)
    );
}

#[test]
fn a_unit_signature_reused_as_a_root_signature_is_refused() {
    let signer = signer(1);
    let ops = operations(&signer, 1);
    let Envelope::Unit { signature, .. } = seal(&ops[0], &signer).expect("auteur") else {
        panic!("forme 0 attendue");
    };
    let proof = Parts {
        root_signature: signature,
        ..sealed(&signer, 1, 0)
    };
    assert_eq!(
        open_proof(proof.into_envelope()),
        Err(OpenError::InvalidSignature)
    );
}

#[test]
fn a_weak_or_unreadable_author_key_is_refused() {
    let mut weak = [0; 32];
    weak[0] = 1;
    let mut not_a_point = [0; 32];
    not_a_point[0] = 2;
    let signer = signer(1);
    let base = sealed(&signer, 1, 0);
    for (author, expected) in [
        (
            PublicKey(weak),
            OpenError::Key(KeyError::Weak(PublicKey(weak))),
        ),
        (
            PublicKey(not_a_point),
            OpenError::Key(KeyError::Invalid(PublicKey(not_a_point))),
        ),
    ] {
        let proof = Parts {
            op: operation(author, 0, vec![]),
            position: 0,
            batch_size: 1,
            siblings: Vec::new(),
            root_signature: base.root_signature,
        };
        assert_eq!(open_proof(proof.into_envelope()), Err(expected));
    }
}

#[test]
fn each_opening_refuses_the_forms_it_does_not_handle() {
    let signer = signer(1);
    let ops = operations(&signer, 2);
    let unit = seal(&ops[0], &signer).expect("auteur");
    let batch = seal_batch(&ops, &signer).expect("lot");
    let proof = seal_batch_proof(&ops, 0, &signer).expect("lot");
    assert_eq!(open_proof(unit), Err(OpenError::UnsupportedForm));
    assert_eq!(open_proof(batch), Err(OpenError::UnsupportedForm));
    assert_eq!(open(proof.clone()), Err(OpenError::UnsupportedForm));
    assert_eq!(open_batch(proof), Err(OpenError::UnsupportedForm));
}

#[test]
fn a_whole_batch_sealed_by_a_is_opened_by_b_relayed_alone_by_b_and_opened_by_c() {
    let a = signer(1);
    let ops = operations(&a, 10);
    let wire_ab = seal_batch(&ops, &a).expect("lot").encode();

    let at_b = open_batch(Envelope::decode(&wire_ab).expect("canonique")).expect("ouverture");
    assert_eq!(at_b.len(), ops.len());
    let Envelope::Batch {
        root_signature: signed_by_a,
        ..
    } = Envelope::decode(&wire_ab).expect("canonique")
    else {
        panic!("forme 1 attendue");
    };

    for (original, received) in ops.iter().zip(&at_b) {
        let wire_bc = received.to_envelope().encode();
        let Envelope::BatchProof { root_signature, .. } =
            Envelope::decode(&wire_bc).expect("canonique")
        else {
            panic!("forme 2 attendue");
        };
        assert_eq!(root_signature, signed_by_a, "pas de nouvelle signature");

        let at_c = open_proof(Envelope::decode(&wire_bc).expect("canonique")).expect("ouverture");
        assert_eq!(at_c.id(), received.id());
        assert_eq!(at_c.id(), op_id(original));
        assert_eq!(at_c.op(), original);
        assert_eq!(&at_c, received);
        assert_eq!(at_c.to_envelope().encode(), wire_bc);
    }
}

fn batch_strategy() -> impl Strategy<Value = (u8, Vec<Vec<u8>>)> {
    (any::<u8>(), vec(vec(any::<u8>(), 0..24), 1..70))
}

fn build(seed: u8, payloads: Vec<Vec<u8>>) -> (Ed25519Signer, Vec<Operation>) {
    let signer = signer(seed);
    let author = signer.public_key();
    let ops = (0..)
        .zip(payloads)
        .map(|(index, payload)| operation(author, index, payload))
        .collect();
    (signer, ops)
}

fn position_in(ops: &[Operation], at: &prop::sample::Index) -> u32 {
    u32::try_from(at.index(ops.len())).expect("petit")
}

fn assert_refused(envelope: Envelope) -> Result<(), TestCaseError> {
    prop_assert!(open_proof(envelope).is_err());
    Ok(())
}

proptest! {
    #[test]
    fn every_proof_produced_verifies_and_survives_the_wire(
        (seed, payloads) in batch_strategy(),
    ) {
        let (signer, ops) = build(seed, payloads);
        for position in 0..u32::try_from(ops.len()).expect("petit") {
            let envelope = seal_batch_proof(&ops, position, &signer).expect("lot");
            let decoded = Envelope::decode(&envelope.encode()).expect("canonique");
            prop_assert_eq!(&decoded, &envelope);
            let verified: VerifiedOp = open_proof(decoded).expect("preuve produite");
            let at = usize::try_from(position).expect("petit");
            prop_assert_eq!(verified.op(), &ops[at]);
            prop_assert_eq!(verified.to_envelope(), envelope);
        }
    }

    #[test]
    fn an_altered_sibling_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        which in any::<prop::sample::Index>(),
        byte in 0..32_usize,
        flip in 1..=u8::MAX,
    ) {
        let (signer, ops) = build(seed, payloads);
        let mut parts = Parts::of(seal_batch_proof(&ops, position_in(&ops, &at), &signer).expect("lot"));
        prop_assume!(!parts.siblings.is_empty());
        let sibling = which.index(parts.siblings.len());
        parts.siblings[sibling][byte] ^= flip;
        assert_refused(parts.into_envelope())?;
    }

    #[test]
    fn an_altered_position_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        other in any::<prop::sample::Index>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let position = position_in(&ops, &at);
        let mut parts = Parts::of(seal_batch_proof(&ops, position, &signer).expect("lot"));
        let moved = position_in(&ops, &other);
        prop_assume!(moved != position);
        parts.position = moved;
        assert_refused(parts.into_envelope())?;
    }

    #[test]
    fn an_altered_batch_size_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        size in 0..=max_ops() + 1,
    ) {
        let (signer, ops) = build(seed, payloads);
        let mut parts = Parts::of(seal_batch_proof(&ops, position_in(&ops, &at), &signer).expect("lot"));
        prop_assume!(size != parts.batch_size);
        parts.batch_size = size;
        assert_refused(parts.into_envelope())?;
    }

    #[test]
    fn a_reordered_pair_of_siblings_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        first in any::<prop::sample::Index>(),
        second in any::<prop::sample::Index>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let mut parts = Parts::of(seal_batch_proof(&ops, position_in(&ops, &at), &signer).expect("lot"));
        prop_assume!(parts.siblings.len() >= 2);
        let (i, j) = (first.index(parts.siblings.len()), second.index(parts.siblings.len()));
        prop_assume!(parts.siblings[i] != parts.siblings[j]);
        parts.siblings.swap(i, j);
        assert_refused(parts.into_envelope())?;
    }

    #[test]
    fn a_reversed_sibling_order_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let mut parts = Parts::of(seal_batch_proof(&ops, position_in(&ops, &at), &signer).expect("lot"));
        let original = parts.siblings.clone();
        parts.siblings.reverse();
        prop_assume!(parts.siblings != original);
        assert_refused(parts.into_envelope())?;
    }

    #[test]
    fn an_altered_operation_or_signature_fails(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        extra in any::<u8>(),
        byte in 0..64_usize,
        flip in 1..=u8::MAX,
    ) {
        let (signer, ops) = build(seed, payloads);
        let parts = Parts::of(seal_batch_proof(&ops, position_in(&ops, &at), &signer).expect("lot"));

        let mut payload = parts.op.payload().to_vec();
        payload.push(extra);
        let altered_op = Parts {
            op: operation(signer.public_key(), parts.position, payload),
            ..Parts::of(parts.clone_envelope())
        };
        assert_refused(altered_op.into_envelope())?;

        let mut altered_signature = Parts::of(parts.clone_envelope());
        altered_signature.root_signature.0[byte] ^= flip;
        assert_refused(altered_signature.into_envelope())?;
    }
}

impl Parts {
    fn clone_envelope(&self) -> Envelope {
        Envelope::BatchProof {
            op: self.op.clone(),
            position: self.position,
            batch_size: self.batch_size,
            siblings: self.siblings.clone(),
            root_signature: self.root_signature,
        }
    }
}
