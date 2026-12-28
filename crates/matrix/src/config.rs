use core::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use mx_engine::{EngineConfig, FrameBudget};
use serde::Deserialize;

const FRAME_BYTES: core::ops::RangeInclusive<usize> = 200..=65_535;
const UNVERIFIED_WAIT_FRAMES: NonZeroUsize = NonZeroUsize::new(64).unwrap();

/// Configuration d'un nœud, lue depuis un fichier TOML.
///
/// `node.identity` est obligatoire à l'assemblage ; `transport.frame_bytes` absent laisse le défaut
/// du moteur. Une clé ou une table inconnue est une erreur.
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
}

impl NodeConfig {
    pub(crate) fn identity(&self) -> Option<&Path> {
        self.node.identity.as_deref()
    }

    pub(crate) fn engine(&self) -> EngineConfig {
        let mut engine = EngineConfig::default();
        // Le port `Transport` ne signale jamais la fin d'une émission : un crédit ne serait
        // jamais rendu.
        engine.link_credit_frames = None;
        // Une rafale d'objets nouveaux sur un lien étroit met une trame par nom inconnu en
        // attente ; au-delà de la file, la plus ancienne ne revient qu'à la réconciliation.
        engine.unverified_wait_capacity = UNVERIFIED_WAIT_FRAMES;
        if let Some(value) = self.transport.frame_bytes {
            engine.frame_budget = FrameBudget(value);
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
    /// [`ConfigError::FrameBytesOutOfBounds`] pour une valeur hors bornes.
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
    /// [`ConfigError::FrameBytesOutOfBounds`] pour une valeur hors bornes.
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> {
        let config: Self = toml::from_str(text).map_err(ConfigError::Toml)?;
        if let Some(value) = config
            .transport
            .frame_bytes
            .filter(|v| !FRAME_BYTES.contains(v))
        {
            return Err(ConfigError::FrameBytesOutOfBounds(FrameBudget(value)));
        }
        Ok(config)
    }
}
