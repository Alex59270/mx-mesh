use alloc::vec;
use alloc::vec::Vec;

use mx_core::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, CustodyAck, CustodyAckError,
    Envelope, ParentPrefix, ShortNameId, Value, WireEnvelope,
};
use mx_ports::Frame;
use mx_sched::{
    MAX_COMPOSITE_ITEMS, TYPE_COMPOSITE, TYPE_CUSTODY_ACK, TYPE_ENVELOPE, TYPE_PARENTS_REQUEST,
};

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
    CustodyAck(CustodyAck),
    /// Plusieurs éléments unitaires, dans l'ordre de la trame composite.
    Composite(Vec<FrameBody>),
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
    #[error("accusé de garde refusé : {0}")]
    CustodyAck(#[from] CustodyAckError),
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
    #[error("trame composite sans élément")]
    EmptyComposite,
    #[error("trame composite de {0} éléments, au plus {MAX_COMPOSITE_ITEMS} permises")]
    TooManyCompositeItems(usize),
    #[error("trame composite tronquée")]
    TruncatedComposite,
    #[error("trame composite imbriquée dans une trame composite")]
    NestedComposite,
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
    let body = encode_parents_request_body(request, budget_bytes)?;
    let mut bytes = vec![TYPE_PARENTS_REQUEST];
    bytes.extend(body);
    Ok(Frame { bytes })
}

pub(crate) fn encode_parents_request_body(
    request: &ParentsRequest,
    budget_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
    let body = request.encode()?;
    check_tagged_len(body.len(), budget_bytes)?;
    Ok(body)
}

/// Trame qui porte `ack` : l'étiquette, puis l'accusé canonique.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_custody_ack_frame(
    ack: &CustodyAck,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    let body = ack.encode();
    check_tagged_len(body.len(), budget_bytes)?;
    let mut bytes = vec![TYPE_CUSTODY_ACK];
    bytes.extend(body);
    Ok(Frame { bytes })
}

fn body_parts(body: &FrameBody) -> Result<(u8, Vec<u8>), FrameError> {
    match body {
        FrameBody::Envelope(envelope) => Ok((TYPE_ENVELOPE, envelope.encode())),
        FrameBody::CompressedUnit(unit) => Ok((TYPE_ENVELOPE, unit.encode())),
        FrameBody::CompressedBatch(batch) => Ok((TYPE_ENVELOPE, batch.encode())),
        FrameBody::CompressedProof(proof) => Ok((TYPE_ENVELOPE, proof.encode())),
        FrameBody::ParentsRequest(request) => Ok((TYPE_PARENTS_REQUEST, request.encode()?)),
        FrameBody::CustodyAck(ack) => Ok((TYPE_CUSTODY_ACK, ack.encode())),
        FrameBody::Composite(_) => Err(FrameError::NestedComposite),
    }
}

/// Trame simple d'un élément décodé : son type, puis son corps réencodé.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes` ; [`FrameError::NestedComposite`]
/// pour un élément composite.
pub fn encode_frame_body(body: &FrameBody, budget_bytes: usize) -> Result<Frame, FrameError> {
    let (tag, encoded) = body_parts(body)?;
    check_tagged_len(encoded.len(), budget_bytes)?;
    let mut bytes = vec![tag];
    bytes.extend(encoded);
    Ok(Frame { bytes })
}

pub(crate) fn check_tagged_len(body_len: usize, budget_bytes: usize) -> Result<(), FrameError> {
    let len = body_len.saturating_add(1);
    if len > budget_bytes {
        return Err(FrameError::TooLarge {
            len,
            budget: budget_bytes,
        });
    }
    Ok(())
}

pub(crate) fn tagged(body: &[u8], budget_bytes: usize) -> Result<Frame, FrameError> {
    check_tagged_len(body.len(), budget_bytes)?;
    let mut bytes = vec![TYPE_ENVELOPE];
    bytes.extend(body);
    Ok(Frame { bytes })
}

