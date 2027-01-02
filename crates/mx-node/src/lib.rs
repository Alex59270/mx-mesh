//! Programme d'un nœud mx relié à un serveur TAK ou, en mode texte, à un programme : sa
//! configuration, ses clés, ses droits et ses liens vers les voisins (mode d'emploi dans le
//! `README.md` du crate).
#![forbid(unsafe_code)]

mod cause;
mod clock;
mod config;
mod create;
mod epoch;
mod files;
mod group;
#[cfg(target_os = "linux")]
mod headroom;
mod hex;
mod init;
mod link;
mod node;
#[cfg(target_os = "linux")]
mod report;
mod reset;
mod revoke;
mod rights;
#[cfg(target_os = "linux")]
mod run;
#[cfg(target_os = "linux")]
mod serve;
mod settings;
#[cfg(target_os = "linux")]
mod signals;
#[cfg(target_os = "linux")]
mod start;
#[cfg(target_os = "linux")]
mod status;
mod syntax;
pub mod text;

pub use cause::Cause;
#[cfg(target_os = "linux")]
pub use clock::boot_time;
pub use clock::wall_time;
pub use config::{Config, ConfigError, TakFix};
pub use create::{
    create, create_chain, system_entropy, ChainLength, ChainLengthError, CreateError,
};
pub use epoch::EpochFileError;
pub use files::FileError;
#[cfg(target_os = "linux")]
pub use headroom::{Bytes, Disk, Headroom, Machine, Memory, SystemMachine};
pub use init::{init, InitError};
pub use link::{Link, LinkCounters, LinkError, LinkRank};
pub use node::{AssembleError, Assembled};
#[cfg(target_os = "linux")]
pub use report::Report;
pub use reset::{ResetJournalError, RESET_LOSSES};
pub use revoke::{
    prepare_revocation, LineFault, PreparedRevocation, RevocationRequest, RevokeError,
};
pub use rights::{OperationFault, OperationRank, Right, Rights, RightsError};
#[cfg(target_os = "linux")]
pub use run::{run, run_with_headroom, Host, Paths, RunError, STEP_PERIOD};
#[cfg(target_os = "linux")]
pub use serve::run_text;
pub use settings::LinkSettingError;
#[cfg(target_os = "linux")]
pub use signals::SystemHost;
#[cfg(target_os = "linux")]
pub use start::{start, start_text, StartError};
#[cfg(target_os = "linux")]
pub use status::{Counted, Sight, Status, Watched};
pub use syntax::TomlFault;
