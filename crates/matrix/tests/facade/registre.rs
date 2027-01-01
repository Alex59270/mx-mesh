//! Un registre plus grand que la rafale de vérifications arrive en entier à un voisin neuf : la
//! façade garde les trames qu'elle ne peut pas encore donner au moteur.

use matrix::mx_core::{Hlc, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{seal_verified, Ed25519Signer};
use matrix::mx_registry;
use matrix::ports::{Signer, Store};
use mx_store_mem::MemStore;

use crate::common::*;
use crate::node::{builder, run};

/// `count` enrôlements de l'administrateur.
fn enrolments(count: u16) -> Vec<VerifiedOp> {
    (0..count)
        .map(|rank| {
            let mut seed = [0x33; 32];
            seed[..2].copy_from_slice(&rank.to_be_bytes());
            let (entity, payload) =
                mx_registry::enrolment("t1", &Ed25519Signer::from_seed(seed).public_key())
                    .expect("enrôlement");
            let op = Operation::new(
                entity,
                Vec::new(),
                Hlc::from_raw(2_000 + u64::from(rank)),
                admin().public_key(),
                Priority::Flash,
                payload,
            )
            .expect("opération");
            let (_, verified) = seal_verified(op, &admin()).expect("scellement");
            verified
        })
        .collect()
}

#[test]
fn a_new_neighbor_gets_a_registry_of_400_operations() {
    let (wire_a, wire_b) = Wire::pair(1, 2);
    let (host_a, host_b) = (Host::default(), Host::default());
    let mut store = MemStore::new();
    for op in enrolments(400) {
        store.insert(op).expect("insertion");
    }
    let mut a = builder(1, &host_a, &wire_a)
        .store(store)
        .neighbor(neighbor(2))
        .build()
        .expect("a");
    let mut b = builder(2, &host_b, &wire_b)
        .neighbor(neighbor(1))
        .build()
        .expect("b");

    run(&mut a, &mut b, 0, 100);

    let held = b
        .store()
        .sync_keys(None, usize::MAX)
        .expect("lecture")
        .len();
    assert_eq!(held, 400);
}
