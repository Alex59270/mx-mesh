use mx_core::{CodecError, Envelope};
use mx_ports::Frame;

const TYPE_ENVELOPE: u8 = 0x00;

/// Octets d'étiquette de trame d'une trame qui porte une seule enveloppe.
pub const MAX_ENVELOPE_TAG_LEN: usize = 1;

/// Contenu d'une trame reçue.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameBody {
    Envelope(Envelope),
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
}

/// Trame qui porte `envelope` seule : l'étiquette, puis l'enveloppe canonique.
#[must_use]
pub fn encode_envelope_frame(envelope: &Envelope) -> Frame {
    let mut bytes = vec![TYPE_ENVELOPE];
    bytes.extend(envelope.encode());
    Frame { bytes }
}

/// Lit une trame reçue.
///
/// # Errors
///
/// [`FrameError::Empty`] pour une trame sans octet ; [`FrameError::UnknownType`] pour un type
/// que cette version ne définit pas ; [`FrameError::Envelope`] si l'enveloppe n'est pas
/// canonique.
pub fn decode_frame(frame: &Frame) -> Result<FrameBody, FrameError> {
    match frame.bytes.split_first() {
        None => Err(FrameError::Empty),
        Some((&TYPE_ENVELOPE, envelope)) => Ok(FrameBody::Envelope(Envelope::decode(envelope)?)),
        Some((&other, _)) => Err(FrameError::UnknownType(other)),
    }
}
