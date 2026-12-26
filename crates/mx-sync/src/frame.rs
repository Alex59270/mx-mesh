use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, OpId, Priority, PublicKey, Value, MAX_PARENTS};
use mx_ports::{ReconcileError, SyncMessage};

use crate::pos::Pos;

pub(crate) const TYPE_SYNC: u8 = 0x06;
pub(crate) const MAX_ENTRIES: usize = 255;
pub(crate) const ID_BYTES: usize = 34;
const ID_LEN: usize = 32;

const FLAG_REST: u64 = 1;
const FLAG_RESPONDER: u64 = 2;
const FLAG_SHORT: u64 = 4;
const FLAG_TO_ADOPTER: u64 = 8;
const FLAGS_MASK: u64 = 0b1111;

const TAG_ASK_PARENTS: u64 = 1;
const TAG_PARENTS: u64 = 2;

/// Une passe réconcilie un ensemble de priorités : `Flash` d'abord, puis le reste.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    Flash,
    Rest,
}

impl Pass {
    pub(crate) fn priorities(self) -> &'static [Priority] {
        match self {
            Self::Flash => &[Priority::Flash],
            Self::Rest => &[Priority::Immediate, Priority::Routine],
        }
    }

    pub(crate) fn priority(self) -> Priority {
        match self {
            Self::Flash => Priority::Flash,
            Self::Rest => Priority::Immediate,
        }
    }
}

/// Émetteur du message : celui qui a ouvert la session, ou son répondeur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Initiator,
    Responder,
}

/// Longueur de l'empreinte de plage, fixée par l'initiateur pour toute la session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FpLen {
    Short,
    Long,
}

impl FpLen {
    pub(crate) fn bytes(self) -> usize {
        match self {
            Self::Short => 8,
            Self::Long => 16,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Skip,
    Fingerprint(Vec<u8>),
    Ids(Vec<OpId>),
    AskParents(Vec<OpId>),
    Parents(Vec<Lineage>),
}

pub(crate) fn parents_len(items: &[Lineage]) -> usize {
    items.iter().fold(
        2_usize.saturating_add(head_len(len_u64(items.len()))),
        |len, item| len.saturating_add(item.encoded_len()),
    )
}

/// Ce qu'un pair répond pour un identifiant dont on lui a demandé les parents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lineage {
    Absent(OpId),
    State {
        id: OpId,
        parents: Vec<OpId>,
    },
    Obs {
        id: OpId,
        name: EntityName,
        hlc: u64,
        author: PublicKey,
    },
}

impl Lineage {
    pub(crate) fn id(&self) -> OpId {
        match self {
            Self::Absent(id) | Self::State { id, .. } | Self::Obs { id, .. } => *id,
        }
    }

    pub(crate) fn encoded_len(&self) -> usize {
        1_usize.saturating_add(ID_BYTES).saturating_add(match self {
            Self::Absent(_) => 0,
            Self::State { parents, .. } => head_len(len_u64(parents.len()))
                .saturating_add(parents.len().saturating_mul(ID_BYTES)),
            Self::Obs { name, hlc, .. } => {
                let name = name.as_str().len();
                head_len(len_u64(name))
                    .saturating_add(name)
                    .saturating_add(head_len(*hlc))
                    .saturating_add(ID_BYTES)
            }
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Self::Absent(id) => {
                put_head(out, 4, 1);
                put_bytes(out, &id.0);
            }
            Self::State { id, parents } => {
                put_head(out, 4, 2);
                put_bytes(out, &id.0);
                put_ids(out, parents);
            }
            Self::Obs {
                id,
                name,
                hlc,
                author,
            } => {
                put_head(out, 4, 4);
                put_bytes(out, &id.0);
                put_head(out, 3, len_u64(name.as_str().len()));
                out.extend_from_slice(name.as_str().as_bytes());
                put_head(out, 0, *hlc);
                put_bytes(out, &author.0);
            }
        }
    }
}

/// Une plage, bornée en haut par `upper` (`None` : jusqu'à la fin) ; elle commence où la
/// précédente finit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) upper: Option<Pos>,
    pub(crate) body: Body,
}

impl Entry {
    pub(crate) fn encoded_len(&self) -> usize {
        let bound = self.upper.as_ref().map_or(1, |upper| {
            let prefix = upper.prefix().len();
            1_usize
                .saturating_add(head_len(upper.hlc()))
                .saturating_add(head_len(len_u64(prefix)))
                .saturating_add(prefix)
        });
        let body = match &self.body {
            Body::Skip => 1,
            Body::Fingerprint(bytes) => head_len(len_u64(bytes.len())).saturating_add(bytes.len()),
            Body::Ids(ids) => {
                head_len(len_u64(ids.len())).saturating_add(ids.len().saturating_mul(ID_BYTES))
            }
            Body::AskParents(ids) => 2_usize
                .saturating_add(head_len(len_u64(ids.len())))
                .saturating_add(ids.len().saturating_mul(ID_BYTES)),
            Body::Parents(items) => parents_len(items),
        };
        1_usize.saturating_add(bound).saturating_add(body)
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.push(0x82);
        match &self.upper {
            None => out.push(0xf6),
            Some(upper) => {
                out.push(0x82);
                put_head(out, 0, upper.hlc());
                put_bytes(out, upper.prefix());
            }
        }
        match &self.body {
            Body::Skip => out.push(0x00),
            Body::Fingerprint(bytes) => put_bytes(out, bytes),
            Body::Ids(ids) => put_ids(out, ids),
            Body::AskParents(ids) => {
                put_head(out, 4, 2);
                put_head(out, 0, TAG_ASK_PARENTS);
                put_ids(out, ids);
            }
            Body::Parents(items) => {
                put_head(out, 4, 2);
                put_head(out, 0, TAG_PARENTS);
                put_head(out, 4, len_u64(items.len()));
                for item in items {
                    item.write(out);
                }
            }
        }
    }
}

/// Du message aux parents d'une opération : message, liste d'entrées, entrée, corps étiqueté,
/// liste des lignées, lignée, liste des parents.
const MESSAGE_DEPTH: usize = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) session: u32,
    pub(crate) role: Role,
    pub(crate) pass: Pass,
    pub(crate) fp: FpLen,
    pub(crate) to_adopter: bool,
    pub(crate) entries: Vec<Entry>,
}

