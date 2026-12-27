use std::fmt;

use mx_core::{Millis, NameError};
use mx_crdt::MutationError;
use mx_transport_sim::{ChannelError, HopLimitError, PermilleError, ProfileError};

use crate::clock::ClockError;

/// Emplacement d'un champ du fichier, tel qu'on le lit : `links[1].forward.rate_bps`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FieldPath {
    section: &'static str,
    index: Option<usize>,
    part: Option<&'static str>,
    field: &'static str,
}

impl FieldPath {
    pub(super) const fn top(field: &'static str) -> Self {
        Self {
            section: "",
            index: None,
            part: None,
            field,
        }
    }

    pub(super) const fn section(section: &'static str, field: &'static str) -> Self {
        Self {
            section,
            index: None,
            part: None,
            field,
        }
    }

    pub(super) const fn element(section: &'static str, index: usize) -> Self {
        Self::item(section, index, "")
    }

    pub(super) const fn item(section: &'static str, index: usize, field: &'static str) -> Self {
        Self {
            section,
            index: Some(index),
            part: None,
            field,
        }
    }

    pub(super) const fn named(self, field: &'static str) -> Self {
        Self { field, ..self }
    }

    pub(super) const fn within(self, part: &'static str) -> Self {
        Self {
            part: Some(part),
            ..self
        }
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.section)?;
        if let Some(index) = self.index {
            write!(f, "[{index}]")?;
        }
        let mut separate = !self.section.is_empty();
        for piece in [self.part, Some(self.field)].into_iter().flatten() {
            if piece.is_empty() {
                continue;
            }
            if separate {
                f.write_str(".")?;
            }
            f.write_str(piece)?;
            separate = true;
        }
        Ok(())
    }
}

/// Nom écrit dans le fichier (nœud, lien), conservé pour le diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label(String);

impl Label {
    pub(super) fn new(text: &str) -> Self {
        Self(text.to_owned())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Label {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`", self.0)
    }
}

/// Message de l'analyseur TOML : il nomme le champ fautif et sa ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntaxError(String);

impl fmt::Display for SyntaxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<toml::de::Error> for ScenarioError {
    fn from(error: toml::de::Error) -> Self {
        Self::Syntax(SyntaxError(error.to_string()))
    }
}

/// Scénario refusé : le champ fautif est nommé par sa position dans le fichier.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ScenarioError {
    /// TOML mal formé, champ inconnu, champ manquant ou de mauvais type : le message de `toml`
    /// nomme le champ et sa ligne.
    #[error("scénario illisible : {0}")]
    Syntax(SyntaxError),
    #[error("format_version {found} : seule la version 1 est lue")]
    UnsupportedVersion { found: u32 },
    #[error("{field} : au moins un élément est attendu")]
    Empty { field: FieldPath },
    #[error("{field} : la valeur nulle est refusée")]
    Zero { field: FieldPath },
    #[error("{field} : l'instant {at:?} est après la fin de la simulation ({duration:?})")]
    AfterEnd {
        field: FieldPath,
        at: Millis,
        duration: Millis,
    },
    #[error("{field} : {value} dépasse la limite de {max}")]
    TooLarge {
        field: FieldPath,
        value: u64,
        max: u64,
    },
    #[error("{field} : le plafond {max:?} est inférieur à la période {period:?}")]
    PeriodMaxBelowPeriod {
        field: FieldPath,
        max: Millis,
        period: Millis,
    },
    #[error("administrators : {requested} dépasse les {nodes} nœuds déclarés")]
    TooManyAdministrators { requested: usize, nodes: usize },
    #[error("{field} : le nom {name} est déjà pris")]
    Duplicate { field: FieldPath, name: Label },
    #[error("{field} : {name} n'est pas un nœud déclaré")]
    UnknownNode { field: FieldPath, name: Label },
    #[error("{field} : {name} n'est pas un lien déclaré")]
    UnknownLink { field: FieldPath, name: Label },
    #[error("{field} : un lien ne peut pas relier un nœud à lui-même")]
    SelfLink { field: FieldPath },
    #[error("{field} : le lien {link} est déjà coupé")]
    AlreadyCut { field: FieldPath, link: Label },
    #[error("{field} : le lien {link} n'est pas coupé")]
    NotCut { field: FieldPath, link: Label },
    #[error("{field} : {source}")]
    Entity { field: FieldPath, source: NameError },
    #[error("{field} : le nœud {name} est déjà perdu")]
    NodeLost { field: FieldPath, name: Label },
    #[error("{field} : {name} ne porte pas l'ancre du registre et ne peut pas révoquer")]
    NotAdministrator { field: FieldPath, name: Label },
    #[error("{field} : {name} porte l'ancre du registre, qu'un scénario ne révoque pas")]
    AnchorTarget { field: FieldPath, name: Label },
    #[error("{field} : {name} porte l'ancre du registre et n'écrit aucune donnée")]
    AnchorWrite { field: FieldPath, name: Label },
    #[error("{field} : la classe `order` est rejetée")]
    OrderClass { field: FieldPath },
    #[error("{field} : {source}")]
    Profile {
        field: FieldPath,
        source: ProfileError,
    },
    #[error("{field} : {source}")]
    Channel {
        field: FieldPath,
        source: ChannelError,
    },
    #[error("{field} : {source}")]
    HopLimit {
        field: FieldPath,
        source: HopLimitError,
    },
    #[error("{field} : {source}")]
    Permille {
        field: FieldPath,
        source: PermilleError,
    },
    #[error("{field} : {source}")]
    Clock {
        field: FieldPath,
        source: ClockError,
    },
}

/// Exécution interrompue : le simulateur a refusé une étape, ou le contenu d'une écriture `state`
/// n'a pas pu être encodé.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum RunError {
    #[error("simulation : {0}")]
    Sim(#[from] crate::SimError),
    #[error("l'événement désigne le lien {0}, que la simulation n'a pas créé")]
    NoSuchLink(usize),
    #[error("contenu d'écriture : {0}")]
    Mutation(#[from] MutationError),
}
