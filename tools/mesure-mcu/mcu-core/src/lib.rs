//! Composants `no_std + alloc` du harnais de mesure classe 0 sur émulateur MCU (#324).
#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(feature = "cle")]
pub mod cle;
pub mod corpus;
#[cfg(feature = "garde")]
pub mod garde;
pub mod metrics;
#[cfg(feature = "profondeur")]
pub mod profondeur;
pub mod runner;
pub mod signer;
pub mod store;

pub use corpus::{CorpusError, CorpusHeader, CorpusReader, CORPUS_MAGIC, CORPUS_VERSION};
pub use metrics::{scan_stack_watermark, HeapMetrics, HeapSamples, StackWatermark, STACK_SENTINEL};
pub use runner::{run_class_0, Phase, Probe, RunError, RunReport, BURST};
pub use signer::CountingSigner;
pub use store::BTreeStore;
