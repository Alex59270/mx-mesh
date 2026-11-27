//! Forme canonique de l'opération vue par l'API publique de `mx-core`.

use mx_core::{DataClass, Hlc, OpId, Operation, Priority, PublicKey};
use proptest::collection::{btree_set, vec};
use proptest::prelude::*;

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

#[test]
fn reference_bytes_decode_to_the_reference_operations() {
    assert_eq!(
        Operation::decode(&reference_obs_bytes()),
        Ok(reference_obs())
    );
    assert_eq!(
        Operation::decode(&reference_state_bytes()),
        Ok(reference_state())
    );
}

/// Toute opération valide, `order` comprise.
fn valid_operation() -> impl Strategy<Value = Operation> {
    let class = prop_oneof![
        Just((DataClass::Obs, "obs")),
        Just((DataClass::State, "state")),
        Just((DataClass::Order, "order")),
    ];
    let priority = prop_oneof![
        Just(Priority::Routine),
        Just(Priority::Immediate),
        Just(Priority::Flash),
    ];
    let segment = "[a-z0-9_-]{1,64}";
    (
        class,
        [segment, segment, segment, segment],
        btree_set(any::<[u8; 32]>(), 0..4),
        any::<u64>(),
        any::<[u8; 32]>(),
        priority,
        vec(any::<u8>(), 0..300),
    )
        .prop_map(
            |(
                (class, label),
                [theatre, cell, kind, id],
                parents,
                hlc,
                author,
                priority,
                payload,
            )| {
                let name = format!("/{theatre}/{cell}/{label}/{kind}/{id}");
                let parents = match class {
                    DataClass::Obs => Vec::new(),
                    DataClass::State | DataClass::Order => parents.into_iter().map(OpId).collect(),
                };
                Operation {
                    version: 1,
                    id: name.parse().expect("nom conforme"),
                    parents,
                    hlc: Hlc::from_raw(hlc),
                    author: PublicKey(author),
                    class,
                    priority,
                    payload,
                }
            },
        )
}

proptest! {
    #[test]
    fn every_valid_operation_round_trips(op in valid_operation()) {
        let bytes = op.encode().expect("opération valide");
        prop_assert_eq!(Operation::decode(&bytes), Ok(op));
    }
}
