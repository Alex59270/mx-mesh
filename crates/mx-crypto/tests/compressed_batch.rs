//! Lots compressés (formes 4 et 5) : compression, octets sur le fil et ouverture avec un
//! résolveur, vus par l'API publique de `mx-crypto`.

use std::collections::HashMap;

use mx_core::{
    Attestation, AuthorFingerprint, CompressedBatch, CompressedBatchProof, CompressedOp,
    EntityName, Envelope, Hlc, NameRef, OpId, Operation, ParentPrefix, Priority, PublicKey,
    Resolver, ShortNameId, Signature, Value, VerifiedOp,
};
use mx_crypto::{
    author_fingerprint, compress, compress_batch, compress_batch_short, compress_proof,
    compress_proof_short, name_short_id, open_batch, open_compressed_batch, open_compressed_proof,
    open_proof, seal, seal_batch, seal_batch_proof, BatchResolveError, CompressError,
    Ed25519Signer, ResolveError, UnresolvedEntry, MAX_RESOLUTION_TRIES,
};
use mx_ports::Signer;
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

#[path = "common/hex.rs"]
mod hex;

use hex::hex;

/// Résolveur honnête : les clés, les noms et les `OpId` connus, filtrés par empreinte, par
/// identifiant court et par préfixe.
struct Journal {
    keys: Vec<PublicKey>,
    ops: Vec<OpId>,
    names: Vec<EntityName>,
}

impl Resolver for Journal {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.keys
            .iter()
            .copied()
            .filter(|key| author_fingerprint(key) == fingerprint)
            .collect()
    }

    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names
            .iter()
            .filter(|name| name_short_id(name) == short)
            .cloned()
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
    names: Vec<EntityName>,
    parents: HashMap<ParentPrefix, Vec<OpId>>,
}

impl Resolver for Fixed {
    fn author_candidates(&self, _: AuthorFingerprint) -> Vec<PublicKey> {
        self.authors.clone()
    }

    fn name_candidates(&self, _: ShortNameId) -> Vec<EntityName> {
        self.names.clone()
    }

    fn parent_candidates(&self, prefix: ParentPrefix) -> Vec<OpId> {
        self.parents.get(&prefix).cloned().unwrap_or_default()
    }
}

fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([0x07; 32])
}

fn obs(index: u32) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:04x}")
            .parse()
            .expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        signer().public_key(),
        Priority::Routine,
        index.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

fn state(index: u32, parents: Vec<OpId>) -> Operation {
    Operation::new(
        format!("/t1/c42/state/track/{index:04x}")
            .parse()
            .expect("nom"),
        parents,
        Hlc::from_raw(u64::from(index)),
        signer().public_key(),
        Priority::Immediate,
        index.to_be_bytes().to_vec(),
    )
    .expect("au plus 3 parents")
}

fn id_like(id: OpId, last: u8) -> OpId {
    let mut bytes = id.0;
    bytes[31] = last;
    OpId(bytes)
}

fn journal_of(ops: &[Operation]) -> Journal {
    Journal {
        keys: vec![signer().public_key()],
        ops: ops
            .iter()
            .flat_map(|op| op.parents().iter().copied())
            .collect(),
        names: ops.iter().map(|op| op.id().clone()).collect(),
    }
}

fn sealed(ops: &[Operation]) -> Envelope {
    seal_batch(ops, &signer()).expect("lot de l'auteur du signataire")
}

fn proof_of(ops: &[Operation], position: u32) -> Envelope {
    seal_batch_proof(ops, position, &signer()).expect("preuve")
}

fn mixed_batch() -> Vec<Operation> {
    vec![
        obs(0),
        state(1, vec![OpId([0x33; 32]), OpId([0x44; 32])]),
        obs(2),
        state(3, vec![OpId([0x55; 32])]),
    ]
}

#[test]
fn a_compressed_batch_opens_to_what_open_batch_gives_on_the_canonical_form() {
    let ops = mixed_batch();
    let envelope = sealed(&ops);
    let journal = journal_of(&ops);
    let expected = open_batch(envelope.clone()).expect("ouverture canonique");
    for compress in [compress_batch, compress_batch_short] {
        let compressed = compress(&envelope).expect("forme 1");
        let reread = CompressedBatch::decode(&compressed.encode()).expect("octets du lot");
        assert_eq!(
            open_compressed_batch(&reread, &journal),
            Ok(expected.clone())
        );
    }
}

