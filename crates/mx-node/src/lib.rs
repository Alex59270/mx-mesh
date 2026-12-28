//! Programme d'un nœud mx relié à un serveur TAK : sa configuration, ses clés et ses droits (mode
//! d'emploi dans le `README.md` du crate).
#![forbid(unsafe_code)]

mod config;
mod create;
mod files;
mod hex;
mod node;
mod rights;
mod syntax;

pub use config::{Config, ConfigError};
pub use create::{create, system_entropy, CreateError};
pub use files::FileError;
pub use node::{AssembleError, Assembled};
pub use rights::{OperationFault, OperationRank, Right, Rights, RightsError};
pub use syntax::TomlFault;
