//! Fusion convergente : dernière valeur par entité pour `obs` (ordre `(hlc, author, OpId)`) et
//! CRDT pour `state`, fixé par le nom de l'entité : registre LWW à valeur opaque, OR-set à ajout
//! gagnant (type préfixé `set-`) ou OR-map à valeurs registres (`map-`) ou OR-set (`mapset-`).
//!
//! Les opérations `state` sont des mutations pures : la causalité n'est pas sur le fil, elle est
//! celle du journal, que l'appelant fournit par [`Causality`].
//!
//! Cœur sans entrées-sorties. Aucune logique pour la classe `order`.
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

extern crate alloc;

mod causal;
#[cfg(test)]
mod depth_tests;
mod entry;
mod error;
mod mutation;
mod ormap;
mod orset;
mod register;
mod size;
mod state;

pub use causal::Causality;
pub use entry::Entry;
pub use error::{MutationError, StateError, UnsupportedClass};
pub use mutation::{validate_payload, Mutation};
pub use state::{EntityState, Snapshot};