#[test]
fn compressing_a_batch_keeps_the_signature_of_the_root_and_the_op_ids() {
    let ops = mixed_batch();
    let Envelope::Batch { root_signature, .. } = sealed(&ops) else {
        panic!("forme 1 attendue");
    };
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    assert_eq!(compressed.root_signature(), &root_signature);
    let opened = open_compressed_batch(&compressed, &journal_of(&ops)).expect("ouverture");
    assert_eq!(
        opened.iter().map(VerifiedOp::id).collect::<Vec<_>>(),
        ops.iter().map(mx_crypto::op_id).collect::<Vec<_>>()
    );
}

#[test]
fn every_entry_carries_its_own_author_fingerprint_and_parent_prefixes() {
    let ops = mixed_batch();
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let fingerprint = author_fingerprint(&signer().public_key());
    assert_eq!(compressed.entries().len(), ops.len());
    for (entry, op) in compressed.entries().iter().zip(&ops) {
        assert_eq!(entry.author(), fingerprint);
        assert_eq!(
            entry.parents(),
            op.parents().iter().map(OpId::prefix).collect::<Vec<_>>()
        );
    }
}

#[test]
fn only_the_matching_form_compresses_in_each_function() {
    let ops = [obs(0), obs(1)];
    let unit = seal(&obs(0), &signer()).expect("auteur");
    let batch = sealed(&ops);
    let proof = proof_of(&ops, 1);
    for envelope in [&unit, &proof] {
        assert_eq!(
            compress_batch(envelope).map(|_| ()),
            Err(CompressError::UnsupportedForm)
        );
    }
    for envelope in [&unit, &batch] {
        assert_eq!(
            compress_proof(envelope).map(|_| ()),
            Err(CompressError::UnsupportedForm)
        );
    }
    for envelope in [&batch, &proof] {
        assert_eq!(
            compress(envelope).map(|_| ()),
            Err(CompressError::UnsupportedForm)
        );
    }
}

#[test]
fn a_hand_built_envelope_of_the_wrong_shape_does_not_compress() {
    let signature = Signature([0; 64]);
    let empty = Envelope::Batch {
        ops: Vec::new(),
        root_signature: signature,
    };
    assert!(matches!(
        compress_batch(&empty),
        Err(CompressError::Shape(_))
    ));
    let misplaced = Envelope::BatchProof {
        op: obs(0),
        position: 3,
        batch_size: 2,
        siblings: Vec::new(),
        root_signature: signature,
    };
    assert!(matches!(
        compress_proof(&misplaced),
        Err(CompressError::Shape(_))
    ));
}

fn mixed_with_unknowns() -> (CompressedBatch, Vec<Operation>) {
    let ops = vec![
        obs(0),
        state(1, vec![OpId([0x33; 32]), OpId([0x44; 32])]),
        obs(2),
        state(3, vec![OpId([0x44; 32])]),
    ];
    let envelope = sealed(&ops);
    let entries: Vec<CompressedOp> = ops
        .iter()
        .map(|op| {
            let name = if op.class() == mx_core::DataClass::Obs {
                NameRef::Short(name_short_id(op.id()))
            } else {
                NameRef::Full(op.id().clone())
            };
            CompressedOp::new(op, name, author_fingerprint(&op.author()))
        })
        .collect();
    let Envelope::Batch { root_signature, .. } = envelope else {
        panic!("forme 1 attendue");
    };
    (
        CompressedBatch::new(entries, root_signature).expect("lot"),
        ops,
    )
}

#[test]
fn unresolved_entries_are_all_listed_with_what_they_miss_and_none_hides_the_others() {
    let (compressed, ops) = mixed_with_unknowns();
    let fingerprint = author_fingerprint(&signer().public_key());
    let journal = Journal {
        keys: vec![signer().public_key()],
        ops: vec![OpId([0x33; 32])],
        names: vec![ops[0].id().clone()],
    };
    assert_eq!(
        open_compressed_batch(&compressed, &journal),
        Err(BatchResolveError::Unresolved {
            entries: vec![
                UnresolvedEntry {
                    position: 1,
                    name: None,
                    author: None,
                    parents: vec![OpId([0x44; 32]).prefix()],
                },
                UnresolvedEntry {
                    position: 2,
                    name: Some(name_short_id(ops[2].id())),
                    author: None,
                    parents: Vec::new(),
                },
                UnresolvedEntry {
                    position: 3,
                    name: None,
                    author: None,
                    parents: vec![OpId([0x44; 32]).prefix()],
                },
            ]
        })
    );
    let no_author = Journal {
        keys: Vec::new(),
        ops: vec![OpId([0x33; 32]), OpId([0x44; 32]), OpId([0x55; 32])],
        names: ops.iter().map(|op| op.id().clone()).collect(),
    };
    let Err(BatchResolveError::Unresolved { entries }) =
        open_compressed_batch(&compressed, &no_author)
    else {
        panic!("auteur inconnu");
    };
    assert_eq!(entries.len(), ops.len());
    assert!(entries.iter().all(|entry| entry.author == Some(fingerprint)
        && entry.name.is_none()
        && entry.parents.is_empty()));
}

