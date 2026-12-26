use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use crate::envelope::ENVELOPE_DEPTH;
use crate::{
    Attestation, CodecError, DataClass, EntityName, Envelope, OpId, Operation, PublicKey, Value,
};

const ENVELOPE_VERSION: u64 = 1;
const FORM_UNIT: u64 = 0;
const FORM_BATCH_PROOF: u64 = 2;
const FORM_BATCH: u64 = 1;

/// La paire, puis une enveloppe. Les formes acceptées s'arrêtent à 4 niveaux ; le cinquième
/// laisse lire une entrée de forme 1, pour la refuser comme forme non prise en charge.
const PROOF_DEPTH: usize = 1 + ENVELOPE_DEPTH;

/// Preuve auto-portante d'équivoque : deux opérations `state` distinctes d'un même auteur,
/// sur une même entité hors cellule `_mx`, soit deux racines, soit partageant au moins un
/// parent.
///
/// Une preuve construite ou décodée n'est pas vérifiée : `mx-crypto` recalcule les `OpId`,
/// contrôle l'ordre canonique et les invariants, et vérifie strictement les deux attestations.
/// La paire est allouée à part pour que les actions du moteur restent compactes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EquivocationProof {
    inner: Box<ProofParts>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProofParts {
    op_a: Operation,
    attestation_a: Attestation,
    op_b: Operation,
    attestation_b: Attestation,
}

/// Refus d'une preuve d'équivoque : codec CBOR ou invariant rompu.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EquivocationError {
    #[error("preuve d'équivoque illisible : {0}")]
    Codec(#[from] CodecError),
    #[error("les deux opérations de la preuve sont identiques")]
    IdenticalOps,
    #[error("auteurs différents : {first:?} et {other:?}")]
    AuthorMismatch { first: PublicKey, other: PublicKey },
    #[error("entités différentes : {first:?} et {other:?}")]
    EntityMismatch {
        first: EntityName,
        other: EntityName,
    },
    #[error("classe {0:?} refusée : une preuve ne porte que sur des opérations state")]
    UnsupportedClass(DataClass),
    #[error("opération dans la cellule réservée _mx")]
    ReservedCell,
    #[error("aucun parent commun et pas deux racines")]
    NoSharedParent,
    #[error("ordre non canonique : op_a ({first:?}) doit précéder op_b ({other:?})")]
    NotCanonicalOrder { first: OpId, other: OpId },
}

impl EquivocationProof {
    /// Assemble une preuve à partir de ses deux entrées, sans vérifier ni l'ordre canonique
    /// ni les signatures.
    #[must_use]
    pub fn new(
        op_a: Operation,
        attestation_a: Attestation,
        op_b: Operation,
        attestation_b: Attestation,
    ) -> Self {
        Self {
            inner: Box::new(ProofParts {
                op_a,
                attestation_a,
                op_b,
                attestation_b,
            }),
        }
    }

    /// Opération d'`OpId` le plus petit des deux.
    #[must_use]
    pub fn op_a(&self) -> &Operation {
        &self.inner.op_a
    }

    #[must_use]
    pub fn attestation_a(&self) -> &Attestation {
        &self.inner.attestation_a
    }

    /// Opération d'`OpId` le plus grand des deux.
    #[must_use]
    pub fn op_b(&self) -> &Operation {
        &self.inner.op_b
    }

    #[must_use]
    pub fn attestation_b(&self) -> &Attestation {
        &self.inner.attestation_b
    }

    /// Tableau CBOR canonique de deux enveloppes (formes 0 ou 2), une par opération, dans
    /// l'ordre de la paire.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        Value::Array(vec![
            entry_value(self.op_a(), self.attestation_a()),
            entry_value(self.op_b(), self.attestation_b()),
        ])
        .bytes()
    }

    /// Décode une preuve donnée sous sa forme canonique, et sous aucune autre.
    ///
    /// # Errors
    ///
    /// [`EquivocationError::Codec`] pour des octets non canoniques, en trop, mal formés ou
    /// emboîtés au-delà de cinq conteneurs,
    /// une entrée qui n'est pas une enveloppe valide, ou une entrée de forme 1 (lot entier)
    /// alors qu'une attestation est de forme 0 ou 2.
    pub fn decode(bytes: &[u8]) -> Result<Self, EquivocationError> {
        Self::decode_within(bytes, PROOF_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, EquivocationError> {
        let Value::Array(entries) = Value::decode_within(bytes, depth)? else {
            return Err(CodecError::Malformed.into());
        };
        let Ok([entry_a, entry_b]) = <[Value; 2]>::try_from(entries) else {
            return Err(CodecError::Malformed.into());
        };
        let (op_a, attestation_a) = decode_entry(entry_a, depth)?;
        let (op_b, attestation_b) = decode_entry(entry_b, depth)?;
        Ok(Self::new(op_a, attestation_a, op_b, attestation_b))
    }
}

fn entry_value(op: &Operation, attestation: &Attestation) -> Value {
    match attestation {
        Attestation::Unit(signature) => Value::Array(vec![
            Value::Unsigned(ENVELOPE_VERSION),
            Value::Unsigned(FORM_UNIT),
            op.to_value(),
            Value::Bytes(signature.0.to_vec()),
        ]),
        Attestation::BatchProof {
            position,
            batch_size,
            siblings,
            root_signature,
        } => Value::Array(vec![
            Value::Unsigned(ENVELOPE_VERSION),
            Value::Unsigned(FORM_BATCH_PROOF),
            op.to_value(),
            Value::Unsigned(u64::from(*position)),
            Value::Unsigned(u64::from(*batch_size)),
            Value::Array(
                siblings
                    .iter()
                    .map(|sibling| Value::Bytes(sibling.to_vec()))
                    .collect(),
            ),
            Value::Bytes(root_signature.0.to_vec()),
        ]),
    }
}

fn decode_entry(value: Value, depth: usize) -> Result<(Operation, Attestation), EquivocationError> {
    let bytes = value.encode()?;
    match Envelope::decode_within(&bytes, depth)? {
        Envelope::Unit { op, signature } => Ok((op, Attestation::Unit(signature))),
        Envelope::BatchProof {
            op,
            position,
            batch_size,
            siblings,
            root_signature,
        } => Ok((
            op,
            Attestation::BatchProof {
                position,
                batch_size,
                siblings,
                root_signature,
            },
        )),
        Envelope::Batch { .. } => Err(CodecError::UnsupportedForm(FORM_BATCH).into()),
    }
}
