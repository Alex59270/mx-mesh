use std::collections::HashSet;

use mx_core::{Attestation, Envelope, OpId, Operation, VerifiedOp, MAX_BATCH_OPS};
use mx_ports::Signer;

use crate::merkle::tree;
use crate::unit::{op_id, verify_strict, OpenError, SealError};

const SIG_BATCH_ROOT_CONTEXT: &[u8] = b"mx/v1/sig-batch-root";

fn root_message(batch_size: u32, root: &[u8; 32]) -> Vec<u8> {
    [SIG_BATCH_ROOT_CONTEXT, &batch_size.to_be_bytes(), root].concat()
}

/// Les `OpId` des opérations, dans l'ordre ; `Err` porte le premier `OpId` déjà vu.
fn distinct_op_ids(ops: &[Operation]) -> Result<Vec<OpId>, OpId> {
    let mut seen = HashSet::new();
    ops.iter()
        .map(|op| {
            let id = op_id(op);
            if seen.insert(id) {
                Ok(id)
            } else {
                Err(id)
            }
        })
        .collect()
}

/// Scelle de 1 à 1 024 opérations de l'auteur du signataire en enveloppe de forme 1 : une
/// signature de la racine de Merkle des `OpId`, dans l'ordre donné.
///
/// # Errors
///
/// [`SealError::BatchSize`] si le lot est vide ou dépasse 1 024 opérations ;
/// [`SealError::AuthorMismatch`] si l'auteur d'une opération n'est pas la clé publique du
/// signataire ; [`SealError::DuplicateOpId`] si deux opérations ont le même `OpId`.
pub fn seal_batch(ops: &[Operation], signer: &impl Signer) -> Result<Envelope, SealError> {
    if !(1..=MAX_BATCH_OPS).contains(&ops.len()) {
        return Err(SealError::BatchSize(ops.len()));
    }
    let signer_key = signer.public_key();
    if let Some(op) = ops.iter().find(|op| op.author() != signer_key) {
        return Err(SealError::AuthorMismatch {
            author: op.author(),
            signer: signer_key,
        });
    }
    let ids = distinct_op_ids(ops).map_err(SealError::DuplicateOpId)?;
    let batch_size = u32::try_from(ops.len()).map_err(|_| SealError::BatchSize(ops.len()))?;
    let tree = tree(&ids).ok_or(SealError::BatchSize(ops.len()))?;
    Ok(Envelope::Batch {
        ops: ops.to_vec(),
        root_signature: signer.sign(&root_message(batch_size, &tree.root)),
    })
}

/// Ouvre une enveloppe de forme 1 : recalcule les `OpId` et la racine, puis vérifie
/// strictement sa signature sous la clé de l'auteur commun. Chaque opération rendue porte la
/// [`Attestation::BatchProof`] calculée ici, pour être relayée seule sans re-signer.
///
/// # Errors
///
/// [`OpenError::UnsupportedForm`] si l'enveloppe n'est pas un lot entier ;
/// [`OpenError::BatchSize`] pour un lot vide ou de plus de 1 024 opérations ;
/// [`OpenError::MixedAuthors`] pour un lot à plusieurs auteurs ;
/// [`OpenError::DuplicateOpId`] ; [`OpenError::InvalidPublicKey`] ou
/// [`OpenError::WeakPublicKey`] si la clé de l'auteur est refusée ;
/// [`OpenError::InvalidSignature`] si la signature ne porte pas sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine`.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open_batch(envelope: Envelope) -> Result<Vec<VerifiedOp>, OpenError> {
    let Envelope::Batch {
        ops,
        root_signature,
    } = envelope
    else {
        return Err(OpenError::UnsupportedForm);
    };
    let size = ops.len();
    let Some(author) = ops
        .first()
        .map(Operation::author)
        .filter(|_| size <= MAX_BATCH_OPS)
    else {
        return Err(OpenError::BatchSize(size));
    };
    if let Some(other) = ops
        .iter()
        .map(Operation::author)
        .find(|other| *other != author)
    {
        return Err(OpenError::MixedAuthors {
            first: author,
            other,
        });
    }
    let ids = distinct_op_ids(&ops).map_err(OpenError::DuplicateOpId)?;
    let batch_size = u32::try_from(size).map_err(|_| OpenError::BatchSize(size))?;
    let tree = tree(&ids).ok_or(OpenError::BatchSize(size))?;
    verify_strict(
        author,
        &root_message(batch_size, &tree.root),
        &root_signature,
    )?;
    Ok(ids
        .into_iter()
        .zip(ops)
        .zip(tree.paths)
        .zip(0..)
        .map(|(((id, op), siblings), position)| {
            VerifiedOp::assume_verified(
                id,
                op,
                Attestation::BatchProof {
                    position,
                    batch_size,
                    siblings,
                    root_signature,
                },
            )
        })
        .collect())
}
