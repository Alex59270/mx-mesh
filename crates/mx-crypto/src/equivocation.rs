use core::cmp::Ordering;

use mx_core::{Attestation, DataClass, EquivocationError, EquivocationProof, OpId, Operation};

use crate::batch::root_message;
use crate::merkle::root_from_proof;
use crate::unit::{op_id, signed_message, verify_strict, KeyError, OpenError};

const RESERVED_CELL: &str = "_mx";

/// Refus de vérification d'une preuve d'équivoque.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EquivocationVerifyError {
    #[error(transparent)]
    Proof(#[from] EquivocationError),
    #[error("clé publique refusée : {0}")]
    Key(#[from] KeyError),
    #[error("signature de l'attestation invalide")]
    InvalidSignature,
    #[error(
        "preuve d'inclusion invalide : position {position}, lot de {batch_size}, {siblings} frères"
    )]
    InvalidProof {
        position: u32,
        batch_size: u32,
        siblings: usize,
    },
}

/// Vérification pure d'une preuve d'équivoque, sans accès au DAG ni au `Store`.
pub trait VerifyEquivocation {
    /// Vérifie la preuve comme [`verify_equivocation`].
    ///
    /// # Errors
    ///
    /// Celles de [`verify_equivocation`].
    fn verify(&self) -> Result<(), EquivocationVerifyError>;
}

impl VerifyEquivocation for EquivocationProof {
    fn verify(&self) -> Result<(), EquivocationVerifyError> {
        verify_equivocation(self)
    }
}

/// Vérifie strictement une preuve d'équivoque : deux attestations Ed25519 (unitaire ou lot
/// avec preuve), `OpId` recalculés, ordre canonique et invariants de la paire, sans aucun
/// accès au DAG ni au `Store`.
///
/// # Errors
///
/// [`EquivocationVerifyError::Proof`] si un invariant de la preuve est rompu ;
/// [`EquivocationVerifyError::Key`] si la clé de l'auteur est refusée ;
/// [`EquivocationVerifyError::InvalidSignature`] ou
/// [`EquivocationVerifyError::InvalidProof`] si une attestation ne vérifie pas.
#[must_use = "une preuve non vérifiée ne prouve rien"]
pub fn verify_equivocation(proof: &EquivocationProof) -> Result<(), EquivocationVerifyError> {
    let op_a = proof.op_a();
    let op_b = proof.op_b();
    let id_a = op_id(op_a);
    let id_b = op_id(op_b);
    check_invariants(op_a, op_b, id_a, id_b)?;
    verify_attestation(op_a, proof.attestation_a(), &id_a)?;
    verify_attestation(op_b, proof.attestation_b(), &id_b)?;
    Ok(())
}

fn check_invariants(
    op_a: &Operation,
    op_b: &Operation,
    id_a: OpId,
    id_b: OpId,
) -> Result<(), EquivocationError> {
    match id_a.cmp(&id_b) {
        Ordering::Equal => return Err(EquivocationError::IdenticalOps),
        Ordering::Greater => {
            return Err(EquivocationError::NotCanonicalOrder {
                first: id_a,
                other: id_b,
            });
        }
        Ordering::Less => {}
    }
    if op_a.author() != op_b.author() {
        return Err(EquivocationError::AuthorMismatch {
            first: op_a.author(),
            other: op_b.author(),
        });
    }
    if op_a.id() != op_b.id() {
        return Err(EquivocationError::EntityMismatch {
            first: op_a.id().clone(),
            other: op_b.id().clone(),
        });
    }
    if op_a.class() != DataClass::State {
        return Err(EquivocationError::UnsupportedClass(op_a.class()));
    }
    if op_a.id().cell() == RESERVED_CELL {
        return Err(EquivocationError::ReservedCell);
    }
    if !share_parent_or_double_root(op_a, op_b) {
        return Err(EquivocationError::NoSharedParent);
    }
    Ok(())
}

fn share_parent_or_double_root(op_a: &Operation, op_b: &Operation) -> bool {
    (op_a.parents().is_empty() && op_b.parents().is_empty())
        || op_a
            .parents()
            .iter()
            .any(|parent| op_b.parents().contains(parent))
}

fn verify_attestation(
    op: &Operation,
    attestation: &Attestation,
    id: &OpId,
) -> Result<(), EquivocationVerifyError> {
    match attestation {
        Attestation::Unit(signature) => {
            map_verify(verify_strict(op.author(), &signed_message(id), signature))
        }
        Attestation::BatchProof {
            position,
            batch_size,
            siblings,
            root_signature,
        } => {
            let root = root_from_proof(id, *position, *batch_size, siblings).ok_or(
                EquivocationVerifyError::InvalidProof {
                    position: *position,
                    batch_size: *batch_size,
                    siblings: siblings.len(),
                },
            )?;
            map_verify(verify_strict(
                op.author(),
                &root_message(*batch_size, &root),
                root_signature,
            ))
        }
    }
}

fn map_verify(result: Result<(), OpenError>) -> Result<(), EquivocationVerifyError> {
    result.map_err(|error| match error {
        OpenError::Key(error) => EquivocationVerifyError::Key(error),
        _ => EquivocationVerifyError::InvalidSignature,
    })
}
