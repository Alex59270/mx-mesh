//! Réception d'une écriture retirée qu'une écriture en attente cite : gardée à part, puis rangée
//! avec elle.

use mx_core::{OpId, Operation};
use mx_engine::{Action, Ingestion, Output};
use mx_ports::Store;

use crate::cut_parents::{node, put, receive, revoke, sorted, BASE, CAPTURED, ENTITY, HONEST};
use crate::support::{set, state_at, verified};

/// Une écriture `state` de `seed` datée `BASE + offset`, et son identifiant.
fn write_at(seed: [u8; 32], offset: u64, parents: &[OpId]) -> (Operation, OpId) {
    let value = set(&offset.to_be_bytes());
    let op = state_at(seed, ENTITY, BASE + offset, parents.to_vec(), value);
    let id = verified(&op, seed).id();
    (op, id)
}

fn published(output: &Output) -> usize {
    output
        .actions
        .iter()
        .filter(|action| matches!(action, Action::Publish(_)))
        .count()
}

#[test]
fn a_cut_parent_is_ranged_with_the_waiting_write_that_cites_it() {
    let mut engine = node();
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    let (cut, cut_id) = write_at(CAPTURED, 100, &[valid]);
    let (above, above_id) = write_at(HONEST, 900, &[cut_id]);

    let waiting = receive(&mut engine, &above, HONEST);
    assert!(
        matches!(
            waiting.ingestions.as_slice(),
            [Ingestion::AwaitingParents { .. }]
        ),
        "{:?}",
        waiting.ingestions
    );
    let output = receive(&mut engine, &cut, CAPTURED);

    assert_eq!(
        output.ingestions,
        [Ingestion::KeptAside(cut_id), Ingestion::Inserted(above_id)]
    );
    assert_eq!(published(&output), 1);
    assert_eq!(
        sorted(
            engine
                .store()
                .entity_ops(&crate::support::name(ENTITY))
                .expect("lecture")
        ),
        sorted(vec![valid, cut_id, above_id])
    );
}