impl Message {
    /// Octets de la trame hors entrées : l'étiquette, l'en-tête du tableau, la session, les
    /// drapeaux et l'en-tête de la liste d'entrées.
    pub(crate) fn fixed_len(session: u32, entries: usize) -> usize {
        3_usize
            .saturating_add(head_len(u64::from(session)))
            .saturating_add(head_len(len_u64(entries)))
    }

    pub(crate) fn encoded_len(&self) -> usize {
        self.entries.iter().fold(
            Self::fixed_len(self.session, self.entries.len()),
            |len, entry| len.saturating_add(entry.encoded_len()),
        )
    }

    fn flags(&self) -> u64 {
        [
            (self.pass == Pass::Rest, FLAG_REST),
            (self.role == Role::Responder, FLAG_RESPONDER),
            (self.fp == FpLen::Short, FLAG_SHORT),
            (self.to_adopter, FLAG_TO_ADOPTER),
        ]
        .into_iter()
        .filter(|(set, _)| *set)
        .map(|(_, flag)| flag)
        .sum()
    }

    pub(crate) fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.encoded_len());
        out.push(TYPE_SYNC);
        out.push(0x83);
        put_head(&mut out, 0, u64::from(self.session));
        put_head(&mut out, 0, self.flags());
        put_head(&mut out, 4, len_u64(self.entries.len()));
        for entry in &self.entries {
            entry.write(&mut out);
        }
        out
    }

    /// Lit une trame `06` canonique.
    ///
    /// # Errors
    ///
    /// [`ReconcileError::Malformed`] pour tout octet qui n'est pas la forme canonique d'un
    /// message bien formé.
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, ReconcileError> {
        Self::decode_within(bytes, MESSAGE_DEPTH)
    }

    fn decode_within(bytes: &[u8], depth: usize) -> Result<Self, ReconcileError> {
        let Some((&TYPE_SYNC, body)) = bytes.split_first() else {
            return Err(ReconcileError::Malformed);
        };
        let value = Value::decode_within(body, depth).map_err(|_| ReconcileError::Malformed)?;
        let Value::Array(items) = value else {
            return Err(ReconcileError::Malformed);
        };
        let [Value::Unsigned(session), Value::Unsigned(flags), Value::Array(entries)] =
            items.as_slice()
        else {
            return Err(ReconcileError::Malformed);
        };
        if flags & !FLAGS_MASK != 0 || entries.len() > MAX_ENTRIES {
            return Err(ReconcileError::Malformed);
        }
        let session = u32::try_from(*session).map_err(|_| ReconcileError::Malformed)?;
        let fp = if flags & FLAG_SHORT != 0 {
            FpLen::Short
        } else {
            FpLen::Long
        };
        let mut previous = Pos::MIN;
        let mut closed = false;
        let mut decoded = Vec::with_capacity(entries.len());
        for entry in entries {
            if closed {
                return Err(ReconcileError::Malformed);
            }
            let entry = read_entry(entry, fp)?;
            match entry.upper {
                Some(upper) if upper > previous => previous = upper,
                Some(_) => return Err(ReconcileError::Malformed),
                None => closed = true,
            }
            decoded.push(entry);
        }
        Ok(Self {
            session,
            role: if flags & FLAG_RESPONDER != 0 {
                Role::Responder
            } else {
                Role::Initiator
            },
            pass: if flags & FLAG_REST != 0 {
                Pass::Rest
            } else {
                Pass::Flash
            },
            fp,
            to_adopter: flags & FLAG_TO_ADOPTER != 0,
            entries: decoded,
        })
    }
}

