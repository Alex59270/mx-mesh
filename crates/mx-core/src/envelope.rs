use crate::{CodecError, Envelope, Operation, Signature, Value};

const ENVELOPE_VERSION: u64 = 1;
const FORM_UNIT: u64 = 0;
const FORM_BATCH: u64 = 1;
const FORM_BATCH_PROOF: u64 = 2;

/// Nombre maximal d'opérations d'un lot entier.
pub const MAX_BATCH_OPS: usize = 1_024;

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
    /// Celles de [`Value::decode`] ; [`CodecError::Malformed`] si la valeur lue n'a pas la
    /// forme d'une enveloppe ; [`CodecError::UnsupportedVersion`] ou
    /// [`CodecError::UnsupportedForm`] ; [`CodecError::BatchSize`] pour un lot vide ou trop
    /// grand ; [`CodecError::ProofShape`] pour une position hors du lot, un N hors de 1 à
    /// [`MAX_BATCH_OPS`] ou un nombre de frères incohérent ;
    /// celles de [`Operation::decode`] pour les opérations imbriquées.
    pub fn decode(bytes: &[u8]) -> Result<Self, CodecError> {
        let Value::Array(fields) = Value::decode(bytes)? else {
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
        match form {
            FORM_UNIT => {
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
            FORM_BATCH => {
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
            FORM_BATCH_PROOF => {
                let (
                    Some(op),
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
                let (Ok(position), Ok(batch_size)) =
                    (u32::try_from(position), u32::try_from(batch_size))
                else {
                    return Err(shape_error);
                };
                if proof_path_len(position, batch_size) != Some(siblings.len()) {
                    return Err(shape_error);
                }
                Ok(Self::BatchProof {
                    op: Operation::from_value(op)?,
                    position,
                    batch_size,
                    siblings: siblings
                        .into_iter()
                        .map(|sibling| match sibling {
                            Value::Bytes(bytes) => {
                                bytes.try_into().map_err(|_| CodecError::Malformed)
                            }
                            _ => Err(CodecError::Malformed),
                        })
                        .collect::<Result<_, _>>()?,
                    root_signature: signature_from(signature)?,
                })
            }
            other => Err(CodecError::UnsupportedForm(other)),
        }
    }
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

fn signature_from(bytes: Vec<u8>) -> Result<Signature, CodecError> {
    Ok(Signature(
        bytes.try_into().map_err(|_| CodecError::Malformed)?,
    ))
}
