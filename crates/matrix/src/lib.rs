//! Façade publique : assemble le moteur sans entrées-sorties (`mx-engine`) avec un adaptateur
//! hôte et un transport, et pilote la boucle (écritures de l'hôte, trames, échéances).
#![forbid(unsafe_code)]

mod builder;
mod config;
mod identity;
mod node;

pub use builder::{BuildError, LinkKind, Missing, NodeBuilder};
pub use config::{ConfigError, NodeConfig};
pub use mx_engine::{Action, ClockFault, EngineError, FrameBudget, HostTime};
pub use mx_metrics::{Category, Energy, Levels, LinkKey, RejectReason, Snapshot, Traffic};
pub use mx_ports as ports;
pub use node::{Node, NodeError, Notice};
pub use {mx_core, mx_crypto, mx_registry};
