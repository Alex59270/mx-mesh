//! Vecteurs de référence du lot entier (forme 1) : signatures de racine pour N = 1, 2, 3, 5, 8,
//! 10 et 50, octets d'un lot entier et preuves d'inclusion. Valeurs calculées à part, par un
//! script Python indépendant (`blake3`, `cryptography`) qui reprend la RFC 9162 §2.1 et les
//! contextes de D-039 sans partager de code avec `mx-crypto`.

use mx_core::{Attestation, Envelope, Hlc, Operation, Priority, Signature};
use mx_crypto::{open_batch, seal_batch, Ed25519Signer};
use mx_ports::Signer;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().expect("longueur")
}

/// `(N, signature de la racine)` : Ed25519 de la graine de référence sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine`.
const ROOT_SIGNATURES: [(u32, &str); 7] = [
    (1, "276a8c979ad286f9404e7bb11fd6097387cb8883f4571cdcc890e98ebec54442633eadc17c0bf9c6adf159126a6ff93cf47ff4297ae896b984565db675a7b208"),
    (2, "f608d9b9024eed8560b18b2543497d1b1c55b1864e498391d3e891b387f7e872c6e611ac3776f7ac380c551eb2d0355265f49ae289e9d2c27a8a5fa070ea1301"),
    (3, "7fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709"),
    (5, "7b5c0d5a59eded73c666d7cc61a62f26cfcde289af362cfce32b39aefd466fa24bbbd440c81f4bbeebdb14961113bb032c916e2e8a087f5ecc3736b2988ea603"),
    (8, "0b69c18f65cba594de57add383c589172f1d25feb72c39ef13f89f1326d1308598877d73df6364876da16af223d864528515fdbce80202a4885fe3d53b53ea0c"),
    (10, "d0d2228006f3d86e9e90787894b12443486e8bc02dfb7a51fba9fe6c828ed9d416d104f1f997dced93d66eb9038e82f97765c1fff3f6a4e7584ad5aab71c1305"),
    (50, "39ad7826de50a907c93b241eb94c710e87266b54caeaf6902601e6c3ca413277706c022d7e835d733b4b0d68e3935f98eb5dfc45bf8866194fa7de2f9fae5002"),
];

/// `(N, racine de Merkle)` des mêmes lots, en clair.
const ROOTS: [(u32, &str); 7] = [
    (
        1,
        "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec137",
    ),
    (
        2,
        "6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79",
    ),
    (
        3,
        "28bb3a835ec906f5805c087a3a3d465f49e303b067f02244114aadc0fe3dcc0a",
    ),
    (
        5,
        "43e80c066df68f37f925ad0d1ce4fd5737523eb6a92166cdf07ba86a465f2755",
    ),
    (
        8,
        "86635bf4038c52f0517cf6f6c005fb4f16cd8cd9a8afcacdbf6b7a9c2b1d329d",
    ),
    (
        10,
        "3d3511c7f2a605cc8827fc087b5a25eb5684ad6ad59ab797579c0e5c833e5803",
    ),
    (
        50,
        "5ead3d039a4cc01505189205dd13011953edd0b0749ff05b570562acc6e52cc2",
    ),
];

const THREE_OP_BATCH: &str = "840101838801762f74312f6334322f6f62732f747261636b2f30303030801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000008801762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000018801762f74312f6334322f6f62732f747261636b2f30303032801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c0000440000000258407fc302bcd846c679c496f3c47be11486633413a4930ec3b4f495ad746444c0da78bbba5672f2d3c90c2c27d60abac576869479425acd4bfac3237da7fc0a6709";

const LEAF_0: &str = "cd7cf59262a3b5f6ef89595648d1d6144031ff8b4c05f779854d4dd8f9aec137";
const LEAF_1: &str = "ff3ee332303856ca3cd455e141fa37502bb55444c0700e1f3af7737adc6ab64b";
const LEAF_2: &str = "4828da28917838406267a7e9acbf8fdc0f29dccf3e9dbe3488baec744fec1729";
const NODE_01: &str = "6c446b3658205a4c312286d856a2a6b878e052ebca26a07f3bb0ebbcb7518a79";

fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([0x07; 32])
}

fn operation(index: u32) -> Operation {
    Operation::new(
        format!("/t1/c42/obs/track/{index:04x}")
            .parse()
            .expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        signer().public_key(),
        Priority::Routine,
        index.to_be_bytes().to_vec(),
    )
    .expect("obs sans parent")
}

fn operations(size: u32) -> Vec<Operation> {
    (0..size).map(operation).collect()
}

#[test]
fn the_root_signatures_of_the_reference_batches_are_the_committed_ones() {
    let signer = signer();
    for (size, signature) in ROOT_SIGNATURES {
        let envelope = seal_batch(&operations(size), &signer).expect("auteur du signataire");
        assert_eq!(
            envelope,
            Envelope::Batch {
                ops: operations(size),
                root_signature: Signature(array(signature)),
            },
            "N = {size}"
        );
    }
}

#[test]
fn the_committed_signatures_sign_the_committed_roots() {
    let key = ed25519_dalek::VerifyingKey::from_bytes(&signer().public_key().0).expect("clé");
    for ((size, root), (same_size, signature)) in ROOTS.into_iter().zip(ROOT_SIGNATURES) {
        assert_eq!(size, same_size);
        let message = [
            b"mx/v1/sig-batch-root".as_slice(),
            &size.to_be_bytes(),
            &hex(root),
        ]
        .concat();
        key.verify_strict(
            &message,
            &ed25519_dalek::Signature::from_bytes(&array(signature)),
        )
        .unwrap_or_else(|_| panic!("N = {size}"));
    }
}

#[test]
fn a_three_operation_batch_has_its_committed_bytes() {
    let envelope = seal_batch(&operations(3), &signer()).expect("auteur");
    assert_eq!(envelope.encode(), hex(THREE_OP_BATCH));
}

#[test]
fn the_committed_bytes_open_to_three_operations_with_their_committed_proofs() {
    let envelope = Envelope::decode(&hex(THREE_OP_BATCH)).expect("octets canoniques");
    let opened = open_batch(envelope).expect("ouverture");
    let root_signature = Signature(array(ROOT_SIGNATURES[2].1));
    let siblings = [
        vec![array(LEAF_1), array(LEAF_2)],
        vec![array(LEAF_0), array(LEAF_2)],
        vec![array(NODE_01)],
    ];
    assert_eq!(opened.len(), 3);
    for (position, (verified, siblings)) in (0..).zip(opened.iter().zip(siblings)) {
        assert_eq!(verified.op(), &operation(position));
        assert_eq!(
            verified.attestation(),
            &Attestation::BatchProof {
                position,
                batch_size: 3,
                siblings,
                root_signature,
            }
        );
    }
}
