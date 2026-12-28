//! Programme d'un nœud mx relié à un serveur TAK : sa configuration, ses clés, ses droits et son
//! lien vers le voisin (mode d'emploi dans le `README.md` du crate).
#![forbid(unsafe_code)]

mod config;
mod create;
mod epoch;
mod files;
mod hex;
mod link;
mod node;
mod rights;
mod settings;
mod syntax;

pub use config::{Config, ConfigError};
pub use create::{create, system_entropy, CreateError};
pub use epoch::EpochFileError;
pub use files::FileError;
pub use link::{Link, LinkCounters, LinkError};
pub use node::{AssembleError, Assembled};
pub use rights::{OperationFault, OperationRank, Right, Rights, RightsError};
pub use settings::LinkSettingError;
pub use syntax::TomlFault;