#[test]
fn a_batch_of_several_authors_is_refused_before_any_resolution() {
    let other = Ed25519Signer::from_seed([1; 32]).public_key();
    let op = obs(0);
    let entry = |author: PublicKey| {
        CompressedOp::new(
            &op,
            NameRef::Full(op.id().clone()),
            author_fingerprint(&author),
        )
    };
    let batch = CompressedBatch::new(
        vec![entry(signer().public_key()), entry(other)],
        Signature([0; 64]),
    )
    .expect("lot");
    let resolver = Fixed {
        authors: Vec::new(),
        names: Vec::new(),
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed_batch(&batch, &resolver),
        Err(BatchResolveError::MixedAuthors {
            first: author_fingerprint(&signer().public_key()),
            other: author_fingerprint(&other),
        })
    );
}

#[test]
fn among_several_candidates_the_combination_with_a_valid_root_signature_wins() {
    let ops = mixed_batch();
    let envelope = sealed(&ops);
    let compressed = compress_batch(&envelope).expect("forme 1");
    let expected = open_batch(envelope).expect("ouverture canonique");
    let decoy_author = Ed25519Signer::from_seed([1; 32]).public_key();
    let parents = |true_first: bool| -> HashMap<ParentPrefix, Vec<OpId>> {
        [OpId([0x33; 32]), OpId([0x44; 32]), OpId([0x55; 32])]
            .into_iter()
            .map(|id| {
                let mut candidates = vec![id_like(id, 0xff)];
                if true_first {
                    candidates.insert(0, id);
                } else {
                    candidates.push(id);
                }
                (id.prefix(), candidates)
            })
            .collect()
    };
    for true_first in [true, false] {
        let mut authors = vec![decoy_author];
        if true_first {
            authors.insert(0, signer().public_key());
        } else {
            authors.push(signer().public_key());
        }
        let resolver = Fixed {
            authors,
            names: Vec::new(),
            parents: parents(true_first),
        };
        let result = open_compressed_batch(&compressed, &resolver);
        assert_eq!(result, Ok(expected.clone()), "true_first = {true_first}");
    }
}

#[test]
fn candidates_that_all_fail_give_an_invalid_signature() {
    let ops = [obs(0), obs(1)];
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let resolver = Fixed {
        authors: vec![Ed25519Signer::from_seed([1; 32]).public_key()],
        names: Vec::new(),
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed_batch(&compressed, &resolver),
        Err(BatchResolveError::InvalidSignature)
    );
}

#[test]
fn the_combinations_of_the_whole_batch_are_bounded_by_the_same_limit_as_a_unit() {
    let a = OpId([0x33; 32]);
    let ops = [state(0, vec![a]), state(1, vec![a]), state(2, vec![a])];
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let with = |authors: usize, parents: usize| {
        let mut keys: Vec<PublicKey> = (1..authors)
            .map(|n| Ed25519Signer::from_seed([u8::try_from(n).expect("petit"); 32]).public_key())
            .collect();
        keys.push(signer().public_key());
        let mut ids: Vec<OpId> = (1..parents)
            .map(|n| id_like(a, u8::try_from(n).expect("petit")))
            .collect();
        ids.push(a);
        Fixed {
            authors: keys,
            names: Vec::new(),
            parents: HashMap::from([(a.prefix(), ids)]),
        }
    };
    let bound = MAX_RESOLUTION_TRIES;
    assert!(open_compressed_batch(&compressed, &with(bound, 1)).is_ok());
    assert_eq!(
        open_compressed_batch(&compressed, &with(bound + 1, 1)),
        Err(BatchResolveError::TooManyCandidates {
            combinations: bound + 1
        })
    );
    assert_eq!(
        open_compressed_batch(&compressed, &with(1, 3)),
        Err(BatchResolveError::TooManyCandidates { combinations: 27 })
    );
    assert!(open_compressed_batch(&compressed, &with(1, 2)).is_ok());
}

