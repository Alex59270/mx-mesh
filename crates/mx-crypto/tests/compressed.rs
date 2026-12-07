//! Forme compressée d'une enveloppe unitaire : compression, octets sur le fil et ouverture
//! avec un résolveur, vus par l'API publique de `mx-crypto`.

use std::collections::HashMap;

use mx_core::{
    AuthorFingerprint, CodecError, CompressedUnit, Envelope, Hlc, OpId, Operation, ParentPrefix,
    Priority, PublicKey, Resolver, Value, VerifiedOp,
};
use mx_crypto::{
    author_fingerprint, compress, key_fingerprint, op_id, open, open_compressed, seal, seal_batch,
    CompressError, Ed25519Signer, ResolveError, MAX_RESOLUTION_TRIES,
};
use mx_ports::Signer;
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

#[path = "common/hex.rs"]
mod hex;
#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;
#[path = "common/weak_keys.rs"]
mod weak_keys;

use hex::hex;

/// Résolveur honnête : les clés et les `OpId` connus, filtrés par empreinte et par préfixe.
struct Journal {
    keys: Vec<PublicKey>,
    ops: Vec<OpId>,
}

impl Resolver for Journal {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.keys
            .iter()
            .copied()
            .filter(|key| author_fingerprint(key) == fingerprint)
            .collect()
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.ops
            .iter()
            .copied()
            .filter(|id| id.prefix() == prefix)
            .collect()
    }
}

/// Résolveur qui donne les candidats qu'on lui impose, quelle que soit la référence.
struct Fixed {
    authors: Vec<PublicKey>,
    parents: HashMap<ParentPrefix, Vec<OpId>>,
}

impl Resolver for Fixed {
    fn author_candidates(&self, _: AuthorFingerprint) -> Vec<PublicKey> {
        self.authors.clone()
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.parents.get(&prefix).cloned().unwrap_or_default()
    }
}

fn empty() -> Fixed {
    Fixed {
        authors: Vec::new(),
        parents: HashMap::new(),
    }
}

fn opened_by_open(envelope: Envelope) -> Result<VerifiedOp, String> {
    open(envelope).map_err(|error| error.to_string())
}

fn opened_compressed(
    unit: &CompressedUnit,
    resolver: &impl Resolver,
) -> Result<VerifiedOp, ResolveError> {
    open_compressed(unit, resolver)
}

fn state_with(parents: Vec<OpId>) -> Operation {
    let signer = reference::signer();
    Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom"),
        parents,
        Hlc::from_raw(7),
        signer.public_key(),
        Priority::Immediate,
        vec![0x22; 32],
    )
    .expect("au plus 3 parents")
}

fn sealed(op: &Operation) -> Envelope {
    seal(op, &reference::signer()).expect("auteur")
}

fn id_like(id: OpId, last: u8) -> OpId {
    let mut bytes = id.0;
    bytes[31] = last;
    OpId(bytes)
}

#[test]
fn a_compressed_reference_operation_opens_to_what_open_gives_on_the_canonical_form() {
    let journal = Journal {
        keys: vec![reference::obs(32).author()],
        ops: vec![OpId([0x33; 32])],
    };
    for op in [reference::obs(32), reference::state(32)] {
        let envelope = sealed(&op);
        let compressed = compress(&envelope).expect("forme 0");
        let opened = open_compressed(&compressed, &journal).expect("ouverture");
        assert_eq!(Ok(opened.clone()), opened_by_open(envelope));
        assert_eq!(opened.id(), op_id(&op));
    }
}

#[test]
fn a_compressed_unit_is_read_back_from_its_bytes() {
    let compressed = compress(&sealed(&reference::state(32))).expect("forme 0");
    assert_eq!(CompressedUnit::decode(&compressed.encode()), Ok(compressed));
}

#[test]
fn compressing_saves_29_bytes_for_the_author_and_17_for_each_parent_over_the_canonical_form() {
    for parents in 0..=3_u8 {
        let ids = (0..parents).map(|n| OpId([0x30 + n; 32])).collect();
        let envelope = sealed(&state_with(ids));
        let compressed = compress(&envelope).expect("forme 0");
        assert_eq!(
            compressed.encode().len() + 2 + 29 + 17 * usize::from(parents),
            envelope.encode().len(),
            "{parents} parents"
        );
    }
}

