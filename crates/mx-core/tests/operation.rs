//! Forme canonique de l'opération vue par l'API publique de `mx-core`.

use mx_core::{CodecError, DataClass, Hlc, NameError, OpId, Operation, Priority, PublicKey, Value};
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

/// Les 8 champs de l'opération `state` de référence, pour en fausser un.
fn fields() -> Vec<Value> {
    match Value::decode(&reference_state_bytes()) {
        Ok(Value::Array(fields)) => fields,
        other => panic!("tableau attendu : {other:?}"),
    }
}

/// Opération `state` de référence dont le champ `index` est remplacé.
fn with_field(index: usize, value: Value) -> Vec<u8> {
    let mut fields = fields();
    fields[index] = value;
    Value::Array(fields).encode().expect("peu profond")
}

fn parents(ids: &[u8]) -> Value {
    Value::Array(ids.iter().map(|&b| Value::Bytes(vec![b; 32])).collect())
}

fn text(s: &str) -> Value {
    Value::Text(s.to_owned())
}

#[test]
fn each_broken_rule_is_refused_with_its_error() {
    let cases = [
        (0, Value::Unsigned(2), CodecError::UnsupportedVersion(2)),
        (0, Value::Unsigned(256), CodecError::UnsupportedVersion(256)),
        (
            1,
            text("t1/c42/state/track/7f3a"),
            CodecError::Name(NameError::MissingLeadingSlash),
        ),
        (
            1,
            text("/t1/c42/state/track"),
            CodecError::Name(NameError::SegmentCount(4)),
        ),
        (2, parents(&[2, 1]), CodecError::UnsortedParents),
        (2, parents(&[1, 1]), CodecError::UnsortedParents),
        (2, parents(&[1, 3, 2]), CodecError::UnsortedParents),
        (
            5,
            Value::Unsigned(0),
            CodecError::ClassMismatch {
                field: DataClass::Obs,
                name: DataClass::State,
            },
        ),
        (5, Value::Unsigned(3), CodecError::UnknownClassCode(3)),
        (5, Value::Unsigned(257), CodecError::UnknownClassCode(257)),
        (6, Value::Unsigned(3), CodecError::UnknownPriorityCode(3)),
        (
            6,
            Value::Unsigned(258),
            CodecError::UnknownPriorityCode(258),
        ),
    ];
    for (index, value, error) in cases {
        let bytes = with_field(index, value);
        assert_eq!(Operation::decode(&bytes), Err(error), "champ {index}");
    }
}

#[test]
fn an_observation_with_parents_is_refused() {
    let mut fields = fields();
    fields[1] = text("/t1/c42/obs/track/7f3a");
    fields[5] = Value::Unsigned(0);
    let bytes = Value::Array(fields).encode().expect("peu profond");
    assert_eq!(
        Operation::decode(&bytes),
        Err(CodecError::ObservationWithParents)
    );
}

/// Ce qui s'encode se décode : une opération invalide ne s'encode pas.
#[test]
fn an_invalid_operation_does_not_encode() {
    let state = reference_state();
    let cases = [
        (
            Operation {
                version: 2,
                ..state.clone()
            },
            CodecError::UnsupportedVersion(2),
        ),
        (
            Operation {
                class: DataClass::Order,
                ..state.clone()
            },
            CodecError::ClassMismatch {
                field: DataClass::Order,
                name: DataClass::State,
            },
        ),
        (
            Operation {
                parents: vec![OpId([2; 32]), OpId([1; 32])],
                ..state.clone()
            },
            CodecError::UnsortedParents,
        ),
        (
            Operation {
                parents: vec![OpId([1; 32]); 2],
                ..state.clone()
            },
            CodecError::UnsortedParents,
        ),
        (
            Operation {
                parents: state.parents.clone(),
                ..reference_obs()
            },
            CodecError::ObservationWithParents,
        ),
    ];
    for (op, error) in cases {
        assert_eq!(op.encode(), Err(error), "{op:?}");
    }
}
