use mx_core::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, Envelope, ParentPrefix,
    ShortNameId, Value,
};
use mx_ports::Frame;

const TYPE_ENVELOPE: u8 = 0x00;
const TYPE_PARENTS_REQUEST: u8 = 0x01;
const FORM_COMPRESSED_UNIT: u64 = 3;
const FORM_COMPRESSED_BATCH: u64 = 4;
const FORM_COMPRESSED_PROOF: u64 = 5;

/// Octets d'étiquette de trame d'une trame qui porte une seule enveloppe.
pub const MAX_ENVELOPE_TAG_LEN: usize = 1;

/// Nombre maximal de références (préfixes et identifiants de nom) d'une demande de parents.
pub const MAX_REQUEST_REFS: usize = 8;

/// Opérations et noms qu'un nœud demande à son voisin : de 1 à [`MAX_REQUEST_REFS`]
/// références, chaque liste strictement croissante.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParentsRequest {
    prefixes: Vec<ParentPrefix>,
    names: Vec<ShortNameId>,
}

impl ParentsRequest {
    /// Trie et dédoublonne les références.
    ///
    /// # Errors
    ///
    /// [`FrameError::EmptyRequest`] sans aucune référence ; [`FrameError::TooManyRefs`] au-delà
    /// de [`MAX_REQUEST_REFS`] références distinctes.
    pub fn new(
        mut prefixes: Vec<ParentPrefix>,
        mut names: Vec<ShortNameId>,
    ) -> Result<Self, FrameError> {
        prefixes.sort();
        prefixes.dedup();
        names.sort();
        names.dedup();
        match prefixes.len().saturating_add(names.len()) {
            0 => Err(FrameError::EmptyRequest),
            total if total > MAX_REQUEST_REFS => Err(FrameError::TooManyRefs(total)),
            _ => Ok(Self { prefixes, names }),
        }
    }

    #[must_use]
    pub fn prefixes(&self) -> &[ParentPrefix] {
        &self.prefixes
    }

    #[must_use]
    pub fn names(&self) -> &[ShortNameId] {
        &self.names
    }

    fn encode(&self) -> Result<Vec<u8>, FrameError> {
        let list = |items: Vec<Value>| Value::Array(items);
        let prefixes = list(
            self.prefixes
                .iter()
                .map(|prefix| Value::Bytes(prefix.0.to_vec()))
                .collect(),
        );
        let names = list(
            self.names
                .iter()
                .map(|short| Value::Bytes(short.0.to_vec()))
                .collect(),
        );
        Ok(Value::Array(vec![prefixes, names]).encode()?)
    }

    fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        let Ok(Value::Array(fields)) = Value::decode(bytes) else {
            return Err(FrameError::NonCanonicalRequest);
        };
        let [Value::Array(prefixes), Value::Array(names)] = fields.as_slice() else {
            return Err(FrameError::NonCanonicalRequest);
        };
        let prefixes = fixed_items::<16>(prefixes)?.into_iter().map(ParentPrefix);
        let names = fixed_items::<8>(names)?.into_iter().map(ShortNameId);
        let (prefixes, names): (Vec<_>, Vec<_>) = (prefixes.collect(), names.collect());
        let built = Self::new(prefixes.clone(), names.clone())?;
        if built.prefixes != prefixes || built.names != names {
            return Err(FrameError::NonCanonicalRequest);
        }
        Ok(built)
    }
}

fn fixed_items<const N: usize>(items: &[Value]) -> Result<Vec<[u8; N]>, FrameError> {
    items
        .iter()
        .map(|item| match item {
            Value::Bytes(bytes) => {
                <[u8; N]>::try_from(bytes.as_slice()).map_err(|_| FrameError::NonCanonicalRequest)
            }
            _ => Err(FrameError::NonCanonicalRequest),
        })
        .collect()
}

/// Contenu d'une trame reçue.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameBody {
    Envelope(Envelope),
    CompressedUnit(CompressedUnit),
    CompressedBatch(CompressedBatch),
    CompressedProof(CompressedBatchProof),
    ParentsRequest(ParentsRequest),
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
    #[error("demande de parents sans aucune référence")]
    EmptyRequest,
    #[error("demande de {0} références, au plus {MAX_REQUEST_REFS} permises")]
    TooManyRefs(usize),
    #[error("demande de parents illisible ou non canonique")]
    NonCanonicalRequest,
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

/// Trame qui porte `request` : l'étiquette, puis la demande.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_parents_request_frame(
    request: &ParentsRequest,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    let mut bytes = vec![TYPE_PARENTS_REQUEST];
    bytes.extend(request.encode()?);
    if bytes.len() > budget_bytes {
        return Err(FrameError::TooLarge {
            len: bytes.len(),
            budget: budget_bytes,
        });
    }
    Ok(Frame { bytes })
}

pub(crate) fn encode_compressed_proof_frame(
    proof: &CompressedBatchProof,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    tagged(&proof.encode(), budget_bytes)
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

/// Lit une trame reçue : une enveloppe de l'une des formes 0 à 5, ou une demande de parents.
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
        Some((&TYPE_PARENTS_REQUEST, body)) => {
            Ok(FrameBody::ParentsRequest(ParentsRequest::decode(body)?))
        }
        Some((&other, _)) => Err(FrameError::UnknownType(other)),
    }
}
