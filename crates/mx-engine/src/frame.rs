use alloc::borrow::ToOwned;
use alloc::vec;
use alloc::vec::Vec;

use mx_core::{
    CodecError, CompressedBatch, CompressedBatchProof, CompressedUnit, CustodyAck, CustodyAckError,
    EntityName, Envelope, NameError, ParentPrefix, ShortNameId, Value, WireEnvelope,
};
use mx_crypto::name_short_id;
use mx_ports::{Frame, SyncMessage};
use mx_registry::RegistryFingerprint;
use mx_sched::{
    MAX_COMPOSITE_ITEMS, TYPE_COMPOSITE, TYPE_CUSTODY_ACK, TYPE_ENVELOPE, TYPE_NAME_HINT,
    TYPE_PARENTS_REQUEST, TYPE_REGISTRY_FINGERPRINT, TYPE_SYNC,
};

/// Octets d'étiquette de trame d'une trame qui porte une seule enveloppe.
pub const MAX_ENVELOPE_TAG_LEN: usize = 1;

/// Nombre maximal de références (préfixes et identifiants de nom) d'une demande de parents.
pub const MAX_REQUEST_REFS: usize = 8;

/// La paire des listes, puis chaque liste de références.
const PARENTS_REQUEST_DEPTH: usize = 2;

/// La paire de l'identifiant court et du nom.
const NAME_HINT_DEPTH: usize = 1;