#[test]
fn a_compressed_proof_opens_to_what_open_proof_gives_on_the_canonical_form() {
    let ops = mixed_batch();
    let journal = journal_of(&ops);
    for position in 0..4 {
        let envelope = proof_of(&ops, position);
        let expected = open_proof(envelope.clone()).expect("ouverture canonique");
        for compress in [compress_proof, compress_proof_short] {
            let compressed = compress(&envelope).expect("forme 2");
            let reread = CompressedBatchProof::decode(&compressed.encode()).expect("octets");
            assert_eq!(
                open_compressed_proof(&reread, &journal),
                Ok(expected.clone()),
                "position {position}"
            );
        }
    }
}

#[test]
fn the_inclusion_proofs_of_a_compressed_batch_stay_valid_on_the_compressed_form() {
    let ops = mixed_batch();
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let journal = journal_of(&ops);
    let opened = open_compressed_batch(&compressed, &journal).expect("ouverture");
    for (position, verified) in opened.iter().enumerate() {
        let relay = verified.to_envelope();
        assert!(matches!(
            verified.attestation(),
            Attestation::BatchProof { .. }
        ));
        let recompressed = compress_proof(&relay).expect("forme 2");
        assert_eq!(
            open_compressed_proof(&recompressed, &journal).as_ref(),
            Ok(verified),
            "position {position}"
        );
    }
}

#[test]
fn a_proof_for_a_leaf_that_is_not_the_signed_one_gives_an_invalid_signature() {
    let ops = mixed_batch();
    let Envelope::BatchProof {
        position,
        batch_size,
        siblings,
        root_signature,
        ..
    } = proof_of(&ops, 0)
    else {
        panic!("forme 2 attendue");
    };
    let other = obs(9);
    let entry = CompressedOp::new(
        &other,
        NameRef::Full(other.id().clone()),
        author_fingerprint(&other.author()),
    );
    let proof = CompressedBatchProof::new(entry, position, batch_size, siblings, root_signature)
        .expect("forme");
    assert_eq!(
        open_compressed_proof(&proof, &journal_of(&[obs(9)])),
        Err(ResolveError::InvalidSignature)
    );
}

#[test]
fn a_compressed_proof_lists_what_it_misses() {
    let ops = mixed_batch();
    let compressed = compress_proof(&proof_of(&ops, 1)).expect("forme 2");
    let resolver = Fixed {
        authors: Vec::new(),
        names: Vec::new(),
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed_proof(&compressed, &resolver).map(|_| ()),
        Err(ResolveError::Unresolved {
            name: None,
            author: Some(author_fingerprint(&signer().public_key())),
            parents: vec![OpId([0x33; 32]).prefix(), OpId([0x44; 32]).prefix()],
        })
    );
}

#[test]
fn a_compressed_proof_reports_each_missing_reference_alone() {
    let ops = mixed_batch();
    let fingerprint = author_fingerprint(&signer().public_key());
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let state_proof = compress_proof(&proof_of(&ops, 1)).expect("forme 2");
    let obs_proof = compress_proof_short(&proof_of(&ops, 0)).expect("forme 2");
    let known_parents = HashMap::from([(a.prefix(), vec![a]), (b.prefix(), vec![b])]);
    let unresolved = |name, author, parents| {
        Err(ResolveError::Unresolved {
            name,
            author,
            parents,
        })
    };

    let author_only = Fixed {
        authors: Vec::new(),
        names: vec![ops[0].id().clone()],
        parents: known_parents.clone(),
    };
    assert_eq!(
        open_compressed_proof(&state_proof, &author_only).map(|_| ()),
        unresolved(None, Some(fingerprint), Vec::new())
    );
    let parents_only = Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: HashMap::from([(a.prefix(), vec![a])]),
    };
    assert_eq!(
        open_compressed_proof(&state_proof, &parents_only).map(|_| ()),
        unresolved(None, None, vec![b.prefix()])
    );
    let name_only = Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: known_parents,
    };
    assert_eq!(
        open_compressed_proof(&obs_proof, &name_only).map(|_| ()),
        unresolved(Some(name_short_id(ops[0].id())), None, Vec::new())
    );
}

