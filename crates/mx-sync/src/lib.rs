//! Implémentation du port `Reconciler` : réconciliation d'ensembles par plages (range-based
//! set reconciliation), messages bornés par le budget d'une trame (voir docs/PLAN.md §3).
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

mod config;
mod core;
mod fingerprint;
mod frame;
mod heads;
mod ids;
mod pos;
mod range;
mod sessions;

pub use config::{RangeConfig, WorkLimits, MIN_BUDGET_BYTES, MIN_WORK_UNITS};
pub use core::send_window;
pub use frame::{is_request, message_priority, message_session};
pub use heads::NaiveHeads;
pub use ids::NaiveIds;
pub use range::RangeReconciler;