#[test]
fn only_the_unit_form_compresses() {
    let batch = seal_batch(&[reference::obs(32)], &reference::signer()).expect("lot");
    assert_eq!(compress(&batch), Err(CompressError::UnsupportedForm));
}

#[test]
fn a_compressed_unit_is_not_an_envelope() {
    let compressed = compress(&sealed(&reference::obs(32))).expect("forme 0");
    assert_eq!(
        Envelope::decode(&compressed.encode()),
        Err(CodecError::UnsupportedForm(3))
    );
}

const AUTHOR_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";
const AUTHOR_FINGERPRINT: [u8; 4] = [0xe2, 0x00, 0xfc, 0x09];
const OBS_COMPRESSED: &str = "8a0103762f74312f6334322f6f62732f747261636b2f37663361801b019b76daa800000044e200fc090000582022222222222222222222222222222222222222222222222222222222222222225840c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403";
const STATE_COMPRESSED: &str = "8a010378182f74312f6334322f73746174652f747261636b2f376633618150333333333333333333333333333333331b019b76daa800000044e200fc09010158202222222222222222222222222222222222222222222222222222222222222222584034dc3fe97110231bff3a86b99f512f2010a1267fdc3b15316cc667b4c8d3b04f6ea326edc5e72cd33591abab135a12f313140154124421f2f74db161e4bf3200";

fn author_key() -> PublicKey {
    PublicKey(hex(AUTHOR_KEY).try_into().expect("32 octets"))
}

#[test]
fn the_author_fingerprint_is_the_first_four_bytes_of_the_domain_hash_of_the_key() {
    assert_eq!(
        author_fingerprint(&author_key()),
        AuthorFingerprint(AUTHOR_FINGERPRINT)
    );
}

#[test]
fn the_author_fingerprint_is_not_valid_for_another_use_of_the_key_hash() {
    let key = author_key();
    let name = key_fingerprint(&key).to_string();
    let author = author_fingerprint(&key).0;
    assert_ne!(&hex(&name)[..4], &author[..]);
}

#[test]
fn the_reference_operations_have_their_committed_compressed_bytes() {
    for (op, committed) in [
        (reference::obs(32), OBS_COMPRESSED),
        (reference::state(32), STATE_COMPRESSED),
    ] {
        let compressed = compress(&sealed(&op)).expect("forme 0");
        assert_eq!(compressed.encode(), hex(committed), "{:?}", op.id());
        assert_eq!(
            CompressedUnit::decode(&hex(committed)),
            Ok(compressed),
            "{:?}",
            op.id()
        );
    }
}

#[test]
fn missing_references_are_listed_exactly() {
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let op = state_with(vec![a, b]);
    let compressed = compress(&sealed(&op)).expect("forme 0");
    let fingerprint = author_fingerprint(&op.author());

    assert_eq!(
        open_compressed(&compressed, &empty()).map(|_| ()),
        Err(ResolveError::Unresolved {
            author: Some(fingerprint),
            parents: vec![a.prefix(), b.prefix()],
        })
    );

    let author_only = Journal {
        keys: vec![op.author()],
        ops: vec![a],
    };
    assert_eq!(
        open_compressed(&compressed, &author_only).map(|_| ()),
        Err(ResolveError::Unresolved {
            author: None,
            parents: vec![b.prefix()],
        })
    );

    let parents_only = Journal {
        keys: Vec::new(),
        ops: vec![a, b],
    };
    assert_eq!(
        open_compressed(&compressed, &parents_only).map(|_| ()),
        Err(ResolveError::Unresolved {
            author: Some(fingerprint),
            parents: Vec::new(),
        })
    );
}

#[test]
fn a_prefix_shared_by_two_parents_is_listed_once() {
    let a = OpId([0x33; 32]);
    let b = id_like(a, 0x34);
    let compressed = compress(&sealed(&state_with(vec![a, b]))).expect("forme 0");
    assert_eq!(compressed.parents().len(), 2);
    assert_eq!(
        open_compressed(&compressed, &empty()).map(|_| ()),
        Err(ResolveError::Unresolved {
            author: Some(author_fingerprint(&reference::signer().public_key())),
            parents: vec![a.prefix()],
        })
    );
}

