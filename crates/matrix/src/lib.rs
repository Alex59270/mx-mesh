//! Façade publique : assemble le moteur sans entrées-sorties (`mx-engine`) avec un adaptateur
//! hôte et un transport, et pilote la boucle (écritures de l'hôte, trames, échéances).
#![forbid(unsafe_code)]

mod builder; // essai
mod config; // essai
mod identity; // essai
mod node; // essai

pub use builder::{BuildError, LinkKind, Missing, NodeBuilder}; // essai
pub use config::{ConfigError, NodeConfig}; // essai
pub use mx_engine::{Action, ClockFault, EngineError, FrameBudget, HostTime}; // essai
pub use mx_ports as ports; // essai
pub use node::{Node, NodeError, Notice}; // essai
pub use {mx_core, mx_crypto, mx_registry}; // essai
