use core::num::{NonZeroU32, NonZeroUsize};
use std::path::{Path, PathBuf};

use mx_core::Millis;
use mx_engine::{EngineConfig, FrameBudget};
use serde::Deserialize;

pub(crate) const FRAME_BYTES: core::ops::RangeInclusive<usize> = 200..=65_535;
const RESEND_MIN_MS: core::ops::RangeInclusive<u64> = 100..=120_000;
const RESEND_MAX_BACKOFF: core::ops::RangeInclusive<u64> = 1..=1_000;
const UNVERIFIED_WAIT_FRAMES: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/// Configuration d'un nœud, lue depuis un fichier TOML.
///
/// `node.identity` est obligatoire à l'assemblage ; `transport.frame_bytes`,
/// `transport.resend_min_ms` et `transport.resend_max_backoff`, absentes, laissent les défauts du
/// moteur ([`EngineConfig::sync_resend_min`] et [`EngineConfig::sync_resend_max_backoff`] pour les
/// deux dernières). Une clé ou une table inconnue est une erreur.
///
/// Le nœud garde 64 trames reçues en attente d'un nom d'entité, tous voisins confondus, et une
/// par voisin s'il en a plus de 64. Au-delà, une trame est écartée sans signalement et son objet
/// attend la réconciliation périodique.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NodeConfig {
    node: NodeSection,
    transport: TransportSection,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NodeSection {
    identity: Option<PathBuf>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TransportSection {
    frame_bytes: Option<usize>,
    resend_min_ms: Option<u64>,
    resend_max_backoff: Option<u64>,
}

/// Configuration refusée.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error("lecture de {path:?} impossible : {kind}")]
    Read {
        path: PathBuf,
        kind: std::io::ErrorKind,
    },
    #[error("TOML refusé : {0}")]
    Toml(toml::de::Error),
    #[error(
        "transport.frame_bytes = {} hors de {}..={}",
        .0 .0,
        FRAME_BYTES.start(),
        FRAME_BYTES.end()
    )]
    FrameBytesOutOfBounds(FrameBudget),
    #[error(
        "transport.resend_min_ms = {} hors de {}..={}",
        .0 .0,
        RESEND_MIN_MS.start(),
        RESEND_MIN_MS.end()
    )]
    ResendMinOutOfBounds(Millis),
    #[error(
        "transport.resend_max_backoff = {} hors de {}..={}",
        .0,
        RESEND_MAX_BACKOFF.start(),
        RESEND_MAX_BACKOFF.end()
    )]
    ResendBackoffOutOfBounds(u64),
}

impl NodeConfig {
    pub(crate) fn identity(&self) -> Option<&Path> {
        self.node.identity.as_deref()
    }

    pub(crate) fn engine(&self) -> EngineConfig {
        let mut engine = EngineConfig::default();
        // Coupé par défaut : sur un lien qui n'annonce pas ses octets, le crédit ne reviendrait
        // jamais. `NodeBuilder::link_credit` l'active voisin par voisin.
        engine.link_credit_frames = None;
        // Une rafale d'objets nouveaux sur un lien étroit met une trame par nom inconnu en
        // attente ; au-delà de la file, la plus ancienne ne revient qu'à la réconciliation.
        engine.unverified_wait_capacity = UNVERIFIED_WAIT_FRAMES;
        if let Some(value) = self.transport.frame_bytes {
            engine.frame_budget = FrameBudget(value);
        }
        if let Some(value) = self.transport.resend_min_ms {
            engine.sync_resend_min = Millis(value);
        }
        // `from_toml` borne la valeur. Une `NodeConfig` désérialisée sans lui ne l'est pas :
        // un facteur nul ou au-delà de `u32` laisse alors le défaut.
        if let Some(factor) = self
            .transport
            .resend_max_backoff
            .and_then(|value| u32::try_from(value).ok())
            .and_then(NonZeroU32::new)
        {
            engine.sync_resend_max_backoff = factor;
        }
        engine
    }

