//! Scellement et ouverture de la forme 1 (lot entier), vus par l'API publique de `mx-crypto`.

use mx_core::{
    Attestation, Envelope, Hlc, OpId, Operation, Priority, PublicKey, Signature, VerifiedOp,
    MAX_BATCH_OPS,
};
use mx_crypto::{
    op_id, open, open_batch, seal, seal_batch, Ed25519Signer, KeyError, OpenError, SealError,
};
use mx_ports::Signer;
use proptest::collection::vec;
use proptest::prelude::*;
use sha2::{Digest, Sha256};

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

fn batch_parts(envelope: Envelope) -> (Vec<Operation>, Signature) {
    let Envelope::Batch {
        ops,
        root_signature,
    } = envelope
    else {
        panic!("forme 1 attendue");
    };
    (ops, root_signature)
}

fn max_ops() -> u32 {
    u32::try_from(MAX_BATCH_OPS).expect("tient sur 32 bits")
}

fn hash(context: &str, data: &[u8]) -> [u8; 32] {
    <[u8; 32]>::from(
        Sha256::new()
            .chain_update(context)
            .chain_update(data)
            .finalize(),
    )
}

/// Racine recalculée depuis une preuve d'inclusion, selon l'algorithme de la RFC 9162 §2.1.3.2,
/// écrit à part de l'arbre de `mx-crypto`.
fn root_from_proof(
    position: u32,
    batch_size: u32,
    id: OpId,
    siblings: &[[u8; 32]],
) -> Option<[u8; 32]> {
    let mut at = position;
    let mut last = batch_size.checked_sub(1)?;
    let mut acc = hash("mx/v1/merkle-leaf", &id.0);
    for sibling in siblings {
        if last == 0 {
            return None;
        }
        if at & 1 == 1 || at == last {
            acc = hash("mx/v1/merkle-node", &[*sibling, acc].concat());
            while at & 1 == 0 && at != 0 {
                at >>= 1;
                last >>= 1;
            }
        } else {
            acc = hash("mx/v1/merkle-node", &[acc, *sibling].concat());
        }
        at >>= 1;
        last >>= 1;
    }
    (last == 0).then_some(acc)
}

fn assert_proof_holds(verified: &VerifiedOp, author: PublicKey) {
    let Attestation::BatchProof {
        position,
        batch_size,
        siblings,
        root_signature,
    } = verified.attestation()
    else {
        panic!("BatchProof attendue");
    };
    let root = root_from_proof(*position, *batch_size, verified.id(), siblings)
        .expect("chemin de la bonne longueur");
    let message = [
        b"mx/v1/sig-batch-root".as_slice(),
        &batch_size.to_be_bytes(),
        &root,
    ]
    .concat();
    let key = ed25519_dalek::VerifyingKey::from_bytes(&author.0).expect("clé");
    key.verify_strict(
        &message,
        &ed25519_dalek::Signature::from_bytes(&root_signature.0),
    )
    .expect("signature de la racine");
}

#[test]
fn a_sealed_batch_of_one_opens_with_a_proof_that_is_empty() {
    let signer = signer(1);
    let ops = operations(&signer, 1);
    let opened = open_batch(seal_batch(&ops, &signer).expect("lot")).expect("ouverture");
    assert_eq!(opened.len(), 1);
    let Attestation::BatchProof {
        position,
        batch_size,
        siblings,
        ..
    } = opened[0].attestation()
    else {
        panic!("BatchProof attendue");
    };
    assert_eq!((*position, *batch_size, siblings.len()), (0, 1, 0));
}

#[test]
fn a_batch_of_the_maximum_size_seals_and_opens() {
    let signer = signer(1);
    let ops = operations(&signer, max_ops());
    let opened = open_batch(seal_batch(&ops, &signer).expect("lot")).expect("ouverture");
    assert_eq!(opened.len(), MAX_BATCH_OPS);
    for verified in &opened {
        assert_proof_holds(verified, signer.public_key());
    }
}

#[test]
fn sealing_refuses_an_empty_batch_and_one_over_the_maximum() {
    let signer = signer(1);
    assert_eq!(seal_batch(&[], &signer), Err(SealError::BatchSize(0)));
    assert_eq!(
        seal_batch(&operations(&signer, max_ops() + 1), &signer),
        Err(SealError::BatchSize(MAX_BATCH_OPS + 1))
    );
}

#[test]
fn sealing_refuses_a_batch_with_an_author_who_is_not_the_signer() {
    let signer = signer(1);
    let stranger = self::signer(2).public_key();
    for position in 0..3 {
        let mut ops = operations(&signer, 3);
        ops[position] = operation(stranger, 99, vec![]);
        assert_eq!(
            seal_batch(&ops, &signer),
            Err(SealError::AuthorMismatch {
                author: stranger,
                signer: signer.public_key(),
            })
        );
    }
}

#[test]
fn sealing_refuses_a_batch_with_the_same_op_id_twice() {
    let signer = signer(1);
    let mut ops = operations(&signer, 4);
    ops[3] = ops[1].clone();
    assert_eq!(
        seal_batch(&ops, &signer),
        Err(SealError::DuplicateOpId(op_id(&ops[1])))
    );
}

fn seal_unchecked(ops: Vec<Operation>, signer: &Ed25519Signer) -> Envelope {
    Envelope::Batch {
        ops,
        root_signature: signer.sign(b"sans importance"),
    }
}

#[test]
fn opening_refuses_an_empty_batch_and_one_over_the_maximum() {
    let signer = signer(1);
    assert_eq!(
        open_batch(seal_unchecked(Vec::new(), &signer)),
        Err(OpenError::BatchSize(0))
    );
    assert_eq!(
        open_batch(seal_unchecked(operations(&signer, max_ops() + 1), &signer)),
        Err(OpenError::BatchSize(MAX_BATCH_OPS + 1))
    );
}