fn read_entry(value: &Value, fp: FpLen) -> Result<Entry, ReconcileError> {
    let Value::Array(parts) = value else {
        return Err(ReconcileError::Malformed);
    };
    let [bound, body] = parts.as_slice() else {
        return Err(ReconcileError::Malformed);
    };
    let upper = match bound {
        Value::Null => None,
        Value::Array(parts) => {
            let [Value::Unsigned(hlc), Value::Bytes(prefix)] = parts.as_slice() else {
                return Err(ReconcileError::Malformed);
            };
            Some(Pos::from_parts(*hlc, prefix).ok_or(ReconcileError::Malformed)?)
        }
        _ => return Err(ReconcileError::Malformed),
    };
    let body = match body {
        Value::Unsigned(0) => Body::Skip,
        Value::Bytes(bytes) if bytes.len() == fp.bytes() => Body::Fingerprint(bytes.clone()),
        Value::Array(items) => match items.as_slice() {
            [Value::Unsigned(tag), Value::Array(inner)] => read_tagged(*tag, inner)?,
            _ => Body::Ids(read_ids(items)?),
        },
        _ => return Err(ReconcileError::Malformed),
    };
    if upper.is_some() && matches!(body, Body::AskParents(_) | Body::Parents(_)) {
        return Err(ReconcileError::Malformed);
    }
    Ok(Entry { upper, body })
}

fn read_tagged(tag: u64, items: &[Value]) -> Result<Body, ReconcileError> {
    match tag {
        TAG_ASK_PARENTS => Ok(Body::AskParents(read_ids(items)?)),
        TAG_PARENTS => items
            .iter()
            .map(read_lineage)
            .collect::<Result<_, _>>()
            .map(Body::Parents),
        _ => Err(ReconcileError::Malformed),
    }
}

fn read_lineage(value: &Value) -> Result<Lineage, ReconcileError> {
    let Value::Array(parts) = value else {
        return Err(ReconcileError::Malformed);
    };
    match parts.as_slice() {
        [id] => Ok(Lineage::Absent(read_id(id)?)),
        [id, Value::Array(parents)] if parents.len() <= MAX_PARENTS => Ok(Lineage::State {
            id: read_id(id)?,
            parents: read_ids(parents)?,
        }),
        [id, Value::Text(name), Value::Unsigned(hlc), author] => {
            let name: EntityName = name.parse().map_err(|_| ReconcileError::Malformed)?;
            if name.class() != DataClass::Obs {
                return Err(ReconcileError::Malformed);
            }
            Ok(Lineage::Obs {
                id: read_id(id)?,
                name,
                hlc: *hlc,
                author: PublicKey(read_id(author)?.0),
            })
        }
        _ => Err(ReconcileError::Malformed),
    }
}

fn read_id(value: &Value) -> Result<OpId, ReconcileError> {
    let Value::Bytes(bytes) = value else {
        return Err(ReconcileError::Malformed);
    };
    <[u8; ID_LEN]>::try_from(bytes.as_slice())
        .map(OpId)
        .map_err(|_| ReconcileError::Malformed)
}

fn read_ids(items: &[Value]) -> Result<Vec<OpId>, ReconcileError> {
    let mut ids: Vec<OpId> = Vec::with_capacity(items.len());
    for item in items {
        let id = read_id(item)?;
        if ids.last().is_some_and(|last| *last >= id) {
            return Err(ReconcileError::Malformed);
        }
        ids.push(id);
    }
    Ok(ids)
}

/// Priorité sous laquelle l'ordonnanceur doit ranger un message : celle de sa passe.
///
/// # Errors
///
/// [`ReconcileError::Malformed`] si le message n'est pas une trame `06` canonique.
pub fn message_priority(message: &SyncMessage) -> Result<Priority, ReconcileError> {
    Ok(Message::decode(&message.bytes)?.pass.priority())
}

/// Vrai quand l'émetteur du message attend une réponse du pair : c'est celui qui ouvre ou
/// poursuit la session, pas son répondeur.
///
/// # Errors
///
/// [`ReconcileError::Malformed`] si le message n'est pas une trame `06` canonique.
pub fn is_request(message: &SyncMessage) -> Result<bool, ReconcileError> {
    Ok(Message::decode(&message.bytes)?.role == Role::Initiator)
}

/// Numéro de la session à laquelle appartient le message.
///
/// # Errors
///
/// [`ReconcileError::Malformed`] si le message n'est pas une trame `06` canonique.
pub fn message_session(message: &SyncMessage) -> Result<u32, ReconcileError> {
    Ok(Message::decode(&message.bytes)?.session)
}

fn len_u64(len: usize) -> u64 {
    u64::try_from(len).unwrap_or(u64::MAX)
}

pub(crate) fn head_len(n: u64) -> usize {
    match n {
        0..=23 => 1,
        24..=255 => 2,
        256..=65_535 => 3,
        65_536..=0xFFFF_FFFF => 5,
        _ => 9,
    }
}

