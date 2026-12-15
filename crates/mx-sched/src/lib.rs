//! Implémentation du port `Scheduler` : une file par priorité, priorité stricte
//! `Flash` > `Immediate` > `Routine`, héritage de priorité, réserve `Routine` et
//! coalescence des `obs`, sous un budget d'octets par trame.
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