#[test]
fn among_several_candidates_the_one_with_a_valid_signature_wins() {
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let op = state_with(vec![a, b]);
    let envelope = sealed(&op);
    let compressed = compress(&envelope).expect("forme 0");
    let others = [Ed25519Signer::from_seed([1; 32]).public_key()];
    for true_first in [true, false] {
        let mut authors = others.to_vec();
        let mut parent_a = vec![id_like(a, 0xff)];
        let mut parent_b = vec![id_like(b, 0xff)];
        if true_first {
            authors.insert(0, op.author());
            parent_a.insert(0, a);
            parent_b.insert(0, b);
        } else {
            authors.push(op.author());
            parent_a.push(a);
            parent_b.push(b);
        }
        let resolver = Fixed {
            authors,
            parents: HashMap::from([(a.prefix(), parent_a), (b.prefix(), parent_b)]),
        };
        assert_eq!(
            opened_compressed(&compressed, &resolver),
            Ok(open(envelope.clone()).expect("ouverture"))
        );
    }
}

#[test]
fn candidates_that_all_fail_give_an_invalid_signature() {
    let op = state_with(Vec::new());
    let compressed = compress(&sealed(&op)).expect("forme 0");
    let resolver = Fixed {
        authors: vec![Ed25519Signer::from_seed([1; 32]).public_key()],
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed(&compressed, &resolver).map(|_| ()),
        Err(ResolveError::InvalidSignature)
    );
    let weak = Fixed {
        authors: weak_keys::weak_keys(),
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed(&compressed, &weak).map(|_| ()),
        Err(ResolveError::InvalidSignature)
    );
}

#[test]
fn the_number_of_combinations_tried_is_bounded() {
    let a = OpId([0x33; 32]);
    let op = state_with(vec![a]);
    let compressed = compress(&sealed(&op)).expect("forme 0");
    let decoys = |count: usize| -> Vec<PublicKey> {
        (0..count)
            .map(|n| {
                Ed25519Signer::from_seed([u8::try_from(n).expect("petit") + 1; 32]).public_key()
            })
            .collect()
    };
    let authors_with_truth = |count: usize| {
        let mut authors = decoys(count - 1);
        authors.push(op.author());
        authors
    };

    let at_bound = Fixed {
        authors: authors_with_truth(MAX_RESOLUTION_TRIES),
        parents: HashMap::from([(a.prefix(), vec![a])]),
    };
    assert!(open_compressed(&compressed, &at_bound).is_ok());

    let over = Fixed {
        authors: authors_with_truth(MAX_RESOLUTION_TRIES + 1),
        parents: HashMap::from([(a.prefix(), vec![a])]),
    };
    assert_eq!(
        open_compressed(&compressed, &over).map(|_| ()),
        Err(ResolveError::TooManyCandidates {
            combinations: MAX_RESOLUTION_TRIES + 1
        })
    );

    let side = 4;
    assert_eq!(side * side, MAX_RESOLUTION_TRIES);
    let parent_candidates = |count: usize| -> Vec<OpId> {
        let mut ids: Vec<OpId> = (0..count - 1)
            .map(|n| id_like(a, u8::try_from(n).expect("petit") + 1))
            .collect();
        ids.push(a);
        ids
    };
    let product_at_bound = Fixed {
        authors: authors_with_truth(side),
        parents: HashMap::from([(a.prefix(), parent_candidates(side))]),
    };
    assert!(open_compressed(&compressed, &product_at_bound).is_ok());
    let product_over = Fixed {
        authors: authors_with_truth(side + 1),
        parents: HashMap::from([(a.prefix(), parent_candidates(side))]),
    };
    assert_eq!(
        open_compressed(&compressed, &product_over).map(|_| ()),
        Err(ResolveError::TooManyCandidates {
            combinations: (side + 1) * side
        })
    );
}

fn valid_fields() -> Vec<Value> {
    let name = "/t1/c42/state/track/7f3a";
    vec![
        Value::Unsigned(1),
        Value::Unsigned(3),
        Value::Text(name.to_owned()),
        Value::Array(vec![Value::Bytes(vec![0x33; 16])]),
        Value::Unsigned(7),
        Value::Bytes(vec![0; 4]),
        Value::Unsigned(1),
        Value::Unsigned(1),
        Value::Bytes(vec![0x22; 4]),
        Value::Bytes(vec![0; 64]),
    ]
}

