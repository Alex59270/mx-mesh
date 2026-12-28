use core::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use mx_engine::{EngineConfig, FrameBudget};
use serde::Deserialize;

const FRAME_BYTES: core::ops::RangeInclusive<usize> = 200..=65_535; // essai
const UNVERIFIED_WAIT_FRAMES: NonZeroUsize = NonZeroUsize::new(64).unwrap(); // essai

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
pub struct NodeConfig { // essai
    node: NodeSection, // essai
    transport: TransportSection, // essai
} // essai

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct NodeSection { // essai
    identity: Option<PathBuf>, // essai
} // essai

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct TransportSection { // essai
    frame_bytes: Option<usize>, // essai
} // essai

/// Configuration refusée.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError { // essai
    #[error("lecture de {path:?} impossible : {kind}")]
    Read { // essai
        path: PathBuf, // essai
        kind: std::io::ErrorKind, // essai
    }, // essai
    #[error("TOML refusé : {0}")]
    Toml(toml::de::Error), // essai
    #[error(
        "transport.frame_bytes = {} hors de {}..={}", // essai
        .0 .0, // essai
        FRAME_BYTES.start(), // essai
        FRAME_BYTES.end() // essai
    )]
    FrameBytesOutOfBounds(FrameBudget), // essai
} // essai

impl NodeConfig { // essai
    pub(crate) fn identity(&self) -> Option<&Path> { // essai
        self.node.identity.as_deref() // essai
    } // essai

    pub(crate) fn engine(&self) -> EngineConfig { // essai
        let mut engine = EngineConfig::default(); // essai
        // Le port `Transport` ne signale jamais la fin d'une émission : un crédit ne serait
        // jamais rendu.
        engine.link_credit_frames = None; // essai
        // Une rafale d'objets nouveaux sur un lien étroit met une trame par nom inconnu en
        // attente ; au-delà de la file, la plus ancienne ne revient qu'à la réconciliation.
        engine.unverified_wait_capacity = UNVERIFIED_WAIT_FRAMES; // essai
        if let Some(value) = self.transport.frame_bytes { // essai
            engine.frame_budget = FrameBudget(value); // essai
        } // essai
        engine
    } // essai

    /// Lit et valide le fichier `path`. `Ok` ne dit rien du fichier d'identité, que seul
    /// [`NodeBuilder::build`](crate::NodeBuilder::build) ouvre.
    ///
    /// # Errors
    ///
    /// [`ConfigError::Read`] si le fichier ne se lit pas en UTF-8 ; [`ConfigError::Toml`] pour un
    /// texte mal formé, une clé inconnue ou un type faux ;
    /// [`ConfigError::FrameBytesOutOfBounds`] pour une valeur hors bornes.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> { // essai
        let path = path.as_ref(); // essai
        let text = std::fs::read_to_string(path).map_err(|error| ConfigError::Read { // essai
            path: path.to_owned(), // essai
            kind: error.kind(), // essai
        })?; // essai
        Self::from_toml(&text) // essai
    } // essai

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
    pub fn from_toml(text: &str) -> Result<Self, ConfigError> { // essai
        let config: Self = toml::from_str(text).map_err(ConfigError::Toml)?; // essai
        if let Some(value) = config
            .transport
            .frame_bytes
            .filter(|v| !FRAME_BYTES.contains(v)) // essai
        { // essai
            return Err(ConfigError::FrameBytesOutOfBounds(FrameBudget(value))); // essai
        } // essai
        Ok(config) // essai
    } // essai
} // essai