#[test]
fn opening_refuses_a_batch_with_several_authors_wherever_the_second_one_is() {
    let first = signer(1);
    let other = signer(2).public_key();
    for position in 1..4 {
        let mut ops = operations(&first, 4);
        ops[position] = operation(other, 99, vec![]);
        assert_eq!(
            open_batch(seal_unchecked(ops, &first)),
            Err(OpenError::MixedAuthors {
                first: first.public_key(),
                other,
            })
        );
    }
}

#[test]
fn opening_refuses_a_batch_with_the_same_op_id_twice() {
    let signer = signer(1);
    let mut ops = operations(&signer, 4);
    ops[2] = ops[0].clone();
    let id = op_id(&ops[0]);
    assert_eq!(
        open_batch(seal_unchecked(ops, &signer)),
        Err(OpenError::DuplicateOpId(id))
    );
}

#[test]
fn the_batch_size_is_signed_with_the_root() {
    let signer = signer(1);
    let ops = operations(&signer, 1);
    // Pour N = 1 la racine est la feuille : seule la taille signée varie d'une enveloppe à l'autre.
    let root = hash("mx/v1/merkle-leaf", &op_id(&ops[0]).0);
    let signed_for = |size: u32| Envelope::Batch {
        ops: ops.clone(),
        root_signature: signer.sign(
            &[
                b"mx/v1/sig-batch-root".as_slice(),
                &size.to_be_bytes(),
                &root,
            ]
            .concat(),
        ),
    };
    assert!(open_batch(signed_for(1)).is_ok());
    assert_eq!(open_batch(signed_for(2)), Err(OpenError::InvalidSignature));
}

#[test]
fn opening_refuses_a_unit_signature_reused_as_a_root_signature() {
    let signer = signer(1);
    let ops = operations(&signer, 1);
    let Envelope::Unit { signature, .. } = seal(&ops[0], &signer).expect("auteur") else {
        panic!("forme 0 attendue");
    };
    assert_eq!(
        open_batch(Envelope::Batch {
            ops,
            root_signature: signature
        }),
        Err(OpenError::InvalidSignature)
    );
}

#[test]
fn opening_refuses_a_weak_or_unreadable_author_key() {
    let mut weak = [0; 32];
    weak[0] = 1;
    let mut not_a_point = [0; 32];
    not_a_point[0] = 2;
    let signer = signer(1);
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
        let ops = vec![operation(author, 0, vec![])];
        assert_eq!(open_batch(seal_unchecked(ops, &signer)), Err(expected));
    }
}

#[test]
fn the_openings_each_refuse_the_other_form() {
    let signer = signer(1);
    let ops = operations(&signer, 1);
    let unit = seal(&ops[0], &signer).expect("auteur");
    let batch = seal_batch(&ops, &signer).expect("lot");
    assert_eq!(open_batch(unit), Err(OpenError::UnsupportedForm));
    assert_eq!(open(batch), Err(OpenError::UnsupportedForm));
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

proptest! {
    #[test]
    fn sealing_then_opening_returns_the_operations_in_order((seed, payloads) in batch_strategy()) {
        let (signer, ops) = build(seed, payloads);
        let bytes = seal_batch(&ops, &signer).expect("lot").encode();
        let opened = open_batch(Envelope::decode(&bytes).expect("canonique")).expect("ouverture");
        prop_assert_eq!(opened.len(), ops.len());
        for (verified, op) in opened.iter().zip(&ops) {
            prop_assert_eq!(verified.op(), op);
            prop_assert_eq!(verified.id(), op_id(op));
            assert_proof_holds(verified, signer.public_key());
        }
    }

    #[test]
    fn changing_an_operation_fails_the_opening(
        (seed, payloads) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        extra in any::<u8>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let (mut ops, root_signature) = batch_parts(seal_batch(&ops, &signer).expect("lot"));
        let at = at.index(ops.len());
        let mut payload = ops[at].payload().to_vec();
        payload.push(extra);
        ops[at] = operation(signer.public_key(), u32::try_from(at).expect("petit"), payload);
        prop_assert_eq!(
            open_batch(Envelope::Batch { ops, root_signature }),
            Err(OpenError::InvalidSignature)
        );
    }

    #[test]
    fn removing_an_operation_fails_the_opening(
        (seed, payloads) in (any::<u8>(), vec(vec(any::<u8>(), 0..24), 2..70)),
        at in any::<prop::sample::Index>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let (mut ops, root_signature) = batch_parts(seal_batch(&ops, &signer).expect("lot"));
        ops.remove(at.index(ops.len()));
        prop_assert_eq!(
            open_batch(Envelope::Batch { ops, root_signature }),
            Err(OpenError::InvalidSignature)
        );
    }

    #[test]
    fn swapping_two_operations_fails_the_opening(
        (seed, payloads) in (any::<u8>(), vec(vec(any::<u8>(), 0..24), 2..70)),
        first in any::<prop::sample::Index>(),
        second in any::<prop::sample::Index>(),
    ) {
        let (signer, ops) = build(seed, payloads);
        let (mut ops, root_signature) = batch_parts(seal_batch(&ops, &signer).expect("lot"));
        let (first, second) = (first.index(ops.len()), second.index(ops.len()));
        prop_assume!(first != second);
        ops.swap(first, second);
        prop_assert_eq!(
            open_batch(Envelope::Batch { ops, root_signature }),
            Err(OpenError::InvalidSignature)
        );
    }
}