fn put_head(out: &mut Vec<u8>, major: u8, n: u64) {
    let major = major.wrapping_shl(5);
    let [b0, b1, b2, b3, b4, b5, b6, b7] = n.to_be_bytes();
    match head_len(n) {
        1 => out.push(major.wrapping_add(b7)),
        2 => out.extend([major.wrapping_add(24), b7]),
        3 => out.extend([major.wrapping_add(25), b6, b7]),
        5 => out.extend([major.wrapping_add(26), b4, b5, b6, b7]),
        _ => out.extend([major.wrapping_add(27), b0, b1, b2, b3, b4, b5, b6, b7]),
    }
}

fn put_ids(out: &mut Vec<u8>, ids: &[OpId]) {
    put_head(out, 4, len_u64(ids.len()));
    for id in ids {
        put_bytes(out, &id.0);
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_head(out, 2, len_u64(bytes.len()));
    out.extend_from_slice(bytes);
}

#[cfg(test)]
#[path = "../../mx-core/tests/support/depth.rs"]
mod depth_support;

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec;
    use proptest::prelude::*;

    use super::depth_support::{same_verdict, variants};
    use super::*;
    use mx_core::MAX_DEPTH;

    const FORMAT: &str = include_str!("../../../docs/FORMAT.md");

    fn block(tag: &str) -> Vec<u8> {
        let opening = alloc::format!("```hex {tag}");
        let mut lines = FORMAT.lines().skip_while(|line| line.trim_end() != opening);
        assert!(lines.next().is_some(), "bloc `{tag}` absent de FORMAT.md");
        let mut digits = String::new();
        for line in lines.take_while(|line| !line.starts_with("```")) {
            digits.extend(
                line.split('|')
                    .next()
                    .unwrap_or_default()
                    .split_whitespace(),
            );
        }
        (0..digits.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadécimal"))
            .collect()
    }

    fn pos(hlc: u64, prefix: &[u8]) -> Pos {
        Pos::from_parts(hlc, prefix).expect("préfixe canonique")
    }

    fn opening() -> Message {
        let fp = [
            0x1f, 0xd4, 0x24, 0x74, 0x43, 0xc9, 0x44, 0x0c, 0xb3, 0xc4, 0x8c, 0x28, 0x85, 0x19,
            0x37, 0x19,
        ];
        Message {
            session: 1,
            role: Role::Initiator,
            pass: Pass::Flash,
            fp: FpLen::Long,
            to_adopter: false,
            entries: vec![Entry {
                upper: None,
                body: Body::Fingerprint(fp.to_vec()),
            }],
        }
    }

    fn reply() -> Message {
        Message {
            session: 300,
            role: Role::Responder,
            pass: Pass::Rest,
            fp: FpLen::Short,
            to_adopter: false,
            entries: vec![
                Entry {
                    upper: Some(pos(0x019b_76da_a800_0000, &[0x11])),
                    body: Body::Skip,
                },
                Entry {
                    upper: Some(pos(0x019b_76da_a800_1000, &[])),
                    body: Body::Ids(vec![OpId([0xaa; 32]), OpId([0xbb; 32])]),
                },
                Entry {
                    upper: None,
                    body: Body::Fingerprint(vec![1, 2, 3, 4, 5, 6, 7, 8]),
                },
            ],
        }
    }

    #[test]
    fn the_opening_message_of_the_document_is_what_the_codec_writes() {
        let bytes = block("trame-synchro-ouverture");
        assert_eq!(opening().encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(opening()));
        assert_eq!(bytes.len(), 24);
    }

    #[test]
    fn the_reply_message_of_the_document_is_what_the_codec_writes() {
        let bytes = block("trame-synchro-reponse");
        assert_eq!(reply().encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(reply()));
    }

    #[test]
    fn an_empty_reply_is_the_acknowledgement_that_ends_a_pass() {
        let ack = Message {
            session: 1,
            role: Role::Responder,
            pass: Pass::Flash,
            fp: FpLen::Long,
            to_adopter: false,
            entries: Vec::new(),
        };
        let bytes = block("trame-synchro-fin");
        assert_eq!(ack.encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(ack));
    }

    #[test]
    fn the_declared_length_is_the_written_length() {
        for message in [opening(), reply()] {
            assert_eq!(message.encoded_len(), message.encode().len());
        }
        let entry = &reply().entries[1];
        assert_eq!(entry.encoded_len(), 1 + (1 + 9 + 1) + (1 + 2 * 34));
    }

    #[test]
    fn the_head_is_as_short_as_the_value_allows() {
        let lens: Vec<usize> = [0, 23, 24, 255, 256, 65_535, 65_536, 0xFFFF_FFFF, 1 << 32]
            .into_iter()
            .map(head_len)
            .collect();
        assert_eq!(lens, vec![1, 1, 2, 2, 3, 3, 5, 5, 9]);
        for n in [
            0_u64,
            23,
            24,
            255,
            256,
            65_535,
            65_536,
            0xFFFF_FFFF,
            1 << 32,
            u64::MAX,
        ] {
            let mut out = Vec::new();
            put_head(&mut out, 0, n);
            assert_eq!(out.len(), head_len(n));
            assert_eq!(Value::decode(&out), Ok(Value::Unsigned(n)));
        }
    }

    fn refused(bytes: &[u8]) {
        assert_eq!(
            Message::decode(bytes),
            Err(ReconcileError::Malformed),
            "{bytes:02x?}"
        );
    }

    #[test]
    fn a_frame_that_is_not_a_canonical_message_is_refused() {
        let good = opening().encode();
        refused(&[]);
        refused(&[TYPE_SYNC]);
        let mut wrong_type = good.clone();
        wrong_type[0] = 0x05;
        refused(&wrong_type);
        let mut trailing = good.clone();
        trailing.push(0);
        refused(&trailing);
        refused(&good[..good.len() - 1]);
        let mut wide_session = good.clone();
        wide_session.splice(2..3, [0x18, 0x01]);
        refused(&wide_session);
    }

    fn with(value: Value) -> Vec<u8> {
        let mut bytes = vec![TYPE_SYNC];
        bytes.extend(value.encode().expect("profondeur"));
        bytes
    }

    fn message_value(session: Value, flags: Value, entries: Vec<Value>) -> Value {
        Value::Array(vec![session, flags, Value::Array(entries)])
    }

    fn entry_value(bound: Value, body: Value) -> Value {
        Value::Array(vec![bound, body])
    }

    fn bound(hlc: u64, prefix: &[u8]) -> Value {
        Value::Array(vec![Value::Unsigned(hlc), Value::Bytes(prefix.to_vec())])
    }

    #[test]
    fn a_message_with_a_wrong_shape_is_refused() {
        let ok = || {
            message_value(
                Value::Unsigned(1),
                Value::Unsigned(0),
                vec![entry_value(Value::Null, Value::Unsigned(0))],
            )
        };
        assert!(Message::decode(&with(ok())).is_ok());
        refused(&with(Value::Unsigned(1)));
        refused(&with(Value::Array(vec![
            Value::Unsigned(1),
            Value::Unsigned(0),
        ])));
        refused(&with(message_value(
            Value::Unsigned(1 << 32),
            Value::Unsigned(0),
            vec![],
        )));
        refused(&with(message_value(
            Value::Bytes(vec![1]),
            Value::Unsigned(0),
            vec![],
        )));
        refused(&with(message_value(
            Value::Unsigned(1),
            Value::Unsigned(16),
            vec![],
        )));
        refused(&with(message_value(
            Value::Unsigned(1),
            Value::Unsigned(0),
            vec![Value::Unsigned(0)],
        )));
        refused(&with(message_value(
            Value::Unsigned(1),
            Value::Unsigned(0),
            vec![Value::Array(vec![Value::Null])],
        )));
    }

    #[test]
    fn bounds_must_be_canonical_and_strictly_increasing_and_the_open_bound_last() {
        let skip = || Value::Unsigned(0);
        let run = |entries: Vec<Value>| {
            Message::decode(&with(message_value(
                Value::Unsigned(1),
                Value::Unsigned(0),
                entries,
            )))
        };
        assert!(run(vec![
            entry_value(bound(5, &[]), skip()),
            entry_value(bound(5, &[1]), skip()),
            entry_value(Value::Null, skip()),
        ])
        .is_ok());
        assert!(run(vec![entry_value(bound(0, &[]), skip())]).is_err());
        assert!(run(vec![
            entry_value(bound(5, &[1]), skip()),
            entry_value(bound(5, &[1]), skip()),
        ])
        .is_err());
        assert!(run(vec![
            entry_value(bound(6, &[]), skip()),
            entry_value(bound(5, &[9]), skip()),
        ])
        .is_err());
        assert!(run(vec![
            entry_value(Value::Null, skip()),
            entry_value(bound(5, &[]), skip()),
        ])
        .is_err());
        assert!(run(vec![entry_value(bound(5, &[1, 0]), skip())]).is_err());
        assert!(run(vec![entry_value(bound(5, &[1; 33]), skip())]).is_err());
        assert!(run(vec![entry_value(Value::Unsigned(5), skip())]).is_err());
        assert!(run(vec![entry_value(
            Value::Array(vec![Value::Unsigned(5)]),
            skip()
        )])
        .is_err());
    }

    #[test]
    fn bodies_must_match_the_declared_fingerprint_length_and_list_ascending_ids() {
        let run = |flags: u64, body: Value| {
            Message::decode(&with(message_value(
                Value::Unsigned(1),
                Value::Unsigned(flags),
                vec![entry_value(Value::Null, body)],
            )))
        };
        assert!(run(0, Value::Bytes(vec![0; 16])).is_ok());
        assert!(run(0, Value::Bytes(vec![0; 8])).is_err());
        assert!(run(4, Value::Bytes(vec![0; 8])).is_ok());
        assert!(run(4, Value::Bytes(vec![0; 16])).is_err());
        assert!(run(0, Value::Unsigned(1)).is_err());
        assert!(run(0, Value::Null).is_err());
        let id = |byte: u8| Value::Bytes(vec![byte; 32]);
        assert!(run(0, Value::Array(vec![])).is_ok());
        assert!(run(0, Value::Array(vec![id(1), id(2)])).is_ok());
        assert!(run(0, Value::Array(vec![id(2), id(1)])).is_err());
        assert!(run(0, Value::Array(vec![id(1), id(1)])).is_err());
        assert!(run(0, Value::Array(vec![Value::Bytes(vec![1; 31])])).is_err());
        assert!(run(0, Value::Array(vec![Value::Unsigned(1)])).is_err());
    }

    #[test]
    fn at_most_255_entries_are_accepted() {
        let entries = |count: u64| -> Vec<Value> {
            (1..=count)
                .map(|at| entry_value(bound(at, &[]), Value::Unsigned(0)))
                .collect()
        };
        let run = |count| {
            Message::decode(&with(message_value(
                Value::Unsigned(1),
                Value::Unsigned(0),
                entries(count),
            )))
        };
        assert_eq!(run(255).map(|message| message.entries.len()), Ok(255));
        assert!(run(256).is_err());
    }

    #[test]
    fn the_priority_of_a_message_is_the_one_of_its_pass() {
        let flash = SyncMessage {
            bytes: opening().encode(),
        };
        assert_eq!(message_priority(&flash), Ok(Priority::Flash));
        let rest = SyncMessage {
            bytes: reply().encode(),
        };
        assert_eq!(message_priority(&rest), Ok(Priority::Immediate));
        let bad = SyncMessage {
            bytes: vec![TYPE_SYNC],
        };
        assert_eq!(message_priority(&bad), Err(ReconcileError::Malformed));
    }

    #[test]
    fn only_the_message_of_the_session_initiator_is_a_request() {
        let request = SyncMessage {
            bytes: opening().encode(),
        };
        assert_eq!(is_request(&request), Ok(true));
        let answer = SyncMessage {
            bytes: reply().encode(),
        };
        assert_eq!(is_request(&answer), Ok(false));
        let bad = SyncMessage {
            bytes: vec![TYPE_SYNC],
        };
        assert_eq!(is_request(&bad), Err(ReconcileError::Malformed));
    }

    #[test]
    fn a_message_names_its_session() {
        let request = SyncMessage {
            bytes: opening().encode(),
        };
        assert_eq!(message_session(&request), Ok(1));
        let answer = SyncMessage {
            bytes: reply().encode(),
        };
        assert_eq!(message_session(&answer), Ok(300));
        let bad = SyncMessage {
            bytes: vec![TYPE_SYNC],
        };
        assert_eq!(message_session(&bad), Err(ReconcileError::Malformed));
    }

    #[test]
    fn passes_name_their_priorities() {
        assert_eq!(Pass::Flash.priorities(), &[Priority::Flash]);
        assert_eq!(
            Pass::Rest.priorities(),
            &[Priority::Immediate, Priority::Routine]
        );
        assert_eq!(FpLen::Short.bytes(), 8);
        assert_eq!(FpLen::Long.bytes(), 16);
    }

    fn state_ancestry() -> Lineage {
        Lineage::State {
            id: OpId([0x11; 32]),
            parents: vec![OpId([0x01; 32]), OpId([0x02; 32])],
        }
    }

    fn obs_ancestry() -> Lineage {
        Lineage::Obs {
            id: OpId([0x22; 32]),
            name: "/t1/c1/obs/track/a".parse().expect("nom valide"),
            hlc: 0x019b_76da_a800_0000,
            author: PublicKey([9; 32]),
        }
    }

    fn parents_request() -> Message {
        Message {
            session: 7,
            role: Role::Initiator,
            pass: Pass::Flash,
            fp: FpLen::Long,
            to_adopter: true,
            entries: vec![Entry {
                upper: None,
                body: Body::AskParents(vec![OpId([0x11; 32]), OpId([0x22; 32])]),
            }],
        }
    }

    fn parents_reply() -> Message {
        Message {
            session: 7,
            role: Role::Responder,
            pass: Pass::Flash,
            fp: FpLen::Long,
            to_adopter: false,
            entries: vec![Entry {
                upper: None,
                body: Body::Parents(vec![
                    state_ancestry(),
                    obs_ancestry(),
                    Lineage::Absent(OpId([0x33; 32])),
                ]),
            }],
        }
    }

    fn hand_over() -> Message {
        Message {
            session: 7,
            role: Role::Initiator,
            pass: Pass::Rest,
            fp: FpLen::Long,
            to_adopter: true,
            entries: Vec::new(),
        }
    }

    #[test]
    fn the_parents_request_of_the_document_is_what_the_codec_writes() {
        let bytes = block("trame-synchro-demande-parents");
        assert_eq!(parents_request().encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(parents_request()));
    }

    #[test]
    fn the_parents_reply_of_the_document_is_what_the_codec_writes() {
        let bytes = block("trame-synchro-parents");
        assert_eq!(parents_reply().encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(parents_reply()));
    }

    #[test]
    fn the_hand_over_of_the_document_is_what_the_codec_writes() {
        let bytes = block("trame-synchro-relais");
        assert_eq!(hand_over().encode(), bytes);
        assert_eq!(Message::decode(&bytes), Ok(hand_over()));
    }

    #[test]
    fn the_declared_length_covers_the_parents_bodies() {
        for message in [parents_request(), parents_reply(), hand_over()] {
            assert_eq!(message.encoded_len(), message.encode().len());
        }
        assert_eq!(state_ancestry().encoded_len(), 1 + 34 + 1 + 2 * 34);
        assert_eq!(Lineage::Absent(OpId([0; 32])).encoded_len(), 1 + 34);
        assert_eq!(obs_ancestry().encoded_len(), 1 + 34 + (1 + 18) + 9 + 34);
    }

    fn tagged(tag: u64, items: Vec<Value>) -> Value {
        Value::Array(vec![Value::Unsigned(tag), Value::Array(items)])
    }

    fn decoded_body(body: Value) -> Result<Message, ReconcileError> {
        Message::decode(&with(message_value(
            Value::Unsigned(1),
            Value::Unsigned(0),
            vec![entry_value(Value::Null, body)],
        )))
    }

    fn id_value(byte: u8) -> Value {
        Value::Bytes(vec![byte; 32])
    }

    #[test]
    fn a_parents_body_with_a_wrong_shape_is_refused() {
        let state = |id: Value, parents: Vec<Value>| Value::Array(vec![id, Value::Array(parents)]);
        let obs = |name: &str, hlc: Value, author: Value| {
            Value::Array(vec![id_value(1), Value::Text(name.into()), hlc, author])
        };
        assert!(decoded_body(tagged(1, vec![id_value(1), id_value(2)])).is_ok());
        assert!(decoded_body(tagged(1, vec![])).is_ok());
        assert!(decoded_body(tagged(1, vec![id_value(2), id_value(1)])).is_err());
        assert!(decoded_body(tagged(1, vec![Value::Bytes(vec![1; 31])])).is_err());
        assert!(decoded_body(tagged(3, vec![])).is_err());
        assert!(decoded_body(Value::Array(vec![Value::Unsigned(1), Value::Null])).is_err());
        assert!(decoded_body(Value::Array(vec![Value::Unsigned(1)])).is_err());
        assert!(decoded_body(tagged(2, vec![Value::Array(vec![id_value(1)])])).is_ok());
        assert!(decoded_body(tagged(2, vec![state(id_value(1), vec![id_value(2)])])).is_ok());
        assert!(decoded_body(tagged(
            2,
            vec![state(id_value(1), vec![id_value(2), id_value(1)])]
        ))
        .is_err());
        let three = vec![id_value(2), id_value(3), id_value(4)];
        assert!(decoded_body(tagged(2, vec![state(id_value(1), three.clone())])).is_ok());
        let four = [three, vec![id_value(5)]].concat();
        assert!(decoded_body(tagged(2, vec![state(id_value(1), four)])).is_err());
        assert!(decoded_body(tagged(2, vec![Value::Array(vec![])])).is_err());
        assert!(decoded_body(tagged(2, vec![Value::Unsigned(1)])).is_err());
        assert!(decoded_body(tagged(2, vec![state(Value::Bytes(vec![1; 31]), vec![])])).is_err());
        let ok = obs("/t1/c1/obs/track/a", Value::Unsigned(5), id_value(9));
        assert!(decoded_body(tagged(2, vec![ok])).is_ok());
        for bad in [
            obs("/t1/c1/state/track/a", Value::Unsigned(5), id_value(9)),
            obs("not a name", Value::Unsigned(5), id_value(9)),
            obs("/t1/c1/obs/track/a", Value::Null, id_value(9)),
            obs(
                "/t1/c1/obs/track/a",
                Value::Unsigned(5),
                Value::Bytes(vec![9; 31]),
            ),
        ] {
            assert!(decoded_body(tagged(2, vec![bad])).is_err());
        }
    }

    #[test]
    fn a_parents_body_must_have_a_null_bound() {
        for body in [tagged(1, vec![]), tagged(2, vec![])] {
            let message = message_value(
                Value::Unsigned(1),
                Value::Unsigned(0),
                vec![entry_value(bound(5, &[]), body)],
            );
            refused(&with(message));
        }
    }

    #[test]
    fn the_adopter_flag_is_the_fourth_bit_and_only_it() {
        let flags = |message: &Message| message.encode().get(3).copied();
        assert_eq!(flags(&hand_over()), Some(0b1001));
        assert_eq!(flags(&parents_reply()), Some(0b0010));
        assert_eq!(flags(&parents_request()), Some(0b1000));
        assert_eq!(
            Message::decode(&hand_over().encode()).map(|m| m.to_adopter),
            Ok(true)
        );
    }

    fn arb_pos() -> impl Strategy<Value = Pos> {
        (1_u64.., proptest::collection::vec(1_u8.., 0..=32)).prop_map(|(hlc, mut prefix)| {
            while prefix.last() == Some(&0) {
                prefix.pop();
            }
            pos(hlc, &prefix)
        })
    }

    fn arb_body(fp: FpLen) -> impl Strategy<Value = Body> {
        prop_oneof![
            Just(Body::Skip),
            proptest::collection::vec(any::<u8>(), fp.bytes()..=fp.bytes())
                .prop_map(Body::Fingerprint),
            proptest::collection::btree_set(any::<[u8; 32]>(), 0..6)
                .prop_map(|ids| Body::Ids(ids.into_iter().map(OpId).collect())),
        ]
    }

    fn arb_id() -> impl Strategy<Value = OpId> {
        any::<[u8; 32]>().prop_map(OpId)
    }

    fn arb_lineage() -> impl Strategy<Value = Lineage> {
        prop_oneof![
            arb_id().prop_map(Lineage::Absent),
            (arb_id(), proptest::collection::btree_set(arb_id(), 0..=3)).prop_map(
                |(id, parents)| Lineage::State {
                    id,
                    parents: parents.into_iter().collect(),
                }
            ),
            (
                arb_id(),
                "/[a-z0-9]{1,6}/[a-z0-9]{1,6}/obs/[a-z0-9]{1,6}/[a-z0-9]{1,6}",
                any::<u64>(),
                any::<[u8; 32]>()
            )
                .prop_map(|(id, name, hlc, author)| Lineage::Obs {
                    id,
                    name: name.parse().expect("nom valide"),
                    hlc,
                    author: PublicKey(author),
                }),
        ]
    }

    fn arb_parents_message() -> impl Strategy<Value = Message> {
        (
            any::<u32>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            prop_oneof![
                proptest::collection::btree_set(arb_id(), 0..6)
                    .prop_map(|ids| Body::AskParents(ids.into_iter().collect())),
                proptest::collection::vec(arb_lineage(), 0..4).prop_map(Body::Parents),
            ],
        )
            .prop_map(|(session, responder, rest, to_adopter, body)| Message {
                session,
                role: if responder {
                    Role::Responder
                } else {
                    Role::Initiator
                },
                pass: if rest { Pass::Rest } else { Pass::Flash },
                fp: FpLen::Long,
                to_adopter,
                entries: vec![Entry { upper: None, body }],
            })
    }

    fn arb_message() -> impl Strategy<Value = Message> {
        prop_oneof![arb_range_message(), arb_parents_message()]
    }

    fn arb_range_message() -> impl Strategy<Value = Message> {
        (
            any::<u32>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            proptest::collection::btree_set(arb_pos(), 0..6),
            any::<bool>(),
            any::<bool>(),
        )
            .prop_flat_map(
                |(session, responder, rest, short, uppers, open, to_adopter)| {
                    let fp = if short { FpLen::Short } else { FpLen::Long };
                    let mut uppers: Vec<Option<Pos>> = uppers.into_iter().map(Some).collect();
                    if open {
                        uppers.push(None);
                    }
                    let bodies =
                        proptest::collection::vec(arb_body(fp), uppers.len()..=uppers.len());
                    bodies.prop_map(move |bodies| Message {
                        session,
                        role: if responder {
                            Role::Responder
                        } else {
                            Role::Initiator
                        },
                        pass: if rest { Pass::Rest } else { Pass::Flash },
                        fp,
                        to_adopter,
                        entries: uppers
                            .iter()
                            .copied()
                            .zip(bodies)
                            .map(|(upper, body)| Entry { upper, body })
                            .collect(),
                    })
                },
            )
    }

    proptest! {
        #[test]
        fn every_message_round_trips_and_its_length_is_exact(message in arb_message()) {
            let bytes = message.encode();
            prop_assert_eq!(bytes.len(), message.encoded_len());
            prop_assert_eq!(Message::decode(&bytes), Ok(message));
        }

        #[test]
        fn decoding_never_panics_and_accepts_only_what_it_writes(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            if let Ok(message) = Message::decode(&bytes) {
                prop_assert_eq!(message.encode(), bytes);
            }
        }
    }

    #[test]
    fn the_deepest_message_is_seven_levels_and_one_more_is_refused() {
        let lineage = |parent: Value| {
            tagged(
                2,
                vec![Value::Array(vec![id_value(1), Value::Array(vec![parent])])],
            )
        };
        assert!(decoded_body(lineage(id_value(2))).is_ok());
        assert_eq!(
            decoded_body(lineage(Value::Array(vec![id_value(2)]))),
            Err(ReconcileError::Malformed)
        );
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2048))]

        #[test]
        fn the_message_decoder_keeps_its_verdicts(
            body in variants(
                [opening(), reply(), parents_request(), parents_reply(), hand_over()]
                    .map(|message| message.encode().split_off(1))
                    .into(),
            )
        ) {
            let bytes = [&[TYPE_SYNC][..], &body].concat();
            same_verdict(
                &Message::decode_within(&bytes, MAX_DEPTH),
                &Message::decode(&bytes),
                &[],
            )?;
        }
    }
}