#[test]
fn the_combinations_of_a_compressed_proof_are_bounded() {
    let ops = mixed_batch();
    let compressed = compress_proof(&proof_of(&ops, 0)).expect("forme 2");
    let with_authors = |count: usize| {
        let mut authors: Vec<PublicKey> = (1..count)
            .map(|n| Ed25519Signer::from_seed([u8::try_from(n).expect("petit"); 32]).public_key())
            .collect();
        authors.push(signer().public_key());
        Fixed {
            authors,
            names: Vec::new(),
            parents: HashMap::new(),
        }
    };
    assert!(open_compressed_proof(&compressed, &with_authors(MAX_RESOLUTION_TRIES)).is_ok());
    assert_eq!(
        open_compressed_proof(&compressed, &with_authors(MAX_RESOLUTION_TRIES + 1)).map(|_| ()),
        Err(ResolveError::TooManyCandidates {
            combinations: MAX_RESOLUTION_TRIES + 1
        })
    );
}

#[test]
fn candidates_shared_by_several_parent_prefixes_open_to_the_signed_operation() {
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let ops = [state(1, vec![a, b])];
    let both = vec![a, b];
    let resolver = Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: HashMap::from([(a.prefix(), both.clone()), (b.prefix(), both)]),
    };
    let proof = compress_proof(&proof_of(&ops, 0)).expect("forme 2");
    assert_eq!(
        open_compressed_proof(&proof, &resolver).map(|opened| opened.id()),
        Ok(mx_crypto::op_id(&ops[0]))
    );
    let batch = compress_batch(&sealed(&ops)).expect("forme 1");
    assert_eq!(
        open_compressed_batch(&batch, &resolver).map(|opened| opened.len()),
        Ok(1)
    );
}

fn chain() -> Vec<Operation> {
    let a = state(0, Vec::new());
    let b = state(1, vec![mx_crypto::op_id(&a)]);
    let c = state(2, vec![mx_crypto::op_id(&b)]);
    vec![a, b, c]
}

fn journal_without_the_chain(ops: &[Operation]) -> Journal {
    Journal {
        keys: vec![signer().public_key()],
        ops: Vec::new(),
        names: ops.iter().map(|op| op.id().clone()).collect(),
    }
}

#[test]
fn a_parent_in_an_earlier_entry_of_the_same_batch_is_resolved_by_the_batch() {
    let ops = chain();
    let envelope = sealed(&ops);
    let expected = open_batch(envelope.clone()).expect("ouverture canonique");
    for compress in [compress_batch, compress_batch_short] {
        let compressed = compress(&envelope).expect("forme 1");
        assert_eq!(
            open_compressed_batch(&compressed, &journal_without_the_chain(&ops)),
            Ok(expected.clone())
        );
    }
}

#[test]
fn a_parent_in_a_later_entry_is_not_resolved_by_the_batch() {
    let later = state(1, Vec::new());
    let first = state(0, vec![mx_crypto::op_id(&later)]);
    let ops = [first, later];
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    assert_eq!(
        open_compressed_batch(&compressed, &journal_without_the_chain(&ops)),
        Err(BatchResolveError::Unresolved {
            entries: vec![UnresolvedEntry {
                position: 0,
                name: None,
                author: None,
                parents: vec![mx_crypto::op_id(&ops[1]).prefix()],
            }]
        })
    );
}

#[test]
fn the_bound_counts_the_internal_parents_with_the_others() {
    let a = state(0, Vec::new());
    let a_id = mx_crypto::op_id(&a);
    let ops = [a, state(1, vec![a_id])];
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let with_decoys = |decoys: usize| Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: HashMap::from([(
            a_id.prefix(),
            (1..=decoys)
                .map(|n| id_like(a_id, u8::try_from(n).expect("petit")))
                .collect(),
        )]),
    };
    let bound = MAX_RESOLUTION_TRIES;
    assert!(open_compressed_batch(&compressed, &with_decoys(bound - 1)).is_ok());
    assert_eq!(
        open_compressed_batch(&compressed, &with_decoys(bound)),
        Err(BatchResolveError::TooManyCandidates {
            combinations: bound + 1
        })
    );
}