fn decode_fields(fields: Vec<Value>) -> Result<CompressedUnit, CodecError> {
    CompressedUnit::decode(&Value::Array(fields).encode().expect("profondeur"))
}

#[test]
fn the_valid_fields_decode() {
    assert!(decode_fields(valid_fields()).is_ok());
}

#[test]
fn a_malformed_compressed_unit_is_refused_with_a_typed_error() {
    let with = |at: usize, value: Value| {
        let mut fields = valid_fields();
        fields[at] = value;
        fields
    };
    let prefixes =
        |prefixes: Vec<Vec<u8>>| Value::Array(prefixes.into_iter().map(Value::Bytes).collect());
    let cases: Vec<(&str, Vec<Value>, CodecError)> = vec![
        (
            "version",
            with(0, Value::Unsigned(2)),
            CodecError::UnsupportedVersion(2),
        ),
        (
            "forme",
            with(1, Value::Unsigned(0)),
            CodecError::UnsupportedForm(0),
        ),
        (
            "préfixe court",
            with(3, prefixes(vec![vec![0x33; 15]])),
            CodecError::Malformed,
        ),
        (
            "préfixe long",
            with(3, prefixes(vec![vec![0x33; 17]])),
            CodecError::Malformed,
        ),
        (
            "empreinte courte",
            with(5, Value::Bytes(vec![0; 3])),
            CodecError::Malformed,
        ),
        (
            "empreinte longue",
            with(5, Value::Bytes(vec![0; 5])),
            CodecError::Malformed,
        ),
        (
            "signature courte",
            with(9, Value::Bytes(vec![0; 63])),
            CodecError::Malformed,
        ),
        (
            "classe fausse",
            with(6, Value::Unsigned(0)),
            CodecError::ClassMismatch {
                field: mx_core::DataClass::Obs,
                name: mx_core::DataClass::State,
            },
        ),
        (
            "classe inconnue",
            with(6, Value::Unsigned(9)),
            CodecError::UnknownClassCode(9),
        ),
        (
            "priorité inconnue",
            with(7, Value::Unsigned(9)),
            CodecError::UnknownPriorityCode(9),
        ),
        (
            "quatre parents",
            with(3, prefixes((1..=4).map(|n| vec![n; 16]).collect())),
            CodecError::TooManyParents(4),
        ),
        (
            "parents non triés",
            with(3, prefixes(vec![vec![2; 16], vec![1; 16]])),
            CodecError::UnsortedParents,
        ),
        (
            "texte à la place du contenu",
            with(8, Value::Text(String::new())),
            CodecError::Malformed,
        ),
    ];
    for (label, fields, expected) in cases {
        assert_eq!(decode_fields(fields).map(|_| ()), Err(expected), "{label}");
    }

    let mut extra = valid_fields();
    extra.push(Value::Null);
    assert_eq!(decode_fields(extra).map(|_| ()), Err(CodecError::Malformed));
    let mut short = valid_fields();
    short.pop();
    assert_eq!(decode_fields(short).map(|_| ()), Err(CodecError::Malformed));

    let mut obs = valid_fields();
    obs[2] = Value::Text("/t1/c42/obs/track/7f3a".to_owned());
    obs[6] = Value::Unsigned(0);
    assert_eq!(
        decode_fields(obs).map(|_| ()),
        Err(CodecError::ObservationWithParents)
    );

    let mut named = valid_fields();
    named[2] = Value::Text("/T1/c42/state/track/7f3a".to_owned());
    assert!(matches!(decode_fields(named), Err(CodecError::Name(_))));
}

#[test]
fn a_non_canonical_compressed_unit_is_refused() {
    let mut bytes = Value::Array(valid_fields()).encode().expect("profondeur");
    bytes.push(0);
    assert_eq!(
        CompressedUnit::decode(&bytes).map(|_| ()),
        Err(CodecError::NonCanonical)
    );
    assert_eq!(
        CompressedUnit::decode(&[]).map(|_| ()),
        Err(CodecError::Malformed)
    );
}

