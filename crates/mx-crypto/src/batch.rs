use std::collections::HashSet;

use mx_core::{
    Attestation, Envelope, OpId, Operation, PublicKey, Signature, VerifiedOp, MAX_BATCH_OPS,
};
use mx_ports::Signer;

use crate::merkle::{root_from_proof, tree, Tree};
use crate::unit::{op_id, verify_strict, OpenError, SealError};

const SIG_BATCH_ROOT_CONTEXT: &[u8] = b"mx/v1/sig-batch-root";

/// Opérations d'un lot : de 1 à [`MAX_BATCH_OPS`], donc une première opération et un nombre
/// qui tient sur 32 bits.
struct Batch<'a> {
    first: &'a Operation,
    ops: &'a [Operation],
    size: u32,
}

impl<'a> TryFrom<&'a [Operation]> for Batch<'a> {
    /// Le nombre d'opérations refusé.
    type Error = usize;

    fn try_from(ops: &'a [Operation]) -> Result<Self, usize> {
        match (ops.first(), u32::try_from(ops.len())) {
            (Some(first), Ok(size)) if ops.len() <= MAX_BATCH_OPS => Ok(Self { first, ops, size }),
            _ => Err(ops.len()),
        }
    }
}

impl Batch<'_> {
    fn author(&self) -> PublicKey {
        self.first.author()
    }

    /// Les `OpId` dans l'ordre et l'arbre qu'ils forment ; `Err` porte le premier `OpId` déjà
    /// vu.
    fn commit(&self) -> Result<(Vec<OpId>, Tree), OpId> {
        let mut seen = HashSet::new();
        let ids = self
            .ops
            .iter()
            .map(|op| {
                let id = op_id(op);
                if seen.insert(id) {
                    Ok(id)
                } else {
                    Err(id)
                }
            })
            .collect::<Result<Vec<_>, _>>()?;
        let tree = tree(&ids);
        Ok((ids, tree))
    }
}

fn root_message(size: u32, root: &[u8; 32]) -> Vec<u8> {
    [SIG_BATCH_ROOT_CONTEXT, &size.to_be_bytes(), root].concat()
}

/// Vérifie que tous les auteurs sont le signataire, puis rend l'arbre du lot et la signature
/// de sa racine.
fn sign_batch(batch: &Batch, signer: &impl Signer) -> Result<(Tree, Signature), SealError> {
    let signer_key = signer.public_key();
    if let Some(op) = batch.ops.iter().find(|op| op.author() != signer_key) {
        return Err(SealError::AuthorMismatch {
            author: op.author(),
            signer: signer_key,
        });
    }
    let (_, tree) = batch.commit().map_err(SealError::DuplicateOpId)?;
    let root_signature = signer.sign(&root_message(batch.size, &tree.root));
    Ok((tree, root_signature))
}

/// Scelle de 1 à [`MAX_BATCH_OPS`] opérations de l'auteur du signataire en enveloppe de
/// forme 1 : une signature de la racine de Merkle des `OpId`, dans l'ordre donné.
///
/// # Errors
///
/// [`SealError::BatchSize`] si le lot est vide ou dépasse [`MAX_BATCH_OPS`] ;
/// [`SealError::AuthorMismatch`] si l'auteur d'une opération n'est pas la clé publique du
/// signataire ; [`SealError::DuplicateOpId`] si deux opérations ont le même `OpId`.
pub fn seal_batch(ops: &[Operation], signer: &impl Signer) -> Result<Envelope, SealError> {
    let batch = Batch::try_from(ops).map_err(SealError::BatchSize)?;
    let (_, root_signature) = sign_batch(&batch, signer)?;
    Ok(Envelope::Batch {
        ops: ops.to_vec(),
        root_signature,
    })
}

/// Scelle un lot comme [`seal_batch`], puis en tire l'opération à `position` seule en
/// enveloppe de forme 2 : son chemin d'authentification et la signature de la racine du lot.
///
/// # Errors
///
/// Celles de [`seal_batch`] ; [`SealError::PositionOutOfBatch`] si `position` n'est pas dans
/// le lot.
pub fn seal_batch_proof(
    ops: &[Operation],
    position: u32,
    signer: &impl Signer,
) -> Result<Envelope, SealError> {
    let batch = Batch::try_from(ops).map_err(SealError::BatchSize)?;
    let out_of_batch = SealError::PositionOutOfBatch {
        position,
        batch_size: batch.size,
    };
    let at = usize::try_from(position).ok();
    let Some(op) = at.and_then(|at| ops.get(at)) else {
        return Err(out_of_batch);
    };
    let (tree, root_signature) = sign_batch(&batch, signer)?;
    let Some(siblings) = at.and_then(|at| tree.paths.into_iter().nth(at)) else {
        return Err(out_of_batch);
    };
    Ok(Envelope::BatchProof {
        op: op.clone(),
        position,
        batch_size: batch.size,
        siblings,
        root_signature,
    })
}

/// Ouvre une enveloppe de forme 1 : recalcule les `OpId` et la racine, puis vérifie
/// strictement sa signature sous la clé de l'auteur commun. Chaque opération rendue porte la
/// [`Attestation::BatchProof`] calculée ici, pour être relayée seule sans re-signer.
///
/// # Errors
///
/// [`OpenError::UnsupportedForm`] si l'enveloppe n'est pas un lot entier ;
/// [`OpenError::BatchSize`] pour un lot vide ou de plus de [`MAX_BATCH_OPS`] opérations ;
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
    let batch = Batch::try_from(ops.as_slice()).map_err(OpenError::BatchSize)?;
    let author = batch.author();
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
    let (ids, tree) = batch.commit().map_err(OpenError::DuplicateOpId)?;
    verify_strict(
        author,
        &root_message(batch.size, &tree.root),
        &root_signature,
    )?;
    let batch_size = batch.size;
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

/// Ouvre une enveloppe de forme 2 : recalcule l'`OpId`, remonte le chemin jusqu'à la racine,
/// puis vérifie strictement la signature de cette racine sous la clé de l'auteur. L'attestation
/// rendue est celle reçue : l'opération peut être relayée telle quelle.
///
/// # Errors
///
/// [`OpenError::UnsupportedForm`] si l'enveloppe n'est pas un lot avec preuve ;
/// [`OpenError::InvalidProof`] si N est hors de 1 à [`MAX_BATCH_OPS`], si la position n'est pas
/// dans le lot ou si le nombre de frères n'est pas celui du chemin de (position, N) ;
/// [`OpenError::InvalidPublicKey`] ou [`OpenError::WeakPublicKey`] si la clé de l'auteur est
/// refusée ; [`OpenError::InvalidSignature`] si la signature ne porte pas sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine` pour la racine que donne la preuve.
#[must_use = "une enveloppe non ouverte n'est pas vérifiée"]
pub fn open_proof(envelope: Envelope) -> Result<VerifiedOp, OpenError> {
    let Envelope::BatchProof {
        op,
        position,
        batch_size,
        siblings,
        root_signature,
    } = envelope
    else {
        return Err(OpenError::UnsupportedForm);
    };
    let id = op_id(&op);
    let root =
        root_from_proof(&id, position, batch_size, &siblings).ok_or(OpenError::InvalidProof {
            position,
            batch_size,
            siblings: siblings.len(),
        })?;
    verify_strict(
        op.author(),
        &root_message(batch_size, &root),
        &root_signature,
    )?;
    Ok(VerifiedOp::assume_verified(
        id,
        op,
        Attestation::BatchProof {
            position,
            batch_size,
            siblings,
            root_signature,
        },
    ))
}