#[test]
fn without_an_author_only_the_first_entry_lists_its_missing_parents() {
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let ops = [state(0, vec![a]), state(1, vec![b])];
    let compressed = compress_batch(&sealed(&ops)).expect("forme 1");
    let resolver = Fixed {
        authors: Vec::new(),
        names: Vec::new(),
        parents: HashMap::new(),
    };
    let fingerprint = author_fingerprint(&signer().public_key());
    assert_eq!(
        open_compressed_batch(&compressed, &resolver),
        Err(BatchResolveError::Unresolved {
            entries: vec![
                UnresolvedEntry {
                    position: 0,
                    name: None,
                    author: Some(fingerprint),
                    parents: vec![a.prefix()],
                },
                UnresolvedEntry {
                    position: 1,
                    name: None,
                    author: Some(fingerprint),
                    parents: Vec::new(),
                },
            ]
        })
    );
}

#[test]
fn a_name_of_another_class_than_the_entry_gives_an_invalid_signature() {
    let ops = [state(0, Vec::new())];
    let compressed = compress_batch_short(&sealed(&ops)).expect("forme 1");
    let resolver = Fixed {
        authors: vec![signer().public_key()],
        names: vec![obs(0).id().clone()],
        parents: HashMap::new(),
    };
    assert_eq!(
        open_compressed_batch(&compressed, &resolver),
        Err(BatchResolveError::InvalidSignature)
    );
}

#[test]
fn the_parent_candidates_of_a_compressed_proof_count_in_its_bound() {
    let (a, b) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let ops = [state(0, vec![a, b])];
    let compressed = compress_proof(&proof_of(&ops, 0)).expect("forme 2");
    let five = |id: OpId| -> Vec<OpId> {
        (1..5)
            .map(|n| id_like(id, n))
            .chain(std::iter::once(id))
            .collect()
    };
    let resolver = Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: HashMap::from([(a.prefix(), five(a)), (b.prefix(), five(b))]),
    };
    assert_eq!(
        open_compressed_proof(&compressed, &resolver).map(|_| ()),
        Err(ResolveError::TooManyCandidates { combinations: 25 })
    );
}

fn three_ops() -> Vec<Operation> {
    (0..3).map(obs).collect()
}

fn committed(text: &str) -> Vec<u8> {
    let digits: String = text.split_whitespace().collect();
    hex(&digits)
}

#[test]
fn the_reference_batch_has_its_committed_compressed_bytes() {
    let envelope = sealed(&three_ops());
    for (compress, bytes) in [
        (
            compress_batch as fn(&Envelope) -> Result<CompressedBatch, CompressError>,
            COMPRESSED_BATCH,
        ),
        (compress_batch_short, COMPRESSED_BATCH_SHORT),
    ] {
        let compressed = compress(&envelope).expect("forme 1");
        assert_eq!(compressed.encode(), committed(bytes));
        assert_eq!(CompressedBatch::decode(&committed(bytes)), Ok(compressed));
    }
}

const COMPRESSED_BATCH: &str = "8401048387762f74312f6334322f6f62732f747261636b2f30303030801b019b76daa800000044e200fc090000440000000087762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa800000044e200fc090000440000000187762f74312f6334322f6f62732f747261636b2f30303032801b019b76daa800000044e200fc09000044000000025840\
3d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408";
const COMPRESSED_BATCH_SHORT: &str = "840104838748c06ef555481328b2801b019b76daa800000044e200fc090000440000000087480601b5485c0f199a801b019b76daa800000044e200fc0900004400000001874807898354a2bac85e801b019b76daa800000044e200fc09000044000000025840\
3d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408";
const COMPRESSED_PROOF: &str = "87010587762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa800000044e200fc09000044000000010103825820a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c5820fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d5840\
3d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408";

#[test]
fn the_reference_proof_has_its_committed_compressed_bytes() {
    let compressed = compress_proof(&proof_of(&three_ops(), 1)).expect("forme 2");
    assert_eq!(compressed.encode(), committed(COMPRESSED_PROOF));
    assert_eq!(
        CompressedBatchProof::decode(&committed(COMPRESSED_PROOF)),
        Ok(compressed)
    );
}

