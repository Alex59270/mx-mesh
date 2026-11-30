//! Ouverture de plusieurs enveloppes de forme 0, vue par l'API publique de `mx-crypto`.

use ed25519_dalek::{Signature as DalekSignature, VerifyingKey};
use mx_core::{Envelope, Hlc, Operation, Priority, Signature};
use mx_crypto::{op_id, open, open_all, seal, Ed25519Signer, OpenError};
use mx_ports::Signer;
use proptest::collection::vec;
use proptest::prelude::*;

#[path = "../examples/surcout/reference.rs"]
mod reference;

fn signed_op(seed: u8, id: u64) -> Envelope {
    let signer = Ed25519Signer::from_seed([seed; 32]);
    let op = Operation::new(
        format!("/t1/c42/obs/track/{id:x}").parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(id),
        signer.public_key(),
        Priority::Routine,
        id.to_be_bytes().to_vec(),
    )
    .expect("obs");
    seal(&op, &signer).expect("auteur")
}

fn with_flipped_signature(envelope: Envelope) -> Envelope {
    let Envelope::Unit { op, mut signature } = envelope else {
        panic!("forme 0 attendue");
    };
    signature.0[40] ^= 1;
    Envelope::Unit { op, signature }
}

#[test]
fn a_valid_group_opens_like_as_many_single_openings() {
    let group: Vec<Envelope> = (0..8).map(|n| signed_op(1 + (n % 3) as u8, n)).collect();
    let expected: Vec<_> = group.iter().cloned().map(open).collect();
    assert!(expected.iter().all(Result::is_ok));
    assert_eq!(open_all(group), expected);
}

#[test]
fn in_a_group_with_one_forged_signature_only_that_one_is_refused() {
    for forged in 0..6 {
        let group: Vec<Envelope> = (0..6)
            .map(|n| {
                let envelope = signed_op(1 + (n % 2) as u8, n);
                if n == forged {
                    with_flipped_signature(envelope)
                } else {
                    envelope
                }
            })
            .collect();
        let results = open_all(group);
        for (at, result) in results.iter().enumerate() {
            if at as u64 == forged {
                assert_eq!(result, &Err(OpenError::InvalidSignature));
            } else {
                assert!(result.is_ok(), "opération {at} refusée");
            }
        }
    }
}

/// Ordre `l` du sous-groupe premier d'Ed25519, en octets petit-boutiens.
const L: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
];

/// Les points d'ordre 1 (identité) et d'ordre 2.
const WEAK_POINTS: [[u8; 32]; 2] = [
    [
        1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        0, 0,
    ],
    [
        0xec, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0x7f,
    ],
];

fn passes_verify_strict(envelope: &Envelope) -> bool {
    let Envelope::Unit { op, signature } = envelope else {
        return false;
    };
    let Ok(key) = VerifyingKey::from_bytes(&op.author().0) else {
        return false;
    };
    let message = [b"mx/v1/sig-op".as_slice(), &op_id(op).0].concat();
    key.verify_strict(&message, &DalekSignature::from_bytes(&signature.0))
        .is_ok()
}

fn tamper(envelope: Envelope, how: u8, noise: [u8; 64]) -> Envelope {
    let Envelope::Unit { op, mut signature } = envelope else {
        return envelope;
    };
    match how {
        0 => {}
        1 => signature.0 = noise,
        2 => {
            let mut carry = 0_u16;
            for (byte, order) in signature.0.iter_mut().skip(32).zip(L) {
                let sum = u16::from(*byte) + u16::from(order) + carry;
                *byte = sum.to_le_bytes()[0];
                carry = sum >> 8;
            }
        }
        3 => signature.0[..32].copy_from_slice(&WEAK_POINTS[usize::from(noise[0] & 1)]),
        _ => signature.0[usize::from(noise[0]) % 64] ^= 1 << (noise[1] % 8),
    }
    Envelope::Unit { op, signature }
}

proptest! {
    #[test]
    fn no_signature_refused_by_verify_strict_is_accepted_by_open_all(
        cases in vec((1_u8..4, any::<u64>(), 0_u8..5, any::<[u8; 64]>()), 1..8),
        torsion_at in any::<prop::sample::Index>(),
    ) {
        let mut group: Vec<Envelope> = cases
            .iter()
            .map(|(seed, id, how, noise)| tamper(signed_op(*seed, *id), *how, *noise))
            .collect();
        group.insert(torsion_at.index(group.len() + 1), torsion_forgery());
        let results = open_all(group.clone());
        prop_assert_eq!(results.len(), group.len());
        for (envelope, result) in group.into_iter().zip(results) {
            if !passes_verify_strict(&envelope) {
                prop_assert!(result.is_err());
            }
            prop_assert_eq!(result, open(envelope));
        }
    }
}

/// `R = rB + T` avec `T` d'ordre 2 et `s = r + H(R ‖ A ‖ M)·a` sur l'`OpId` de
/// `reference::state(32)` : refusée par `verify_strict`. `verify_batch` d'`ed25519-dalek` 3.0.0
/// l'accepte seule ; dans un groupe, son verdict dépend du contenu et de l'ordre.
const TORSION_SIGNATURE: &str = "feaf9d07b868cc52786305312c376563c622b0386a10d105e3c1501b28d65f7e12b35b508d1392aa5497484ac24a3eab3f10e316c0674394852973c345cfc600";

fn torsion_forgery() -> Envelope {
    let bytes: Vec<u8> = (0..TORSION_SIGNATURE.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&TORSION_SIGNATURE[at..at + 2], 16).expect("hexadécimal"))
        .collect();
    Envelope::Unit {
        op: reference::state(32),
        signature: Signature(bytes.try_into().expect("64 octets")),
    }
}

#[test]
fn a_signature_whose_r_has_a_torsion_component_is_refused_alone_and_at_any_position() {
    let forged = torsion_forgery();
    assert!(!passes_verify_strict(&forged));
    let valid = seal(&reference::obs(32), &reference::signer()).expect("auteur");
    assert_eq!(
        open_all(vec![forged.clone()]),
        vec![Err(OpenError::InvalidSignature)]
    );
    let results = open_all(vec![forged.clone(), valid.clone()]);
    assert_eq!(results[0], Err(OpenError::InvalidSignature));
    assert!(results[1].is_ok());
    let results = open_all(vec![valid, forged]);
    assert!(results[0].is_ok());
    assert_eq!(results[1], Err(OpenError::InvalidSignature));
}
