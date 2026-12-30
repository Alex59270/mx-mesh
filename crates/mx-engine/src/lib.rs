//! Moteur du nœud, sans entrées-sorties : une machine à états synchrone qui reçoit des
//! événements (écriture locale, trame reçue, tic d'horloge) et rend des actions (trames à
//! émettre, mises à jour à publier).
//!
//! Il assemble le journal et la fusion CRDT, et reste générique sur les ports
//! `Scheduler`, `CustodyPolicy`, `AccessPolicy`, `Reconciler`, `Store` et `Signer` ;
//! l'encodage est appelé directement dans `mx-core`, le registre (y compris ses règles ACL et
//! leur politique d'accès) dans `mx-registry`. La façade `matrix` et le simulateur `mx-sim` le
//! pilotent tous deux : l'assemblage d'un nœud n'existe qu'ici (voir docs/PLAN.md,
//! proposition P-1).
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

mod admission;
mod bootstrap;
mod bucket;
mod clock_guard;
mod custody;
#[cfg(test)]
mod depth_tests;
mod emission;
mod engine;
mod frame;
mod link_table;
mod merge;
mod metrics;
mod names;
mod parents;
mod pending;
mod resolver;

pub use admission::{AdmissionConfig, ResolutionTries, VerifBudget, VerifBurst, VerifsPerSecond};
pub use clock_guard::{
    ClockFault, ClockGuardConfig, HostTime, DEFAULT_CLOCK_EARLY_CONCORDANCE,
    DEFAULT_CLOCK_EARLY_THRESHOLD, DEFAULT_CLOCK_EVIDENCE_TTL, DEFAULT_CLOCK_JUMP_TOLERANCE,
    DEFAULT_CLOCK_LATE_CONCORDANCE,
};
pub use engine::{
    Action, ClockDriftMs, ClockPullMs, Engine, EngineConfig, EngineError, Event, FailoverAfter,
    FrameBudget, Ingestion, LinkId, MaxHeadsError, MaxHeadsPerAuthor, MissingData, Output, Refusal,
    ReleasedBytes, RetransmitBudget, RetryLimit, RetrySeed, Uncommitted, DEFAULT_CUSTODY_ACK_DELAY,
    DEFAULT_ENTITY_INACTIVITY, DEFAULT_FRAME_BUDGET, DEFAULT_LINK_CREDIT_FRAMES,
    DEFAULT_MAX_CLOCK_DRIFT, DEFAULT_MAX_CLOCK_PULL, DEFAULT_MAX_HEADS_PER_AUTHOR,
    DEFAULT_NAME_DICTIONARY_CAPACITY, DEFAULT_PARENTS_ANSWER_CAPACITY,
    DEFAULT_PARENTS_FAILOVER_AFTER, DEFAULT_PARENTS_RETRY_DELAY, DEFAULT_PARENTS_RETRY_LIMIT,
    DEFAULT_PARENTS_WAIT_CAPACITY, DEFAULT_ROUTINE_FLUSH_DELAY, DEFAULT_SYNC_FRAMES_PER_TICK,
    DEFAULT_SYNC_MESSAGES_PER_TICK, DEFAULT_SYNC_PERIOD, DEFAULT_SYNC_PERIOD_MAX,
    DEFAULT_SYNC_REFILL, DEFAULT_SYNC_REQUESTS_PER_TICK, DEFAULT_SYNC_RESEND_MAX_BACKOFF,
    DEFAULT_SYNC_RESEND_MIN, DEFAULT_UNVERIFIED_WAIT_CAPACITY, MAX_PENDING_CLOCK_FAULTS,
};
pub use frame::{
    decode_frame, encode_compressed_frame, encode_custody_ack_frame, encode_envelope_frame,
    encode_frame_body, encode_name_hint_frame, encode_parents_request_frame,
    encode_registry_fingerprint_frame, encode_sync_frame, FrameBody, FrameError, NameHint,
    NameHintError, ParentsRequest, MAX_ENVELOPE_TAG_LEN, MAX_REQUEST_REFS,
};
