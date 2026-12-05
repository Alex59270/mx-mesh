//! Vecteurs de référence du lot entier (forme 1) : signatures de racine pour N = 1, 2, 3, 5, 8,
//! 10 et 50, octets d'un lot entier et preuves d'inclusion. Signatures et octets régénérés par le
//! code ; racines et chemins recoupés avec un script Python indépendant (`hashlib`) qui reprend
//! la RFC 9162 §2.1 et les contextes de hachage spécifiés sans partager de code avec `mx-crypto`.

use mx_core::{Attestation, Envelope, Hlc, Operation, Priority, Signature};
use mx_crypto::{open_batch, seal_batch, Ed25519Signer};
use mx_ports::Signer;

#[path = "common/hex.rs"]
mod hex;

use hex::hex;

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().expect("longueur")
}

/// `(N, signature de la racine)` : Ed25519 de la graine de référence sur
/// `"mx/v1/sig-batch-root" ‖ N ‖ racine`.
const ROOT_SIGNATURES: [(u32, &str); 7] = [
    (1, "deecbc90a4201863f4b00cafa03cc25b0bffa1e814b0c289751033463b322987c268dc3c9e4a15afd49ce775400d62640c8ea0c8640f75d2bd2eb09ce99d2c0b"),
    (2, "b83a1a06e0559a8deb34944e9772332a95475c174e0a94d025459ce1c3594609f0bbd7a09d700d8ba4c7be6ee78203a867ebc5b5f7c273c7444dec802ef32606"),
    (3, "3d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408"),
    (5, "c7496b668e626f4b6740aa1306a86ef43f9d5944a3ca00afa22e2629bb1464f27610a5d0871470bc0cd758bcf58fe67304552019cf40797df9088d9ed1a3f40b"),
    (8, "e55ec3dd87a88fc4c159bee740a22582ece10e9d06a76f1cfa7fa43685753802af05ffbfff44ea4b357a2529c06db48c6a7a63d1c9881a0bf88ee5849244980e"),
    (10, "82e9670d7b68f953a664e8b24abfec966c98066d2893ea06e16f625c6024bb79d12292165fe4de78803355afeec141fe1c0345c93cd801aebcde66d17279fd0d"),
    (50, "10db942ffae0db0ef098af7cfda68b87bbe9b05c4be2545d87b399066bab095fd8a27eef3c98deed3a5c916a77c5395df57c9cacc3964b78f35607b184cf7e08"),
];

/// `(N, racine de Merkle)` des mêmes lots, en clair.
const ROOTS: [(u32, &str); 7] = [
    (
        1,
        "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c",
    ),
    (
        2,
        "128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda",
    ),
    (
        3,
        "f94207a553e23605e5c3cf964d2ea4d5bf7395991c7c7e1e3c0c543270b6b435",
    ),
    (
        5,
        "931bb1dfeaaf29c6542c49b817500f2023870bda697123dea2d8a665b0be1ef3",
    ),
    (
        8,
        "f4e8a94c35ff28a61b17edb54c419bd9a91c12f63ea90d3e82ec08d4fa19a3ec",
    ),
    (
        10,
        "3de4490d05d1d2419d5eaa09094bef2df57d8b795dc191ef2e4f7a12e0167164",
    ),
    (
        50,
        "a6be92f87c67aa19c61814bfc0e4db03fee169f99a2186b1e5d3d75f333a5dd5",
    ),
];

const THREE_OP_BATCH: &str = "840101838801762f74312f6334322f6f62732f747261636b2f30303030801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000008801762f74312f6334322f6f62732f747261636b2f30303031801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c000044000000018801762f74312f6334322f6f62732f747261636b2f30303032801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c0000440000000258403d08166eda72c0072529c830a0c566bc81842a8a64f9c6883571992d85cc1088b696771ac47a81840d0d0ca24a3973f27c37502aced5d1186cb0f528e9e5e408";

const LEAF_0: &str = "a429e91170a6561b6d40ac6344a23c397e412e9c4038105252d7409db9089e1c";
const LEAF_1: &str = "62fa83db01405611288024c47fe8acddd09041c19f2f46f7929ed1be8136f6d2";
const LEAF_2: &str = "fbefb38d22373f4311c8070cdb042287fcf8bb80746989b0d15a7c27311a2d5d";
const NODE_01: &str = "128c8b4164dfe7014e6669df58a6411ddd01ee0beb13d39e31821d26c5a9bbda";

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
