//! Scellement et ouverture de la forme 0, vus par l'API publique de `mx-crypto`.

use mx_core::{
    Attestation, Envelope, Hlc, OpId, Operation, Priority, PublicKey, Signature, VerifiedOp,
};
use mx_crypto::{op_id, open, seal, Ed25519Signer, OpenError, SealError};
use mx_ports::Signer;
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

#[path = "../examples/surcout/reference.rs"]
mod reference;

fn open_bytes(bytes: &[u8]) -> Result<VerifiedOp, String> {
    let envelope = Envelope::decode(bytes).map_err(|error| error.to_string())?;
    open(envelope).map_err(|error| error.to_string())
}

fn signed_by(signer: &Ed25519Signer, message: &[u8]) -> Envelope {
    let op = reference::state(32);
    assert_eq!(op.author(), signer.public_key());
    Envelope::Unit {
        op,
        signature: signer.sign(message),
    }
}

#[test]
fn a_sealed_reference_operation_opens_with_its_op_id_and_unit_attestation() {
    let signer = reference::signer();
    for op in [reference::obs(32), reference::state(32)] {
        let Envelope::Unit { signature, .. } = seal(&op, &signer).expect("auteur") else {
            panic!("forme 0 attendue");
        };
        let bytes = seal(&op, &signer)
            .expect("auteur")
            .encode()
            .expect("forme 0");
        let opened = open_bytes(&bytes).expect("ouverture");
        assert_eq!(opened.id(), op_id(&op));
        assert_eq!(opened.op(), &op);
        assert_eq!(opened.attestation(), &Attestation::Unit(signature));
    }
}

fn operation_by(author: PublicKey) -> impl Strategy<Value = Operation> {
    let segment = "[a-z0-9_-]{1,64}";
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
    fn sealing_then_opening_gives_back_the_operation_and_its_op_id(
        (seed, op) in seed_and_operation(),
    ) {
        let signer = Ed25519Signer::from_seed(seed);
        let bytes = seal(&op, &signer).expect("auteur").encode().expect("forme 0");
        let opened = open_bytes(&bytes).expect("ouverture");
        prop_assert_eq!(opened.op(), &op);
        prop_assert_eq!(opened.id(), op_id(&op));
    }

    #[test]
    fn replacing_any_byte_of_a_sealed_envelope_fails_the_opening(
        (seed, op) in seed_and_operation(),
        at in any::<prop::sample::Index>(),
        replacement in 1_u8..=255,
    ) {
        let mut bytes = seal(&op, &Ed25519Signer::from_seed(seed)).expect("auteur").encode().expect("forme 0");
        let at = at.index(bytes.len());
        bytes[at] ^= replacement;
        prop_assert!(open_bytes(&bytes).is_err());
    }
}

#[test]
fn flipping_any_single_bit_of_a_reference_envelope_fails_the_opening() {
    let signer = reference::signer();
    for op in [reference::obs(32), reference::state(32)] {
        let bytes = seal(&op, &signer)
            .expect("auteur")
            .encode()
            .expect("forme 0");
        for at in 0..bytes.len() {
            for bit in 0..8 {
                let mut altered = bytes.clone();
                altered[at] ^= 1 << bit;
                assert!(
                    open_bytes(&altered).is_err(),
                    "octet {at}, bit {bit} accepté"
                );
            }
        }
    }
}

#[test]
fn a_signature_made_under_another_context_is_refused() {
    let signer = reference::signer();
    let id = op_id(&reference::state(32));
    let batch_root = [
        b"mx/v1/sig-batch-root".as_slice(),
        &1_u32.to_be_bytes(),
        &id.0,
    ]
    .concat();
    let other_id = [b"mx/v1/sig-op".as_slice(), &[0; 32]].concat();
    for message in [id.0.to_vec(), batch_root, other_id] {
        assert_eq!(
            open(signed_by(&signer, &message)),
            Err(OpenError::InvalidSignature)
        );
    }
    let valid = [b"mx/v1/sig-op".as_slice(), &id.0].concat();
    assert!(open(signed_by(&signer, &valid)).is_ok());
}

/// Les huit points d'ordre faible d'Ed25519, sous leur forme sur 32 octets.
const WEAK_KEYS: [&str; 8] = [
    "0100000000000000000000000000000000000000000000000000000000000000",
    "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
    "0000000000000000000000000000000000000000000000000000000000000000",
    "0000000000000000000000000000000000000000000000000000000000000080",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
    "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
    "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
];

fn key(hex: &str) -> PublicKey {
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hexadécimal"))
        .collect();
    PublicKey(bytes.try_into().expect("32 octets"))
}

fn envelope_by(author: PublicKey, signature: [u8; 64]) -> Envelope {
    let op = Operation::new(
        "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(0),
        author,
        Priority::Routine,
        Vec::new(),
    )
    .expect("state");
    Envelope::Unit {
        op,
        signature: Signature(signature),
    }
}

#[test]
fn weak_public_keys_are_refused_even_with_the_signature_that_a_lax_check_accepts() {
    let mut identity_signature = [0; 64];
    identity_signature[0] = 1;
    for weak in WEAK_KEYS {
        assert_eq!(
            open(envelope_by(key(weak), identity_signature)),
            Err(OpenError::WeakPublicKey(key(weak))),
            "clé {weak}"
        );
    }
}

#[test]
fn a_public_key_that_is_not_a_curve_point_is_refused() {
    let mut not_a_point = [0; 32];
    not_a_point[0] = 2;
    assert_eq!(
        open(envelope_by(PublicKey(not_a_point), [0; 64])),
        Err(OpenError::InvalidPublicKey(PublicKey(not_a_point)))
    );
}

#[test]
fn sealing_refuses_an_operation_whose_author_is_not_the_signer() {
    let signer = Ed25519Signer::from_seed([0x09; 32]);
    let op = reference::obs(32);
    assert_eq!(
        seal(&op, &signer),
        Err(SealError::AuthorMismatch {
            author: op.author(),
            signer: signer.public_key(),
        })
    );
}

#[test]
fn a_batch_envelope_does_not_open_yet() {
    let batch = Envelope::Batch {
        ops: vec![reference::obs(32)],
        root_signature: Signature([0; 64]),
    };
    assert_eq!(open(batch), Err(OpenError::UnsupportedForm));
}
