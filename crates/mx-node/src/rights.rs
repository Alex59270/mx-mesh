//! Fichier des droits : ancre et opérations de registre déjà signées (format dans le mode
//! d'emploi du crate).

use std::path::{Path, PathBuf};

use matrix::mx_core::{CodecError, EntityPrefix, Envelope, Hlc, PublicKey, Value, VerifiedOp};
use matrix::mx_crypto::{open, OpenError, UsableKey};
use matrix::mx_registry::{Registry, RegistryError};
use serde::{Deserialize, Serialize};

use crate::files::{self, FileError, TEXT_LIMIT};
use crate::hex;
use crate::syntax::TomlFault;

pub(crate) const VERSION: u64 = 1;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RightsFile {
    pub(crate) version: u64,
    pub(crate) theatre: String,
    pub(crate) anchor: Vec<String>,
    pub(crate) operations: Vec<String>,
}

/// Rang d'une opération dans le fichier des droits ou dans un fichier d'exclusion, à partir de 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperationRank(pub usize);

impl core::fmt::Display for OperationRank {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.fmt(f)
    }
}

/// Pourquoi une opération d'un fichier des droits ou d'un fichier d'exclusion est refusée.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OperationFault {
    #[error("hexadécimal en minuscules attendu")]
    Hex,
    #[error("enveloppe illisible : {0}")]
    Envelope(CodecError),
    #[error("signature refusée : {0}")]
    Signature(OpenError),
    #[error("refusée par le registre : {0}")]
    Refused(RegistryError),
}

/// Fichier des droits refusé, en entier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RightsError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{path:?} n'est pas un texte UTF-8")]
    NotText { path: PathBuf },
    #[error("{path:?}, {fault}")]
    Syntax { path: PathBuf, fault: TomlFault },
    #[error("{path:?} : version {found} au lieu de {VERSION}")]
    Version { path: PathBuf, found: u64 },
    #[error("{path:?} : {cause}")]
    Registry { path: PathBuf, cause: RegistryError },
    #[error(
        "{path:?} : une clé de `anchor` n'est pas une clé publique utilisable de 64 chiffres \
         hexadécimaux en minuscules"
    )]
    Anchor { path: PathBuf },
    #[error("{path:?} : la clé {} est deux fois dans `anchor`", hex::encode(&.key.0))]
    DuplicateAnchor { path: PathBuf, key: PublicKey },
    #[error("{path:?} : `operations` est vide")]
    NoOperation { path: PathBuf },
    #[error("{path:?} : opération {rank} : {fault}")]
    Operation {
        path: PathBuf,
        rank: OperationRank,
        fault: Box<OperationFault>,
    },
}

/// Ce qu'une opération du fichier donne ou retire.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Right {
    Enrolment {
        key: PublicKey,
        expires_at: Option<Hlc>,
    },
    Revocation {
        key: PublicKey,
        horizon: Hlc,
    },
    /// Droit d'écrire sous `prefix`, relatif au théâtre.
    Grant {
        key: PublicKey,
        prefix: EntityPrefix,
    },
    Retraction {
        key: PublicKey,
        prefix: EntityPrefix,
        horizon: Hlc,
    },
}

/// Bits d'un [`Hlc`] sous ses millisecondes.
pub(crate) const COUNTER_BITS: u32 = 16;

impl core::fmt::Display for Right {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let who = |key: &PublicKey| hex::encode(&key.0);
        let when = |at: &Hlc| at.to_raw() >> COUNTER_BITS;
        let under = |prefix: &EntityPrefix| {
            if prefix.is_empty() {
                "sur tout le théâtre".to_owned()
            } else {
                format!("sous {}", prefix.as_str())
            }
        };
        match self {
            Self::Enrolment { key, expires_at } => {
                write!(f, "enrôlement de {}", who(key))?;
                if let Some(at) = expires_at {
                    write!(f, ", expire à {} ms Unix", when(at))?;
                }
                Ok(())
            }
            Self::Revocation { key, horizon } => write!(
                f,
                "révocation de {}, à partir de {} ms Unix",
                who(key),
                when(horizon)
            ),
            Self::Grant { key, prefix } => {
                write!(f, "droit d'écrire pour {} {}", who(key), under(prefix))
            }
            Self::Retraction {
                key,
                prefix,
                horizon,
            } => write!(
                f,
                "retrait du droit d'écrire de {} {}, à partir de {} ms Unix",
                who(key),
                under(prefix),
                when(horizon)
            ),
        }
    }
}

/// Le droit que porte un contenu de registre. `None` pour un autre contenu, que l'admission au
/// registre a déjà refusé.
pub(crate) fn right_of(payload: &[u8]) -> Option<Right> {
    let Ok(Value::Map(content)) = Value::decode(payload) else {
        return None;
    };
    let field = |index| content.get(&Value::Unsigned(index));
    let time = |index| match field(index) {
        Some(Value::Unsigned(raw)) => Some(Hlc::from_raw(*raw)),
        _ => None,
    };
    let Some(Value::Bytes(key)) = field(2) else {
        return None;
    };
    let key = PublicKey(key.as_slice().try_into().ok()?);
    let prefix = || match field(3) {
        Some(Value::Text(text)) => text.parse().ok(),
        _ => None,
    };
    match field(0)? {
        Value::Unsigned(0) => Some(Right::Enrolment {
            key,
            expires_at: time(3),
        }),
        Value::Unsigned(1) => Some(Right::Revocation {
            key,
            horizon: time(1)?,
        }),
        Value::Unsigned(2) => Some(Right::Grant {
            key,
            prefix: prefix()?,
        }),
        Value::Unsigned(3) => Some(Right::Retraction {
            key,
            prefix: prefix()?,
            horizon: time(1)?,
        }),
        _ => None,
    }
}

