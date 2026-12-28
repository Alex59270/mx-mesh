//! Programme d'un nœud mx relié à un serveur TAK : sa configuration, ses clés, ses droits et son
//! lien vers le voisin (mode d'emploi dans le `README.md` du crate).
#![forbid(unsafe_code)]

#[cfg(target_os = "linux")]
mod clock;
mod config;
mod create;
mod epoch;
mod files;
mod hex;
mod link;
mod node;
mod rights;
#[cfg(target_os = "linux")]
mod run;
mod settings;
mod syntax;

#[cfg(target_os = "linux")]
pub use clock::{boot_time, wall_time};
pub use config::{Config, ConfigError};
pub use create::{create, system_entropy, CreateError};
pub use epoch::EpochFileError;
pub use files::FileError;
pub use link::{Link, LinkCounters, LinkError};
pub use node::{AssembleError, Assembled};
pub use rights::{OperationFault, OperationRank, Right, Rights, RightsError};
#[cfg(target_os = "linux")]
pub use run::{run, Host, Paths, RunError, STEP_PERIOD};
pub use settings::LinkSettingError;
pub use syntax::TomlFault;