fn operation_by(author: PublicKey) -> impl Strategy<Value = Operation> {
    let segment = "[a-z0-9_-]{1,7}";
    (
        any::<bool>(),
        [segment, segment, segment, segment],
        btree_set(any::<[u8; 32]>(), 0..4),
        any::<u64>(),
        0_u8..3,
        vec(any::<u8>(), 0..300),
    )
        .prop_map(
            move |(is_obs, [theatre, cell, kind, id], parents, hlc, priority, payload)| {
                let class = if is_obs { "obs" } else { "state" };
                let parents = if is_obs {
                    Vec::new()
                } else {
                    parents.into_iter().map(OpId).collect()
                };
                Operation::new(
                    format!("/{theatre}/{cell}/{class}/{kind}/{id}")
                        .parse()
                        .expect("nom conforme"),
                    parents,
                    Hlc::from_raw(hlc),
                    author,
                    Priority::try_from(priority).expect("priorité"),
                    payload,
                )
                .expect("opération valide")
            },
        )
}

fn seed_and_operation() -> impl Strategy<Value = ([u8; 32], Operation)> {
    any::<[u8; 32]>().prop_flat_map(|seed| {
        let author = Ed25519Signer::from_seed(seed).public_key();
        (Just(seed), operation_by(author))
    })
}

proptest! {
    #[test]
    fn compressing_then_opening_gives_the_verified_op_and_the_op_id_of_open_on_the_canonical_form(
        (seed, op) in seed_and_operation(),
    ) {
        let envelope = seal(&op, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let bytes = compress(&envelope).expect("forme 0").encode();
        let unit = CompressedUnit::decode(&bytes).expect("décodage");
        let journal = Journal { keys: vec![op.author()], ops: op.parents().to_vec() };
        let opened = open_compressed(&unit, &journal).expect("ouverture");
        prop_assert_eq!(opened.id(), op_id(&op));
        prop_assert_eq!(Ok(opened), opened_by_open(envelope));
    }

    #[test]
    fn a_wrong_resolution_never_gives_a_verified_op(
        (seed, op) in seed_and_operation(),
        other_seed in any::<[u8; 32]>(),
        wrong_parents in vec(any::<[u8; 32]>(), 3),
        wrong in 0_u8..3,
    ) {
        prop_assume!(other_seed != seed);
        prop_assume!(wrong == 0 || !op.parents().is_empty());
        let envelope = seal(&op, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let unit = compress(&envelope).expect("forme 0");
        let wrong_author = Ed25519Signer::from_seed(other_seed).public_key();
        let authors = vec![if wrong == 1 { op.author() } else { wrong_author }];
        let parents = op
            .parents()
            .iter()
            .zip(wrong_parents)
            .map(|(&parent, other)| {
                prop_assume!(OpId(other) != parent);
                Ok((parent.prefix(), vec![if wrong == 0 { parent } else { OpId(other) }]))
            })
            .collect::<Result<_, TestCaseError>>()?;
        let result = open_compressed(&unit, &Fixed { authors, parents });
        prop_assert!(result.is_err());
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_decoding_nor_the_opening(
        bytes in vec(any::<u8>(), 0..400),
    ) {
        if let Ok(unit) = CompressedUnit::decode(&bytes) {
            let _ = open_compressed(&unit, &empty());
        }
    }

    #[test]
    fn replacing_any_byte_of_a_compressed_unit_fails_the_opening(
        (seed, op) in seed_and_operation(),
        at in any::<prop::sample::Index>(),
        replacement in 1_u8..=255,
    ) {
        let envelope = seal(&op, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let mut bytes = compress(&envelope).expect("forme 0").encode();
        let at = at.index(bytes.len());
        bytes[at] ^= replacement;
        let journal = Journal { keys: vec![op.author()], ops: op.parents().to_vec() };
        let opened = CompressedUnit::decode(&bytes)
            .ok()
            .and_then(|unit| open_compressed(&unit, &journal).ok());
        prop_assert!(opened.is_none());
    }
}

#[test]
fn the_signature_is_carried_over_unchanged() {
    let envelope = sealed(&reference::obs(32));
    let Envelope::Unit { signature, .. } = &envelope else {
        unreachable!("forme 0");
    };
    assert_eq!(compress(&envelope).expect("forme 0").signature(), signature);
}