fn public_key(text: &str) -> Option<PublicKey> {
    let key = PublicKey(hex::decode(text)?.try_into().ok()?);
    UsableKey::try_from(key).ok()?;
    Some(key)
}

/// L'opération écrite en `text`, signature vérifiée.
pub(crate) fn signed_op(text: &str) -> Result<VerifiedOp, OperationFault> {
    let bytes = hex::decode(text).ok_or(OperationFault::Hex)?;
    let envelope = Envelope::decode(&bytes).map_err(OperationFault::Envelope)?;
    open(envelope).map_err(OperationFault::Signature)
}

/// Admet l'opération écrite en `text` et la rend, avec ce qu'elle porte.
fn admit(
    registry: &mut Registry,
    text: &str,
) -> Result<(Option<Right>, VerifiedOp), OperationFault> {
    let op = signed_op(text)?;
    registry.admit(&op).map_err(OperationFault::Refused)?;
    Ok((right_of(op.op().payload()), op))
}

/// Contenu d'un fichier des droits, dont chaque opération est signée par une clé de l'ancre et
/// admise au registre.
#[derive(Debug)]
pub struct Rights {
    theatre: String,
    anchor: Vec<PublicKey>,
    rights: Vec<Right>,
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "lu au démarrage de `run`, Linux seulement")
    )]
    operations: Vec<VerifiedOp>,
    registry: Registry,
}

impl Rights {
    /// Sous Unix, un fichier que le groupe ou les autres peuvent modifier est refusé.
    ///
    /// `Ok` ne dit pas qu'un nœud donné est enrôlé ni qu'il peut écrire, et ne juge aucune
    /// expiration.
    ///
    /// # Errors
    ///
    /// Une variante de [`RightsError`] : le fichier est alors refusé en entier.
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, RightsError> {
        let path = path.as_ref();
        let bytes = files::read_unshared(path, TEXT_LIMIT)?;
        let owned = || path.to_owned();
        let text = String::from_utf8(bytes).map_err(|_| RightsError::NotText { path: owned() })?;
        let file: RightsFile = toml::from_str(&text).map_err(|error| RightsError::Syntax {
            path: owned(),
            fault: TomlFault::new(&text, error),
        })?;
        if file.version != VERSION {
            return Err(RightsError::Version {
                path: owned(),
                found: file.version,
            });
        }
        let mut anchor = Vec::new();
        for text in &file.anchor {
            let key = public_key(text).ok_or_else(|| RightsError::Anchor { path: owned() })?;
            if anchor.contains(&key) {
                return Err(RightsError::DuplicateAnchor { path: owned(), key });
            }
            anchor.push(key);
        }
        let mut registry =
            Registry::new(&file.theatre, anchor.iter().copied()).map_err(|cause| {
                RightsError::Registry {
                    path: owned(),
                    cause,
                }
            })?;
        if file.operations.is_empty() {
            return Err(RightsError::NoOperation { path: owned() });
        }
        let mut rights = Vec::new();
        let mut operations = Vec::new();
        for (rank, text) in (1..).map(OperationRank).zip(&file.operations) {
            let (right, op) =
                admit(&mut registry, text).map_err(|fault| RightsError::Operation {
                    path: owned(),
                    rank,
                    fault: Box::new(fault),
                })?;
            rights.extend(right);
            operations.push(op);
        }
        Ok(Self {
            theatre: file.theatre,
            anchor,
            rights,
            operations,
            registry,
        })
    }

    #[must_use]
    pub fn theatre(&self) -> &str {
        &self.theatre
    }

    /// Clés publiques d'administration, dans l'ordre du fichier.
    #[must_use]
    pub fn anchor(&self) -> &[PublicKey] {
        &self.anchor
    }

    /// Ce que porte chaque opération, dans l'ordre du fichier.
    #[must_use]
    pub fn rights(&self) -> &[Right] {
        &self.rights
    }

    #[must_use]
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Les opérations signées, dans l'ordre du fichier.
    #[cfg(target_os = "linux")]
    pub(crate) fn operations(&self) -> &[VerifiedOp] {
        &self.operations
    }

    pub(crate) fn into_registry(self) -> Registry {
        self.registry
    }
}

/// Le contenu en clair : théâtre, ancre, puis une ligne par opération.
impl core::fmt::Display for Rights {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        writeln!(f, "théâtre : {}", self.theatre)?;
        writeln!(f, "ancre :")?;
        for key in &self.anchor {
            writeln!(f, "  {}", hex::encode(&key.0))?;
        }
        writeln!(f, "opérations :")?;
        for (rank, right) in (1..).map(OperationRank).zip(&self.rights) {
            writeln!(f, "  {rank}. {right}")?;
        }
        Ok(())
    }
}