    /// Lit et valide le fichier `path`. `Ok` ne dit rien du fichier d'identité, que seul
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) ouvre.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Read`] si le fichier ne se lit pas en UTF-8 ; [`ConfigError::Toml`] pour un
    /// texte mal formé, une clé inconnue ou un type faux ;
    /// [`ConfigError::FrameBytesOutOfBounds`], [`ConfigError::ResendMinOutOfBounds`] ou
    /// [`ConfigError::ResendBackoffOutOfBounds`] pour une valeur hors bornes.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Read {
            path: path.to_owned(),
            kind: error.kind(),
        })?;
        Self::from_toml(&text)
    }

    /// Lit et valide une configuration déjà en mémoire, avec les contrôles de
    /// [`NodeConfig::from_file`]. `Ok` ne dit rien du fichier d'identité, dont le chemin relatif
    /// part du dossier courant du processus. L'affichage d'une [`ConfigError::Toml`] recopie la
    /// ligne fautive : un hôte qui peut y trouver un secret ne l'affiche pas telle quelle.
    ///
    /// ```
    /// use matrix::{ConfigError, NodeConfig};
    ///
    /// assert!(NodeConfig::from_toml("[transport]\nframe_bytes = 200").is_ok());
    /// let refused = NodeConfig::from_toml("[transport]\nframe_bytes = 199");
    /// assert!(matches!(refused, Err(ConfigError::FrameBytesOutOfBounds(_))));
    /// let unknown = NodeConfig::from_toml("[store]");
    /// assert!(matches!(unknown, Err(ConfigError::Toml(_))));
    /// ```
    ///
    /// # Errors
    ///
    /// [`ConfigError::Toml`] pour un texte mal formé, une clé inconnue ou un type faux ;
    /// [`ConfigError::FrameBytesOutOfBounds`], [`ConfigError::ResendMinOutOfBounds`] ou
    /// [`ConfigError::ResendBackoffOutOfBounds`] pour une valeur hors bornes.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(ConfigError::Toml)?;
        if let Some(value) = config
            .transport
            .frame_bytes
            .filter(|v| !FRAME_BYTES.contains(v))
        {
            return Err(ConfigError::FrameBytesOutOfBounds(FrameBudget(value)));
        }
        if let Some(value) = config
            .transport
            .resend_min_ms
            .filter(|v| !RESEND_MIN_MS.contains(v))
        {
            return Err(ConfigError::ResendMinOutOfBounds(Millis(value)));
        }
        if let Some(value) = config
            .transport
            .resend_max_backoff
            .filter(|v| !RESEND_MAX_BACKOFF.contains(v))
        {
            return Err(ConfigError::ResendBackoffOutOfBounds(value));
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(transport: &str) -> EngineConfig {
        NodeConfig::from_toml(&format!("[transport]\n{transport}"))
            .expect("accepté")
            .engine()
    }

    fn refused(transport: &str) -> ConfigError {
        NodeConfig::from_toml(&format!("[transport]\n{transport}")).expect_err("refusé")
    }

    #[test]
    fn without_the_resend_keys_the_engine_keeps_its_defaults() {
        let default = EngineConfig::default();
        let read = engine("");
        assert_eq!(read.sync_resend_min, default.sync_resend_min);
        assert_eq!(
            read.sync_resend_max_backoff,
            default.sync_resend_max_backoff
        );
    }

    #[test]
    fn each_resend_key_reaches_the_engine() {
        for (min, factor) in [(100, 1), (750, 7), (120_000, 1_000)] {
            let read = engine(&format!(
                "resend_min_ms = {min}\nresend_max_backoff = {factor}\n"
            ));
            assert_eq!(read.sync_resend_min, Millis(min));
            assert_eq!(u64::from(read.sync_resend_max_backoff.get()), factor);
        }
    }

    #[test]
    fn a_resend_minimum_must_lie_between_100_and_120000_ms() {
        for value in [0, 99, 120_001] {
            assert_eq!(
                refused(&format!("resend_min_ms = {value}\n")),
                ConfigError::ResendMinOutOfBounds(Millis(value))
            );
        }
    }

    #[test]
    fn a_resend_backoff_must_lie_between_1_and_1000() {
        for value in [0, 1_001, 4_294_967_297] {
            assert_eq!(
                refused(&format!("resend_max_backoff = {value}\n")),
                ConfigError::ResendBackoffOutOfBounds(value)
            );
        }
    }
}