fn batch_strategy() -> impl Strategy<Value = ([u8; 32], Vec<Operation>)> {
    any::<[u8; 32]>().prop_flat_map(|seed| {
        let author = Ed25519Signer::from_seed(seed).public_key();
        let spec = (
            any::<bool>(),
            btree_set(any::<[u8; 32]>(), 0..3),
            0_u32..1_000_000,
            vec(any::<u8>(), 0..64),
            proptest::option::of(any::<prop::sample::Index>()),
        );
        (Just(seed), vec(spec, 1..9)).prop_map(move |(seed, specs)| {
            let mut ops: Vec<Operation> = Vec::new();
            for (is_obs, parents, index, payload, earlier) in specs {
                let class = if is_obs { "obs" } else { "state" };
                let mut parents: Vec<OpId> = if is_obs {
                    Vec::new()
                } else {
                    parents.into_iter().map(OpId).collect()
                };
                if let (false, Some(pick), false) = (is_obs, earlier, ops.is_empty()) {
                    parents.push(mx_crypto::op_id(&ops[pick.index(ops.len())]));
                }
                let op = Operation::new(
                    format!("/t1/c42/{class}/track/{index:x}")
                        .parse()
                        .expect("nom"),
                    parents,
                    Hlc::from_raw(u64::from(index)),
                    author,
                    Priority::Routine,
                    payload,
                )
                .expect("opération valide");
                if !ops
                    .iter()
                    .any(|seen| mx_crypto::op_id(seen) == mx_crypto::op_id(&op))
                {
                    ops.push(op);
                }
            }
            (seed, ops)
        })
    })
}

/// Résolveur honnête d'un lot : les parents qui ne sont pas des entrées du lot.
fn journal_for(ops: &[Operation]) -> Journal {
    let in_batch: Vec<OpId> = ops.iter().map(mx_crypto::op_id).collect();
    Journal {
        keys: vec![ops[0].author()],
        ops: ops
            .iter()
            .flat_map(|op| op.parents().iter().copied())
            .filter(|parent| !in_batch.contains(parent))
            .collect(),
        names: ops.iter().map(|op| op.id().clone()).collect(),
    }
}