/// L'empreinte est une chaîne d'octets seule.
const FINGERPRINT_DEPTH: usize = 0;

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
        mx_core::sort::sort(&mut prefixes);
        prefixes.dedup();
        mx_core::sort::sort(&mut names);
        names.dedup();
        match prefixes.len().saturating_add(names.len()) {
            0 => Err(FrameError::EmptyRequest),
            total if total > MAX_REQUEST_REFS => Err(FrameError::TooManyRefs(total)),
            _ => Ok(Self { prefixes, names }),
        }
    }

    fn len(&self) -> usize {
        self.prefixes.len().saturating_add(self.names.len())
    }

    /// Prend de `other` les références que `self` ne porte pas, tant qu'il lui reste de la place,
    /// et rend celles qui ne tiennent pas.
    #[must_use]
    pub(crate) fn absorb(&mut self, other: Self) -> Option<Self> {
        let mut left = Self {
            prefixes: Vec::new(),
            names: Vec::new(),
        };
        for prefix in other.prefixes {
            if let Err(at) = self.prefixes.binary_search(&prefix) {
                if self.len() < MAX_REQUEST_REFS {
                    self.prefixes.insert(at, prefix);
                } else {
                    left.prefixes.push(prefix);
                }
            }
        }
        for name in other.names {
            if let Err(at) = self.names.binary_search(&name) {
                if self.len() < MAX_REQUEST_REFS {
                    self.names.insert(at, name);
                } else {
                    left.names.push(name);
                }
            }
        }
        (left.len() > 0).then_some(left)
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
        Self::decode_within(bytes, PARENTS_REQUEST_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, FrameError> {
        let Ok(Value::Array(fields)) = Value::decode_within(bytes, depth) else {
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

/// Refus d'un indice de nom mal formé ou incohérent.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum NameHintError {
    #[error("indice de nom illisible ou non canonique")]
    Malformed,
    #[error("nom invalide dans un indice de nom : {0}")]
    Name(#[from] NameError),
    #[error(
        "indice de nom incohérent : l'identifiant court {claimed:?} ne correspond pas au nom \
         {name:?}, d'identifiant court {computed:?}"
    )]
    Mismatch {
        claimed: ShortNameId,
        computed: ShortNameId,
        name: EntityName,
    },
}

/// Indice de nom auto-certifiant : un identifiant court et le nom complet dont il est l'empreinte.
///
/// Invariant, vérifié à la construction comme au décodage : l'identifiant court est celui que
/// [`mx_crypto::name_short_id`] calcule sur le nom complet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameHint {
    short: ShortNameId,
    name: EntityName,
}

impl NameHint {
    /// Construit un indice en vérifiant que `short` est l'identifiant court de `name`.
    ///
    /// # Errors
    ///
    /// [`NameHintError::Mismatch`] si les deux diffèrent.
    pub fn new(short: ShortNameId, name: EntityName) -> Result<Self, NameHintError> {
        let computed = name_short_id(&name);
        if short != computed {
            return Err(NameHintError::Mismatch {
                claimed: short,
                computed,
                name,
            });
        }
        Ok(Self { short, name })
    }

    #[must_use]
    pub fn short(&self) -> ShortNameId {
        self.short
    }

    #[must_use]
    pub fn name(&self) -> &EntityName {
        &self.name
    }

    /// Encodage CBOR canonique de l'indice : `array(2)` `[bstr(8), tstr]`.
    ///
    /// # Errors
    ///
    /// [`FrameError::Envelope`] si la valeur dépasse la profondeur maximale, ce qui ne peut
    /// arriver pour un indice.
    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        Ok(Value::Array(vec![
            Value::Bytes(self.short.0.to_vec()),
            Value::Text(self.name.as_str().to_owned()),
        ])
        .encode()?)
    }

    /// Décode un indice sous sa forme canonique et vérifie son identifiant court.
    ///
    /// # Errors
    ///
    /// [`NameHintError::Malformed`] si les octets ne sont pas un `array(2)` canonique
    /// `[bstr(8), tstr]` ; [`NameHintError::Name`] si le texte n'est pas un nom d'entité
    /// valide ; [`NameHintError::Mismatch`] si l'identifiant court ne correspond pas au nom.
    pub fn decode(bytes: &[u8]) -> Result<Self, NameHintError> {
        Self::decode_within(bytes, NAME_HINT_DEPTH)
    }

    pub(crate) fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, NameHintError> {
        let Ok(Value::Array(fields)) = Value::decode_within(bytes, depth) else {
            return Err(NameHintError::Malformed);
        };
        let [Value::Bytes(short), Value::Text(name)] = fields.as_slice() else {
            return Err(NameHintError::Malformed);
        };
        let short = ShortNameId(
            <[u8; 8]>::try_from(short.as_slice()).map_err(|_| NameHintError::Malformed)?,
        );
        let name = name.parse()?;
        Self::new(short, name)
    }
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
    NameHint(NameHint),
    /// Empreinte du registre de l'émetteur, en vue de l'amorçage du lien.
    RegistryFingerprint(RegistryFingerprint),
    /// Message de réconciliation de l'émetteur ; ses octets portent l'étiquette `06`.
    Sync(SyncMessage),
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
    #[error("indice de nom refusé : {0}")]
    NameHint(#[from] NameHintError),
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
    #[error("empreinte du registre illisible ou non canonique")]
    MalformedFingerprint,
    #[error("message de réconciliation illisible ou non canonique")]
    MalformedSync,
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

pub(crate) fn encode_name_hint_body(
    hint: &NameHint,
    budget_bytes: usize,
) -> Result<Vec<u8>, FrameError> {
    let body = hint.encode()?;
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

/// Trame qui porte `hint` : l'étiquette, puis l'indice canonique.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_name_hint_frame(hint: &NameHint, budget_bytes: usize) -> Result<Frame, FrameError> {
    let body = encode_name_hint_body(hint, budget_bytes)?;
    let mut bytes = vec![TYPE_NAME_HINT];
    bytes.extend(body);
    Ok(Frame { bytes })
}

/// Trame qui porte `fingerprint` : l'étiquette, puis l'empreinte en CBOR canonique.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_registry_fingerprint_frame(
    fingerprint: &RegistryFingerprint,
    budget_bytes: usize,
) -> Result<Frame, FrameError> {
    let body = encode_fingerprint_body(fingerprint)?;
    check_tagged_len(body.len(), budget_bytes)?;
    let mut bytes = vec![TYPE_REGISTRY_FINGERPRINT];
    bytes.extend(body);
    Ok(Frame { bytes })
}

/// Trame qui porte `message` : ses octets portent déjà l'étiquette `06`.
///
/// # Errors
///
/// [`FrameError::TooLarge`] si la trame dépasse `budget_bytes`.
pub fn encode_sync_frame(message: &SyncMessage, budget_bytes: usize) -> Result<Frame, FrameError> {
    let len = message.bytes.len();
    if len > budget_bytes {
        return Err(FrameError::TooLarge {
            len,
            budget: budget_bytes,
        });
    }
    Ok(Frame {
        bytes: message.bytes.clone(),
    })
}

fn decode_sync_body(body: &[u8]) -> Result<FrameBody, FrameError> {
    Ok(FrameBody::Sync(sync_message(body)?))
}

pub(crate) fn sync_message(body: &[u8]) -> Result<SyncMessage, FrameError> {
    let message = SyncMessage {
        bytes: [&[TYPE_SYNC][..], body].concat(),
    };
    mx_sync::message_priority(&message).map_err(|_| FrameError::MalformedSync)?;
    Ok(message)
}

fn encode_fingerprint_body(fingerprint: &RegistryFingerprint) -> Result<Vec<u8>, FrameError> {
    Value::Bytes(fingerprint.as_bytes().to_vec())
        .encode()
        .map_err(|_| FrameError::MalformedFingerprint)
}

fn decode_fingerprint_body(bytes: &[u8]) -> Result<RegistryFingerprint, FrameError> {
    decode_fingerprint_within(bytes, FINGERPRINT_DEPTH)
}

pub(crate) fn decode_fingerprint_within(
    bytes: &[u8],
    depth: usize,
) -> Result<RegistryFingerprint, FrameError> {
    let Ok(Value::Bytes(raw)) = Value::decode_within(bytes, depth) else {
        return Err(FrameError::MalformedFingerprint);
    };
    let array =
        <[u8; 32]>::try_from(raw.as_slice()).map_err(|_| FrameError::MalformedFingerprint)?;
    Ok(RegistryFingerprint::new(array))
}

fn body_parts(body: &FrameBody) -> Result<(u8, Vec<u8>), FrameError> {
    match body {
        FrameBody::Envelope(envelope) => Ok((TYPE_ENVELOPE, envelope.encode())),
        FrameBody::CompressedUnit(unit) => Ok((TYPE_ENVELOPE, unit.encode())),
        FrameBody::CompressedBatch(batch) => Ok((TYPE_ENVELOPE, batch.encode())),
        FrameBody::CompressedProof(proof) => Ok((TYPE_ENVELOPE, proof.encode())),
        FrameBody::ParentsRequest(request) => Ok((TYPE_PARENTS_REQUEST, request.encode()?)),
        FrameBody::CustodyAck(ack) => Ok((TYPE_CUSTODY_ACK, ack.encode())),
        FrameBody::NameHint(hint) => Ok((TYPE_NAME_HINT, hint.encode()?)),
        FrameBody::RegistryFingerprint(fingerprint) => Ok((
            TYPE_REGISTRY_FINGERPRINT,
            encode_fingerprint_body(fingerprint)?,
        )),
        FrameBody::Sync(message) => Ok((
            TYPE_SYNC,
            message.bytes.get(1..).unwrap_or_default().to_vec(),
        )),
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
///   (enveloppe, demande de parents, accusé de garde, indice de nom ou empreinte du
///   registre) ;
/// - `03` : un accusé de garde ([`FrameBody::CustodyAck`]) ;
/// - `04` : un indice de nom ([`FrameBody::NameHint`]) ;
/// - `05` : une empreinte du registre ([`FrameBody::RegistryFingerprint`]) ;
/// - `06` : un message de réconciliation ([`FrameBody::Sync`]).
///
/// `07` à `ff` ne sont pas définis : une trame de ces types est refusée.
///
/// # Errors
///
/// [`FrameError::Empty`] pour une trame sans octet ; [`FrameError::UnknownType`] pour un type
/// de trame ou d'élément composite que cette version ne définit pas ; [`FrameError::Envelope`]
/// si l'enveloppe n'est pas canonique ou illisible ; [`FrameError::CustodyAck`] si l'accusé de
/// garde est illisible, non canonique ou viole ses règles de forme ; [`FrameError::NameHint`] si
/// un indice de nom est illisible, non canonique, invalide ou incohérent ;
/// [`FrameError::EmptyRequest`], [`FrameError::TooManyRefs`] ou
/// [`FrameError::NonCanonicalRequest`] pour une demande de parents invalide ;
/// [`FrameError::EmptyComposite`], [`FrameError::TooManyCompositeItems`],
/// [`FrameError::TruncatedComposite`] ou [`FrameError::NestedComposite`] pour une trame
/// composite invalide ; [`FrameError::MalformedFingerprint`] pour une empreinte du registre
/// illisible, non canonique ou de mauvaise longueur ; [`FrameError::MalformedSync`] pour un message
/// de réconciliation illisible ou non canonique.
pub fn decode_frame(frame: &Frame) -> Result<FrameBody, FrameError> {
    match frame.bytes.split_first() {
        None => Err(FrameError::Empty),
        Some((&TYPE_ENVELOPE, body)) => decode_envelope_body(body),
        Some((&TYPE_COMPOSITE, body)) => decode_composite(body),
        Some((&TYPE_PARENTS_REQUEST, body)) => {
            Ok(FrameBody::ParentsRequest(ParentsRequest::decode(body)?))
        }
        Some((&TYPE_CUSTODY_ACK, body)) => Ok(FrameBody::CustodyAck(CustodyAck::decode(body)?)),
        Some((&TYPE_NAME_HINT, body)) => Ok(FrameBody::NameHint(NameHint::decode(body)?)),
        Some((&TYPE_REGISTRY_FINGERPRINT, body)) => Ok(FrameBody::RegistryFingerprint(
            decode_fingerprint_body(body)?,
        )),
        Some((&TYPE_SYNC, body)) => decode_sync_body(body),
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

/// Premier élément d'un corps composite : type, corps non décodé, octets restants.
pub(crate) fn split_composite_item(rest: &[u8]) -> Result<(u8, &[u8], &[u8]), FrameError> {
    let [tag, high, low, after_len @ ..] = rest else {
        return Err(FrameError::TruncatedComposite);
    };
    let len = usize::from(u16::from_be_bytes([*high, *low]));
    let (item, remaining) = after_len
        .split_at_checked(len)
        .ok_or(FrameError::TruncatedComposite)?;
    Ok((*tag, item, remaining))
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
        let (tag, item, remaining) = split_composite_item(rest)?;
        rest = remaining;
        if tag == TYPE_COMPOSITE {
            return Err(FrameError::NestedComposite);
        }
        let decoded = match tag {
            TYPE_ENVELOPE => decode_envelope_body(item)?,
            TYPE_PARENTS_REQUEST => FrameBody::ParentsRequest(ParentsRequest::decode(item)?),
            TYPE_CUSTODY_ACK => FrameBody::CustodyAck(CustodyAck::decode(item)?),
            TYPE_NAME_HINT => FrameBody::NameHint(NameHint::decode(item)?),
            TYPE_REGISTRY_FINGERPRINT => {
                FrameBody::RegistryFingerprint(decode_fingerprint_body(item)?)
            }
            TYPE_SYNC => decode_sync_body(item)?,
            other => return Err(FrameError::UnknownType(other)),
        };
        items.push(decoded);
    }
    Ok(FrameBody::Composite(items))
}
