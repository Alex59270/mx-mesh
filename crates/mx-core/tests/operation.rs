//! Forme canonique de l'opération vue par l'API publique de `mx-core`.

use mx_core::{DataClass, Hlc, OpId, Operation, Priority, PublicKey};

/// 2026-01-01T00:00:00Z, compteur 0.
const HLC_2026: u64 = (1_767_225_600_000) << 16;

fn reference_obs() -> Operation {
    Operation {
        version: 1,
        id: "/t1/c42/obs/track/7f3a".parse().expect("nom conforme"),
        parents: Vec::new(),
        hlc: Hlc::from_raw(HLC_2026),
        author: PublicKey([0x11; 32]),
        class: DataClass::Obs,
        priority: Priority::Routine,
        payload: vec![0x22; 32],
    }
}

fn reference_state() -> Operation {
    Operation {
        id: "/t1/c42/state/track/7f3a".parse().expect("nom conforme"),
        parents: vec![OpId([0x33; 32])],
        class: DataClass::State,
        priority: Priority::Immediate,
        ..reference_obs()
    }
}

/// Octets écrits à la main d'après la RFC 8949, indépendamment de l'encodeur.
fn reference_obs_bytes() -> Vec<u8> {
    [
        &[0x88, 0x01, 0x76][..],
        b"/t1/c42/obs/track/7f3a",
        &[0x80],
        &[0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &[0x11; 32],
        &[0x00, 0x00],
        &[0x58, 0x20],
        &[0x22; 32],
    ]
    .concat()
}

fn reference_state_bytes() -> Vec<u8> {
    [
        &[0x88, 0x01, 0x78, 0x18][..],
        b"/t1/c42/state/track/7f3a",
        &[0x81, 0x58, 0x20],
        &[0x33; 32],
        &[0x1b, 0x01, 0x9b, 0x76, 0xda, 0xa8, 0x00, 0x00, 0x00],
        &[0x58, 0x20],
        &[0x11; 32],
        &[0x01, 0x01],
        &[0x58, 0x20],
        &[0x22; 32],
    ]
    .concat()
}

#[test]
fn reference_operations_encode_to_their_committed_bytes() {
    assert_eq!(reference_obs().encode(), Ok(reference_obs_bytes()));
    assert_eq!(reference_state().encode(), Ok(reference_state_bytes()));
}