proptest! {
    #[test]
    fn an_opened_compressed_batch_gives_the_same_verified_ops_in_the_same_order_as_the_canonical_batch(
        (seed, ops) in batch_strategy(),
        short in any::<bool>(),
    ) {
        let envelope = seal_batch(&ops, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let compressed = if short { compress_batch_short(&envelope) } else { compress_batch(&envelope) };
        let bytes = compressed.expect("forme 1").encode();
        let reread = CompressedBatch::decode(&bytes).expect("décodage");
        let journal = journal_for(&ops);
        prop_assert_eq!(
            open_compressed_batch(&reread, &journal),
            Ok(open_batch(envelope).expect("ouverture canonique"))
        );
    }

    #[test]
    fn a_compressed_proof_opens_like_the_canonical_proof(
        (seed, ops) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        short in any::<bool>(),
    ) {
        let position = u32::try_from(at.index(ops.len())).expect("petit");
        let envelope = seal_batch_proof(&ops, position, &Ed25519Signer::from_seed(seed)).expect("preuve");
        let compressed = if short { compress_proof_short(&envelope) } else { compress_proof(&envelope) };
        let reread = CompressedBatchProof::decode(&compressed.expect("forme 2").encode()).expect("décodage");
        let journal = Journal {
            ops: ops.iter().flat_map(|op| op.parents().iter().copied()).collect(),
            ..journal_for(&ops)
        };
        prop_assert_eq!(
            open_compressed_proof(&reread, &journal),
            Ok(open_proof(envelope).expect("ouverture canonique"))
        );
    }

    #[test]
    fn replacing_any_byte_of_a_compressed_batch_fails_the_opening(
        (seed, ops) in batch_strategy(),
        at in any::<prop::sample::Index>(),
        replacement in 1_u8..=255,
        short in any::<bool>(),
    ) {
        let envelope = seal_batch(&ops, &Ed25519Signer::from_seed(seed)).expect("auteur");
        let compressed = if short { compress_batch_short(&envelope) } else { compress_batch(&envelope) };
        let mut bytes = compressed.expect("forme 1").encode();
        let at = at.index(bytes.len());
        bytes[at] ^= replacement;
        let journal = journal_for(&ops);
        let opened = CompressedBatch::decode(&bytes)
            .ok()
            .and_then(|batch| open_compressed_batch(&batch, &journal).ok());
        prop_assert!(opened.is_none());
    }

    #[test]
    fn arbitrary_bytes_never_panic_the_decoding_nor_the_opening(
        bytes in vec(any::<u8>(), 0..400),
    ) {
        let resolver = Fixed { authors: Vec::new(), names: Vec::new(), parents: HashMap::new() };
        if let Ok(batch) = CompressedBatch::decode(&bytes) {
            let _ = open_compressed_batch(&batch, &resolver);
        }
        if let Ok(proof) = CompressedBatchProof::decode(&bytes) {
            let _ = open_compressed_proof(&proof, &resolver);
        }
    }
}

#[test]
fn two_parents_sharing_a_prefix_cannot_be_compressed_in_a_batch_or_a_proof() {
    let a = OpId([0x33; 32]);
    let b = id_like(a, 0x34);
    let ops = [state(1, vec![a, b]), obs(2)];
    let refused = || Err(CompressError::ParentPrefixCollision(a.prefix()));
    let batch = seal_batch(&ops, &signer()).expect("lot");
    assert_eq!(compress_batch(&batch).map(|_| ()), refused());
    assert_eq!(compress_batch_short(&batch).map(|_| ()), refused());
    for position in [0, 1] {
        let proof = seal_batch_proof(&ops, position, &signer()).expect("preuve");
        let expected = if position == 0 { refused() } else { Ok(()) };
        assert_eq!(compress_proof(&proof).map(|_| ()), expected);
        assert_eq!(compress_proof_short(&proof).map(|_| ()), expected);
    }
}

fn announcing_two_parents(entry: Value, first: OpId, second: OpId) -> Value {
    let Value::Array(mut fields) = entry else {
        panic!("entrée attendue");
    };
    fields[1] = Value::Array(vec![
        Value::Bytes(first.prefix().0.to_vec()),
        Value::Bytes(second.prefix().0.to_vec()),
    ]);
    Value::Array(fields)
}

fn faulty_resolver(signed: OpId, other: OpId) -> Fixed {
    Fixed {
        authors: vec![signer().public_key()],
        names: Vec::new(),
        parents: HashMap::from([
            (signed.prefix(), vec![signed]),
            (other.prefix(), vec![signed]),
        ]),
    }
}

fn unresolved_other(other: OpId) -> ResolveError {
    ResolveError::Unresolved {
        name: None,
        author: None,
        parents: vec![other.prefix()],
    }
}

fn batch_and_proof_announcing_two_parents() -> (CompressedBatch, CompressedBatchProof, OpId, OpId) {
    let (signed, other) = (OpId([0x33; 32]), OpId([0x44; 32]));
    let ops = [state(1, vec![signed])];
    let Value::Array(mut fields) =
        Value::decode(&compress_batch(&sealed(&ops)).expect("forme 1").encode()).expect("décodage")
    else {
        panic!("tableau attendu");
    };
    let Value::Array(entries) = fields[2].clone() else {
        panic!("entrées attendues");
    };
    fields[2] = Value::Array(
        entries
            .into_iter()
            .map(|entry| announcing_two_parents(entry, signed, other))
            .collect(),
    );
    let batch = CompressedBatch::decode(&Value::Array(fields).encode().expect("profondeur"))
        .expect("décodage");
    let Value::Array(mut fields) = Value::decode(
        &compress_proof(&proof_of(&ops, 0))
            .expect("forme 2")
            .encode(),
    )
    .expect("décodage") else {
        panic!("tableau attendu");
    };
    fields[2] = announcing_two_parents(fields[2].clone(), signed, other);
    let proof = CompressedBatchProof::decode(&Value::Array(fields).encode().expect("profondeur"))
        .expect("décodage");
    (batch, proof, signed, other)
}

#[test]
fn a_resolver_giving_one_op_id_for_two_prefixes_cannot_open_a_batch_or_a_proof_signed_with_one_parent(
) {
    let (batch, proof, signed, other) = batch_and_proof_announcing_two_parents();
    let resolver = faulty_resolver(signed, other);
    assert!(open_compressed_batch(&batch, &resolver).is_err());
    assert!(open_compressed_proof(&proof, &resolver).is_err());
}

#[test]
fn a_parent_candidate_that_does_not_start_with_its_prefix_is_ignored_in_a_batch_and_a_proof() {
    let (batch, proof, signed, other) = batch_and_proof_announcing_two_parents();
    let resolver = faulty_resolver(signed, other);
    assert_eq!(
        open_compressed_proof(&proof, &resolver).map(|_| ()),
        Err(unresolved_other(other))
    );
    assert_eq!(
        open_compressed_batch(&batch, &resolver).map(|_| ()),
        Err(BatchResolveError::Unresolved {
            entries: vec![UnresolvedEntry {
                position: 0,
                name: None,
                author: None,
                parents: vec![other.prefix()],
            }],
        })
    );
}
