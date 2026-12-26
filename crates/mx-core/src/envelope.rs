use alloc::vec;
use alloc::vec::{IntoIter, Vec};

use crate::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, Envelope, Operation,
    Signature, Value,
};

pub(crate) const ENVELOPE_VERSION: u64 = 1;
const FORM_UNIT: u64 = 0;
const FORM_BATCH: u64 = 1;
const FORM_BATCH_PROOF: u64 = 2;
pub(crate) const FORM_COMPRESSED_UNIT: u64 = 3;
pub(crate) const FORM_COMPRESSED_BATCH: u64 = 4;
pub(crate) const FORM_COMPRESSED_PROOF: u64 = 5;

/// Nombre maximal d'opérations d'un lot entier.
pub const MAX_BATCH_OPS: usize = 1_024;

/// Enveloppe décodée sur le fil, sous l'une des six formes (0 à 5) : canoniques (0 à 2) ou
/// compressées (3 à 5). Rien n'y est vérifié.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireEnvelope {
    Canonical(Envelope),
    CompressedUnit(CompressedUnit),
    CompressedBatch(CompressedBatch),
    CompressedProof(CompressedBatchProof),
}

impl WireEnvelope {
    /// Encode l'enveloppe en CBOR canonique.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Canonical(envelope) => envelope.encode(),
            Self::CompressedUnit(unit) => unit.encode(),
            Self::CompressedBatch(batch) => batch.encode(),
            Self::CompressedProof(proof) => proof.encode(),
        }
    }

    /// Décode toute enveloppe sur le fil (formes 0 à 5) en une seule passe CBOR. La version
    /// puis la forme sont jugées avant le reste.
    ///
    /// # Errors
    ///
    /// Celles de [`Envelope::decode`], [`CompressedUnit::decode`], [`CompressedBatch::decode`]
    /// et [`CompressedBatchProof::decode`], [`CodecError::TooDeep`] comprise.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, ENVELOPE_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let (form, fields) = decode_array_and_head(bytes, depth)?;
        match form {
            FORM_UNIT => Envelope::decode_unit(fields).map(Self::Canonical),
            FORM_BATCH => Envelope::decode_batch(fields).map(Self::Canonical),
            FORM_BATCH_PROOF => Envelope::decode_batch_proof(fields).map(Self::Canonical),
            FORM_COMPRESSED_UNIT => CompressedUnit::decode_body(fields).map(Self::CompressedUnit),
            FORM_COMPRESSED_BATCH => {
                CompressedBatch::decode_body(fields).map(Self::CompressedBatch)
            }
            FORM_COMPRESSED_PROOF => {
                CompressedBatchProof::decode_body(fields).map(Self::CompressedProof)
            }
            other => Err(CodecError::UnsupportedForm(other)),
        }
    }
}

impl Envelope {
    /// Forme canonique : `[1, forme, …]`, l'opération imbriquée comme tableau.
    ///
    /// Sérialise les champs publics tels quels, sans revalider les bornes de lot ni la forme
    /// de la preuve (contrairement à [`Envelope::decode`]).
    pub fn encode(&self) -> Vec<u8> {
        let head = |form| vec![Value::Unsigned(ENVELOPE_VERSION), Value::Unsigned(form)];
        let signature = |signature: &Signature| Value::Bytes(signature.0.to_vec());
        let fields = match self {
            Self::Unit { op, signature: sig } => {
                [head(FORM_UNIT), vec![op.to_value(), signature(sig)]]
            }
            Self::Batch {
                ops,
                root_signature,
            } => [
                head(FORM_BATCH),
                vec![
                    Value::Array(ops.iter().map(Operation::to_value).collect()),
                    signature(root_signature),
                ],
            ],
            Self::BatchProof {
                op,
                position,
                batch_size,
                siblings,
                root_signature,
            } => [
                head(FORM_BATCH_PROOF),
                vec![
                    op.to_value(),
                    Value::Unsigned(u64::from(*position)),
                    Value::Unsigned(u64::from(*batch_size)),
                    Value::Array(
                        siblings
                            .iter()
                            .map(|sibling| Value::Bytes(sibling.to_vec()))
                            .collect(),
                    ),
                    signature(root_signature),
                ],
            ],
        };
        Value::Array(fields.concat()).bytes()
    }

