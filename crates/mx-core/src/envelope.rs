use crate::{CodecError, Envelope, Operation, Signature, Value};

const ENVELOPE_VERSION: u64 = 1;
const FORM_UNIT: u64 = 0;
const FORM_BATCH: u64 = 1;
const FORM_BATCH_PROOF: u64 = 2;

impl Envelope {
    /// Forme canonique de la forme 0 : `[1, 0, opération, signature]`, l'opération
    /// imbriquée comme tableau.
    ///
    /// # Errors
    ///
    /// [`CodecError::UnsupportedForm`] pour un lot, dont l'encodage n'est pas pris en charge.
    pub fn encode(&self) -> Result<Vec<u8>, CodecError> {
        match self {
            Self::Unit { op, signature } => Ok(Value::Array(vec![
                Value::Unsigned(ENVELOPE_VERSION),
                Value::Unsigned(FORM_UNIT),
                op.to_value(),
                Value::Bytes(signature.0.to_vec()),
            ])
            .bytes()),
            Self::Batch { .. } => Err(CodecError::UnsupportedForm(FORM_BATCH)),
            Self::BatchProof { .. } => Err(CodecError::UnsupportedForm(FORM_BATCH_PROOF)),
        }
    }

    /// Décode une enveloppe donnée sous sa forme canonique, et sous aucune autre. La version
    /// puis la forme sont jugées avant le reste. Seule la forme 0 se décode.
    ///
    /// # Errors
    ///
    /// Celles de [`Value::decode`] ; [`CodecError::Malformed`] si la valeur lue n'a pas la
    /// forme d'une enveloppe ; [`CodecError::UnsupportedVersion`] ou
    /// [`CodecError::UnsupportedForm`] ; celles de [`Operation::decode`] pour l'opération
    /// imbriquée.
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
        match fields.next() {
            Some(Value::Unsigned(FORM_UNIT)) => {}
            Some(Value::Unsigned(form)) => return Err(CodecError::UnsupportedForm(form)),
            _ => return Err(CodecError::Malformed),
        }
        let (Some(op), Some(Value::Bytes(signature)), None) =
            (fields.next(), fields.next(), fields.next())
        else {
            return Err(CodecError::Malformed);
        };
        Ok(Self::Unit {
            op: Operation::from_value(op)?,
            signature: Signature(signature.try_into().map_err(|_| CodecError::Malformed)?),
        })
    }
}
