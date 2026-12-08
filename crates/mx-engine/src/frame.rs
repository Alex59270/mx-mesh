use mx_core::{CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, Envelope};
use mx_ports::Frame;

const TYPE_ENVELOPE: u8 = 0x00;
const FORM_COMPRESSED_UNIT: u64 = 3;
const FORM_COMPRESSED_BATCH: u64 = 4;
const FORM_COMPRESSED_PROOF: u64 = 5;

/// Octets d'étiquette de trame d'une trame qui porte une seule enveloppe.
pub const MAX_ENVELOPE_TAG_LEN: usize = 1;

/// Contenu d'une trame reçue.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameBody {
    Envelope(Envelope),
    CompressedUnit(CompressedUnit),
    CompressedBatch(CompressedBatch),
    CompressedProof(CompressedBatchProof),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FrameError {
    #[error("trame vide")]
    Empty,
    #[error("type de trame inconnu : {0:#04x}")]
    UnknownType(u8),
    #[error("enveloppe de la trame refusée : {0}")]
    Envelope(#[from] CodecError),
    #[error("trame de {len} octets, le budget est de {budget}")]
    TooLarge {
        /// Taille de la trame, en octets.
        len: usize,
        /// Budget de trame, en octets.
        budget: usize,
    },
}

/// Trame qui porte `envelope` seule : l'étiquette, puis l'enveloppe canonique.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_envelope_frame(
    envelope: &Envelope,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    tagged(&envelope.encode(), budget_bytes)
}

/// Trame qui porte `unit` seule : l'étiquette, puis la forme 3.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_compressed_frame(
    unit: &CompressedUnit,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    tagged(&unit.encode(), budget_bytes)
}

fn tagged(body: &[u8], budget_bytes: usize) -> Result<Frame, FrameError> {
    let mut bytes = vec![TYPE_ENVELOPE];
    bytes.extend(body);
    if bytes.len() > budget_bytes {
        return Err(FrameError::TooLarge {
            len: bytes.len(),
            budget: budget_bytes,
        });
    }
    Ok(Frame { bytes })
}

/// Lit une trame reçue : une enveloppe de l'une des formes 0 à 5.
///
/// # Errors
///
/// [`FrameError::Empty`] pour une trame sans octet ; [`FrameError::UnknownType`] pour un type
/// que cette version ne définit pas ; [`FrameError::Envelope`] si l'enveloppe n'est pas
/// canonique.
pub fn decode_frame(frame: &Frame) -> Result<FrameBody, FrameError> {
    match frame.bytes.split_first() {
        None => Err(FrameError::Empty),
        Some((&TYPE_ENVELOPE, body)) => match Envelope::decode(body) {
            Ok(envelope) => Ok(FrameBody::Envelope(envelope)),
            Err(CodecError::UnsupportedForm(FORM_COMPRESSED_UNIT)) => {
                Ok(FrameBody::CompressedUnit(CompressedUnit::decode(body)?))
            }
            Err(CodecError::UnsupportedForm(FORM_COMPRESSED_BATCH)) => {
                Ok(FrameBody::CompressedBatch(CompressedBatch::decode(body)?))
            }
            Err(CodecError::UnsupportedForm(FORM_COMPRESSED_PROOF)) => Ok(
                FrameBody::CompressedProof(CompressedBatchProof::decode(body)?),
            ),
            Err(error) => Err(error.into()),
        },
        Some((&other, _)) => Err(FrameError::UnknownType(other)),
    }
}
