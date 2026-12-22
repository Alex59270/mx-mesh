use alloc::vec::Vec;

use mx_core::{OpId, Priority, Value};
use mx_ports::{ReconcileError, SyncMessage};

use crate::pos::Pos;

pub(crate) const TYPE_SYNC: u8 = 0x06;
pub(crate) const MAX_ENTRIES: usize = 255;
pub(crate) const ID_BYTES: usize = 34;
const ID_LEN: usize = 32;

const FLAG_REST: u64 = 1;
const FLAG_RESPONDER: u64 = 2;
const FLAG_SHORT: u64 = 4;
const FLAGS_MASK: u64 = FLAG_REST | FLAG_RESPONDER | FLAG_SHORT;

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
            Body::Ids(ids) => {
                put_head(out, 4, len_u64(ids.len()));
                for id in ids {
                    put_bytes(out, &id.0);
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Message {
    pub(crate) session: u32,
    pub(crate) role: Role,
    pub(crate) pass: Pass,
    pub(crate) fp: FpLen,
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
        let rest = if self.pass == Pass::Rest {
            FLAG_REST
        } else {
            0
        };
        let responder = if self.role == Role::Responder {
            FLAG_RESPONDER
        } else {
            0
        };
        let short = if self.fp == FpLen::Short {
            FLAG_SHORT
        } else {
            0
        };
        rest | responder | short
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
        let Some((&TYPE_SYNC, body)) = bytes.split_first() else {
            return Err(ReconcileError::Malformed);
        };
        let value = Value::decode(body).map_err(|_| ReconcileError::Malformed)?;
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
        Value::Array(items) => Body::Ids(read_ids(items)?),
        _ => return Err(ReconcileError::Malformed),
    };
    Ok(Entry { upper, body })
}

fn read_ids(items: &[Value]) -> Result<Vec<OpId>, ReconcileError> {
    let mut ids: Vec<OpId> = Vec::with_capacity(items.len());
    for item in items {
        let Value::Bytes(bytes) = item else {
            return Err(ReconcileError::Malformed);
        };
        let id = OpId(
            <[u8; ID_LEN]>::try_from(bytes.as_slice()).map_err(|_| ReconcileError::Malformed)?,
        );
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
        1 => out.push(major | b7),
        2 => out.extend([major | 24, b7]),
        3 => out.extend([major | 25, b6, b7]),
        5 => out.extend([major | 26, b4, b5, b6, b7]),
        _ => out.extend([major | 27, b0, b1, b2, b3, b4, b5, b6, b7]),
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    put_head(out, 2, len_u64(bytes.len()));
    out.extend_from_slice(bytes);
}

#[cfg(test)]
mod tests {
    use alloc::string::String;
    use alloc::vec;
    use proptest::prelude::*;

    use super::*;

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
            Value::Unsigned(8),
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
    fn passes_name_their_priorities() {
        assert_eq!(Pass::Flash.priorities(), &[Priority::Flash]);
        assert_eq!(
            Pass::Rest.priorities(),
            &[Priority::Immediate, Priority::Routine]
        );
        assert_eq!(FpLen::Short.bytes(), 8);
        assert_eq!(FpLen::Long.bytes(), 16);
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

    fn arb_message() -> impl Strategy<Value = Message> {
        (
            any::<u32>(),
            any::<bool>(),
            any::<bool>(),
            any::<bool>(),
            proptest::collection::btree_set(arb_pos(), 0..6),
            any::<bool>(),
        )
            .prop_flat_map(|(session, responder, rest, short, uppers, open)| {
                let fp = if short { FpLen::Short } else { FpLen::Long };
                let mut uppers: Vec<Option<Pos>> = uppers.into_iter().map(Some).collect();
                if open {
                    uppers.push(None);
                }
                let bodies = proptest::collection::vec(arb_body(fp), uppers.len()..=uppers.len());
                bodies.prop_map(move |bodies| Message {
                    session,
                    role: if responder {
                        Role::Responder
                    } else {
                        Role::Initiator
                    },
                    pass: if rest { Pass::Rest } else { Pass::Flash },
                    fp,
                    entries: uppers
                        .iter()
                        .copied()
                        .zip(bodies)
                        .map(|(upper, body)| Entry { upper, body })
                        .collect(),
                })
            })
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
}