    /// Décode une enveloppe donnée sous sa forme canonique, et sous aucune autre. La version
    /// puis la forme sont jugées avant le reste. Les trois formes se décodent.
    ///
    /// Un lot décodé a de 1 à [`MAX_BATCH_OPS`] opérations ; ses auteurs et ses `OpId` ne sont
    /// pas contrôlés ici. Une preuve décodée a une position dans le lot et autant de frères que
    /// le chemin RFC 9162 de (position, N) ; sa racine n'est pas contrôlée ici.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`], [`CodecError::TooDeep`] venant dès quatre conteneurs
    /// dépassés ; [`CodecError::Malformed`] si la valeur lue n'a pas la forme d'une enveloppe ; [`CodecError::UnsupportedVersion`] ou
    /// [`CodecError::UnsupportedForm`] ; [`CodecError::BatchSize`] pour un lot vide ou trop
    /// grand ; [`CodecError::ProofShape`] pour une position hors du lot, un N hors de 1 à
    /// [`MAX_BATCH_OPS`] ou un nombre de frères incohérent ;
    /// celles de [`Operation::decode`] pour les opérations imbriquées.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_within(bytes, ENVELOPE_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, CodecError> {
        let (form, fields) = decode_array_and_head(bytes, depth)?;
        match form {
            FORM_UNIT => Self::decode_unit(fields),
            FORM_BATCH => Self::decode_batch(fields),
            FORM_BATCH_PROOF => Self::decode_batch_proof(fields),
            other => Err(CodecError::UnsupportedForm(other)),
        }
    }

    fn decode_unit(mut fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let (Some(op), Some(Value::Bytes(signature)), None) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(CodecError::Malformed);
        };
        Ok(Self::Unit {
            op: Operation::from_value(op)?,
            signature: signature_from(signature)?,
        })
    }

    fn decode_batch(mut fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let (Some(Value::Array(ops)), Some(Value::Bytes(signature)), None) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(CodecError::Malformed);
        };
        if !(1..=MAX_BATCH_OPS).contains(&ops.len()) {
            return Err(CodecError::BatchSize(ops.len()));
        }
        Ok(Self::Batch {
            ops: ops
                .into_iter()
                .map(Operation::from_value)
                .collect::<Result<_, _>>()?,
            root_signature: signature_from(signature)?,
        })
    }

    fn decode_batch_proof(fields: IntoIter<Value>) -> Result<Self, CodecError> {
        let proof = decode_proof_fields(fields, Operation::from_value)?;
        Ok(Self::BatchProof {
            op: proof.entry,
            position: proof.position,
            batch_size: proof.batch_size,
            siblings: proof.siblings,
            root_signature: proof.root_signature,
        })
    }
}

/// Profondeur de la plus profonde des six formes, le lot entier (`[…, [opération…], …]`, ou
/// ses entrées compressées, avec leurs parents). La forme ne se connaît qu'une fois la valeur
/// lue : tous les décodeurs d'enveloppe la partagent, pour qu'une forme valide confiée à un
/// autre décodeur reste une forme non prise en charge.
pub(crate) const ENVELOPE_DEPTH: usize = 4;

pub(crate) fn decode_array_and_head(
    bytes: &[u8],
    depth: usize,
) -> Result<(u64, IntoIter<Value>), CodecError> {
    let Value::Array(fields) = Value::decode_within(bytes, depth)? else {
        return Err(CodecError::Malformed);
    };
    let mut fields = fields.into_iter();
    match fields.next() {
        Some(Value::Unsigned(ENVELOPE_VERSION)) => {}
        Some(Value::Unsigned(version)) => return Err(CodecError::UnsupportedVersion(version)),
        _ => return Err(CodecError::Malformed),
    }
    let Some(Value::Unsigned(form)) = fields.next() else {
        return Err(CodecError::Malformed);
    };
    Ok((form, fields))
}

pub(crate) struct DecodedProof<T> {
    pub(crate) entry: T,
    pub(crate) position: u32,
    pub(crate) batch_size: u32,
    pub(crate) siblings: Vec<[u8; 32]>,
    pub(crate) root_signature: Signature,
}

pub(crate) fn decode_proof_fields<T>(
    mut fields: IntoIter<Value>,
    parse_entry: impl FnOnce(Value) -> Result<T, CodecError>,
) -> Result<DecodedProof<T>, CodecError> {
    let (
        Some(entry),
        Some(Value::Unsigned(position)),
        Some(Value::Unsigned(batch_size)),
        Some(Value::Array(siblings)),
        Some(Value::Bytes(signature)),
        None,
    ) = (
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
        fields.next(),
    )
    else {
        return Err(CodecError::Malformed);
    };
    let shape_error = CodecError::ProofShape {
        position,
        batch_size,
        siblings: siblings.len(),
    };
    let (Ok(position), Ok(batch_size)) = (u32::try_from(position), u32::try_from(batch_size))
    else {
        return Err(shape_error);
    };
    if proof_path_len(position, batch_size) != Some(siblings.len()) {
        return Err(shape_error);
    }
    let entry = parse_entry(entry)?;
    let siblings = siblings
        .into_iter()
        .map(|sibling| match sibling {
            Value::Bytes(bytes) => bytes.try_into().map_err(|_| CodecError::Malformed),
            _ => Err(CodecError::Malformed),
        })
        .collect::<Result<_, _>>()?;
    let root_signature = signature_from(signature)?;
    Ok(DecodedProof {
        entry,
        position,
        batch_size,
        siblings,
        root_signature,
    })
}

/// Nombre de hachages frères de la preuve d'inclusion RFC 9162 §2.1.3 de la feuille
/// `position` dans un lot de `batch_size` : `None` si `batch_size` est hors de 1 à
/// [`MAX_BATCH_OPS`] ou si `position` n'est pas dans le lot. Seule source de cette règle : le
/// décodage et la vérification des preuves l'appellent toutes deux.
#[must_use]
pub fn proof_path_len(position: u32, batch_size: u32) -> Option<usize> {
    if position >= batch_size || usize::try_from(batch_size).ok()? > MAX_BATCH_OPS {
        return None;
    }
    let (mut position, mut size, mut len) = (position, batch_size, 0_usize);
    while size > 1 {
        // Plus grande puissance de 2 strictement inférieure à `size`.
        let split = size.div_ceil(2).next_power_of_two();
        if position < split {
            size = split;
        } else {
            position = position.checked_sub(split)?;
            size = size.checked_sub(split)?;
        }
        len = len.checked_add(1)?;
    }
    Some(len)
}

pub(crate) fn signature_from(bytes: Vec<u8>) -> Result<Signature, CodecError> {
    Ok(Signature(
        bytes.try_into().map_err(|_| CodecError::Malformed)?,
    ))
}