/// Lit une trame reçue et rend son contenu, selon son étiquette :
///
/// - `00` : une enveloppe canonique ou compressée, de l'une des formes 0 à 5 ;
/// - `01` : une demande de parents ([`ParentsRequest`]) ;
/// - `02` : une trame composite ([`FrameBody::Composite`]) de 1 à 8 éléments unitaires
///   (enveloppe, demande de parents ou accusé de garde) ;
/// - `03` : un accusé de garde ([`FrameBody::CustodyAck`]).
///
/// # Errors
///
/// [`FrameError::Empty`] pour une trame sans octet ; [`FrameError::UnknownType`] pour un type
/// de trame ou d'élément composite que cette version ne définit pas ; [`FrameError::Envelope`]
/// si l'enveloppe n'est pas canonique ou illisible ; [`FrameError::CustodyAck`] si l'accusé de
/// garde est illisible, non canonique ou viole ses règles de forme ; [`FrameError::EmptyRequest`],
/// [`FrameError::TooManyRefs`] ou [`FrameError::NonCanonicalRequest`] pour une demande de
/// parents invalide ; [`FrameError::EmptyComposite`], [`FrameError::TooManyCompositeItems`],
/// [`FrameError::TruncatedComposite`] ou [`FrameError::NestedComposite`] pour une trame
/// composite invalide.
pub fn decode_frame(frame: &Frame) -> Result<FrameBody, FrameError> {
    match frame.bytes.split_first() {
        None => Err(FrameError::Empty),
        Some((&TYPE_ENVELOPE, body)) => decode_envelope_body(body),
        Some((&TYPE_COMPOSITE, body)) => decode_composite(body),
        Some((&TYPE_PARENTS_REQUEST, body)) => {
            Ok(FrameBody::ParentsRequest(ParentsRequest::decode(body)?))
        }
        Some((&TYPE_CUSTODY_ACK, body)) => Ok(FrameBody::CustodyAck(CustodyAck::decode(body)?)),
        Some((&other, _)) => Err(FrameError::UnknownType(other)),
    }
}

fn decode_envelope_body(body: &[u8]) -> Result<FrameBody, FrameError> {
    Ok(match WireEnvelope::decode(body)? {
        WireEnvelope::Canonical(envelope) => FrameBody::Envelope(envelope),
        WireEnvelope::CompressedUnit(unit) => FrameBody::CompressedUnit(unit),
        WireEnvelope::CompressedBatch(batch) => FrameBody::CompressedBatch(batch),
        WireEnvelope::CompressedProof(proof) => FrameBody::CompressedProof(proof),
    })
}

fn decode_composite(body: &[u8]) -> Result<FrameBody, FrameError> {
    if body.is_empty() {
        return Err(FrameError::EmptyComposite);
    }
    let mut items = Vec::new();
    let mut rest = body;
    while !rest.is_empty() {
        if items.len() >= MAX_COMPOSITE_ITEMS {
            return Err(FrameError::TooManyCompositeItems(
                items.len().saturating_add(1),
            ));
        }
        let Some((&tag, after_tag)) = rest.split_first() else {
            return Err(FrameError::TruncatedComposite);
        };
        let [high, low, after_len @ ..] = after_tag else {
            return Err(FrameError::TruncatedComposite);
        };
        let len = usize::from(u16::from_be_bytes([*high, *low]));
        let (item, remaining) = after_len
            .split_at_checked(len)
            .ok_or(FrameError::TruncatedComposite)?;
        rest = remaining;
        if tag == TYPE_COMPOSITE {
            return Err(FrameError::NestedComposite);
        }
        let decoded = match tag {
            TYPE_ENVELOPE => decode_envelope_body(item)?,
            TYPE_PARENTS_REQUEST => FrameBody::ParentsRequest(ParentsRequest::decode(item)?),
            TYPE_CUSTODY_ACK => FrameBody::CustodyAck(CustodyAck::decode(item)?),
            other => return Err(FrameError::UnknownType(other)),
        };
        items.push(decoded);
    }
    Ok(FrameBody::Composite(items))
}
