//! Les exemples hexadécimaux de `docs/FORMAT.md` (annexe A) sont ceux du code : chaque bloc
//! ```` ```hex <nom> ```` y est relu et comparé à ce que produisent `mx-core` et `mx-crypto`.
//! Une ligne d'un bloc a la forme `octets | commentaire` ; `@nom | …` reprend un autre bloc.

use ed25519_dalek::{Signature as DalekSignature, VerifyingKey};
use mx_core::{Attestation, Envelope, Hlc, Operation, Priority};
use mx_crypto::{
    author_fingerprint, compress, compress_short, name_short_id, op_id, open, open_batch, seal,
    seal_batch,
};
use mx_ports::Signer;

#[path = "common/hex.rs"]
mod hex;
#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;

const FORMAT: &str = include_str!("../../../docs/FORMAT.md");

/// Octets du bloc ```` ```hex <tag> ````, commentaires retirés, blocs repris inclus.
fn block(tag: &str) -> Vec<u8> {
    let opening = format!("```hex {tag}");
    let mut lines = FORMAT.lines().skip_while(|line| line.trim_end() != opening);
    assert!(lines.next().is_some(), "bloc `{tag}` absent de FORMAT.md");
    let mut bytes = Vec::new();
    for line in lines.take_while(|line| !line.starts_with("```")) {
        let content = line.split('|').next().unwrap_or_default().trim();
        if let Some(included) = content.strip_prefix('@') {
            bytes.extend(block(included.trim()));
            continue;
        }
        let digits: String = content.split_whitespace().collect();
        assert!(
            digits.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')),
            "bloc `{tag}` : octets illisibles dans {line:?}"
        );
        bytes.extend(hex::hex(&digits));
    }
    bytes
}

fn sealed_obs() -> Envelope {
    seal(&reference::obs(32), &reference::signer()).expect("auteur du signataire")
}

#[test]
fn the_obs_operation_of_the_document_is_the_canonical_encoding() {
    assert_eq!(block("obs-op"), reference::obs(32).encode());
}

#[test]
fn the_obs_envelope_of_the_document_is_the_unit_form_and_opens() {
    let bytes = block("obs-enveloppe-0");
    assert_eq!(bytes, sealed_obs().encode());
    let decoded = Envelope::decode(&bytes).expect("forme canonique");
    assert!(open(decoded).is_ok());
}

#[test]
fn the_op_id_and_the_signed_message_of_the_document_are_the_hash_and_its_context() {
    let id = op_id(&reference::obs(32));
    assert_eq!(block("obs-op-id"), id.0);
    assert_eq!(
        block("obs-message-signe"),
        [&b"mx/v1/sig-op"[..], &id.0].concat()
    );
}

#[test]
fn the_short_references_of_the_document_are_the_prefixes_of_the_domain_hashes() {
    let obs = reference::obs(32);
    assert_eq!(
        block("obs-empreinte-auteur"),
        author_fingerprint(&obs.author()).0
    );
    assert_eq!(block("obs-id-court"), name_short_id(obs.id()).0);
}

#[test]
fn the_compressed_forms_of_the_document_are_those_of_the_code() {
    let envelope = sealed_obs();
    assert_eq!(
        block("obs-compressee"),
        compress(&envelope).expect("forme 0").encode()
    );
    assert_eq!(
        block("obs-compressee-courte"),
        compress_short(&envelope).expect("forme 0").encode()
    );
}

fn batch_operation(index: u32) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:04x}")
            .parse()
            .expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        reference::signer().public_key(),
        Priority::Routine,
        index.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

#[test]
fn the_merkle_example_of_the_document_is_the_root_the_batch_signature_covers() {
    let ops: Vec<Operation> = (0..3).map(batch_operation).collect();
    let Envelope::Batch { root_signature, .. } =
        seal_batch(&ops, &reference::signer()).expect("lot")
    else {
        panic!("seal_batch rend un lot entier");
    };
    let key = VerifyingKey::from_bytes(&reference::signer().public_key().0).expect("clé");
    let message = block("lot-3-message-racine");
    assert_eq!(
        message,
        [
            &b"mx/v1/sig-batch-root"[..],
            &3_u32.to_be_bytes(),
            &block("lot-3-racine")
        ]
        .concat()
    );
    assert!(key
        .verify_strict(&message, &DalekSignature::from_bytes(&root_signature.0))
        .is_ok());
}

#[test]
fn the_leaves_and_the_node_of_the_document_are_the_siblings_of_the_proofs() {
    let ops: Vec<Operation> = (0..3).map(batch_operation).collect();
    let envelope = seal_batch(&ops, &reference::signer()).expect("lot");
    let opened = open_batch(envelope).expect("lot ouvert");
    let siblings = |position: usize| match opened[position].attestation() {
        Attestation::BatchProof { siblings, .. } => siblings.clone(),
        Attestation::Unit(_) => panic!("un lot donne des preuves"),
    };
    let [leaf_0, leaf_1, leaf_2, node_01] = [
        block("lot-3-feuille-0"),
        block("lot-3-feuille-1"),
        block("lot-3-feuille-2"),
        block("lot-3-noeud-01"),
    ];
    assert_eq!(siblings(0), vec![leaf_1.as_slice(), leaf_2.as_slice()]);
    assert_eq!(siblings(1), vec![leaf_0.as_slice(), leaf_2.as_slice()]);
    assert_eq!(siblings(2), vec![node_01.as_slice()]);
}
