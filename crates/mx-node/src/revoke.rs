//! Fichier d'exclusion : la même révocation, signée par un ou plusieurs administrateurs.

#![cfg_attr(
    not(test),
    expect(dead_code, reason = "aucune commande du programme ne l'appelle encore")
)]

use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::{Envelope, Hlc, PublicKey};
use matrix::mx_registry::RegistryError;
use serde::{Deserialize, Serialize};

use crate::cause::Cause;
use crate::epoch::{install, Disk, SystemDisk};
use crate::files::{self, FileError, TEXT_LIMIT};
use crate::hex;
use crate::rights::{right_of, signed_op, OperationFault, OperationRank, Right, Rights, VERSION};
use crate::syntax::TomlFault;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RevocationFile {
    version: u64,
    theatre: String,
    operations: Vec<String>,
}

/// Pourquoi une ligne du fichier est refusée.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum LineFault {
    #[error(transparent)]
    Operation(#[from] OperationFault),
    #[error(
        "la clé {} n'est pas une clé d'administration de ce fichier des droits",
        hex::encode(&.0 .0)
    )]
    NotAdmin(PublicKey),
    #[error("ce n'est pas une révocation")]
    NotRevocation,
    #[error("elle vise une autre clé (ou une autre date) que la première")]
    OtherTarget,
    #[error("même administrateur que l'opération {0}")]
    SameAdmin(OperationRank),
}

/// Fichier refusé, en entier.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum RevokeError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{path:?} n'est pas un texte UTF-8")]
    NotText { path: PathBuf },
    #[error("{path:?}, {}", cut(.fault))]
    Syntax { path: PathBuf, fault: TomlFault },
    #[error("{path:?} : version {found} au lieu de {VERSION}")]
    Version { path: PathBuf, found: u64 },
    #[error("{path:?} : {}", cut(.cause))]
    Theatre { path: PathBuf, cause: RegistryError },
    #[error("{path:?} : `operations` est vide")]
    NoOperation { path: PathBuf },
    #[error("{path:?} : opération {rank} : {}", cut(.fault))]
    Line {
        path: PathBuf,
        rank: OperationRank,
        fault: Box<LineFault>,
    },
    #[error(
        "{path:?} : la clé {} n'est pas enrôlée dans les droits{consequence}",
        hex::encode(&.key.0)
    )]
    NotEnrolled {
        path: PathBuf,
        key: PublicKey,
        /// Vide à la lecture.
        consequence: &'static str,
    },
    #[error("{path:?} : cet administrateur a déjà signé : rien n'est ajouté")]
    AlreadySigned { path: PathBuf },
    #[error(
        "lecture de {path:?} impossible : {cause} ; vérifier le chemin et les droits du fichier"
    )]
    Unreadable { path: PathBuf, cause: Cause },
    #[error(
        "{path:?} : écriture impossible ({cause}) ; le fichier peut déjà porter la signature : le \
         relire"
    )]
    NotWritten { path: PathBuf, cause: Cause },
}

/// Caractères gardés de ce qu'un message cite du fichier.
const CITED: usize = 200;

fn cut(said: &impl core::fmt::Display) -> String {
    let mut said = said.to_string();
    if let Some((end, _)) = said.char_indices().nth(CITED) {
        said.truncate(end);
        said.push('…');
    }
    said
}

/// Ce que porte un fichier d'exclusion accepté.
#[derive(Debug)]
pub(crate) struct Revocation {
    target: PublicKey,
    horizon: Hlc,
    /// Les administrateurs qui ont signé, dans l'ordre des lignes.
    signers: Vec<PublicKey>,
    /// Nombre d'administrateurs différents qui doivent signer.
    required: usize,
}

impl Revocation {
    pub(crate) fn target(&self) -> PublicKey {
        self.target
    }

    pub(crate) fn horizon(&self) -> Hlc {
        self.horizon
    }

    pub(crate) fn signatures(&self) -> usize {
        self.signers.len()
    }

    /// Signatures qui manquent : il en faut une avec une ou deux clés d'administration, deux dès
    /// trois clés.
    pub(crate) fn missing(&self) -> usize {
        self.required.saturating_sub(self.signers.len())
    }
}

/// Juge toutes les lignes. Le registre des droits vérifie chacune sans être modifié.
fn checked(path: &Path, rights: &Rights, lines: &[String]) -> Result<Revocation, RevokeError> {
    let mut accepted: Option<Revocation> = None;
    for (rank, text) in (1..).map(OperationRank).zip(lines) {
        let refused = |fault| RevokeError::Line {
            path: path.to_owned(),
            rank,
            fault: Box::new(fault),
        };
        let op = signed_op(text).map_err(|fault| refused(fault.into()))?;
        rights
            .registry()
            .validate(&op)
            .map_err(|cause| match cause {
                RegistryError::AuthorOutsideAnchor(key) => refused(LineFault::NotAdmin(key)),
                cause => refused(OperationFault::Refused(cause).into()),
            })?;
        let Some(Right::Revocation { key, horizon }) = right_of(op.op().payload()) else {
            return Err(refused(LineFault::NotRevocation));
        };
        let author = op.op().author();
        match &mut accepted {
            None => {
                // Une clé d'administration est connue du registre sans être enrôlée.
                let registry = rights.registry();
                if registry.is_anchor(&key) || !registry.knows_author(&key) {
                    return Err(RevokeError::NotEnrolled {
                        path: path.to_owned(),
                        key,
                        consequence: "",
                    });
                }
                accepted = Some(Revocation {
                    target: key,
                    horizon,
                    signers: vec![author],
                    required: registry.config().k_admin,
                });
            }
            Some(first) => {
                if (first.target, first.horizon) != (key, horizon) {
                    return Err(refused(LineFault::OtherTarget));
                }
                if let Some((signed, _)) = (1..)
                    .map(OperationRank)
                    .zip(&first.signers)
                    .find(|(_, signer)| **signer == author)
                {
                    return Err(refused(LineFault::SameAdmin(signed)));
                }
                first.signers.push(author);
            }
        }
    }
    accepted.ok_or_else(|| RevokeError::NoOperation {
        path: path.to_owned(),
    })
}

/// Les lignes du fichier, sa forme et son théâtre contrôlés.
fn lines(path: &Path, rights: &Rights) -> Result<Vec<String>, RevokeError> {
    // Les droits du fichier ne comptent pas : chaque ligne est signée.
    let bytes = files::read(path, TEXT_LIMIT).map_err(|refused| match refused {
        FileError::Read { path, kind } => RevokeError::Unreadable {
            path,
            cause: Cause(kind),
        },
        refused => refused.into(),
    })?;
    let owned = || path.to_owned();
    let text = String::from_utf8(bytes).map_err(|_| RevokeError::NotText { path: owned() })?;
    let file: RevocationFile = toml::from_str(&text).map_err(|error| RevokeError::Syntax {
        path: owned(),
        fault: TomlFault::new(&text, error),
    })?;
    if file.version != VERSION {
        return Err(RevokeError::Version {
            path: owned(),
            found: file.version,
        });
    }
    if file.theatre != rights.theatre() {
        return Err(RevokeError::Theatre {
            path: owned(),
            cause: RegistryError::ForeignTheatre {
                expected: rights.theatre().to_owned(),
                found: file.theatre,
            },
        });
    }
    Ok(file.operations)
}

/// Lit le fichier d'exclusion `path` et le juge contre `rights`. `Ok` ne dit pas qu'il porte
/// assez de signatures.
///
/// # Errors
///
/// Une variante de [`RevokeError`] : le fichier est alors refusé en entier.
pub(crate) fn read(path: &Path, rights: &Rights) -> Result<Revocation, RevokeError> {
    checked(path, rights, &lines(path, rights)?)
}

/// Ajoute la signature `envelope` au fichier `path`, créé s'il n'existe pas, et rend ce qu'il
/// porte alors. Le fichier est réécrit en entier, sans ses commentaires ; sous Unix, il est créé en
/// 0644, que l'umask de la machine peut encore restreindre. Un lien symbolique est remplacé par un
/// fichier, sa cible inchangée, et un `<fichier>.new` déjà présent est remplacé. Deux ajouts faits
/// en même temps au même fichier ne sont pas protégés. `Ok` ne dit pas qu'il porte assez de
/// signatures.
///
/// # Errors
///
/// Une variante de [`RevokeError`] : le fichier reste comme il était, sauf avec
/// [`RevokeError::NotWritten`], après lequel il peut aussi porter la signature, en entier.
pub(crate) fn sign(
    path: &Path,
    rights: &Rights,
    envelope: &Envelope,
) -> Result<Revocation, RevokeError> {
    sign_with(&mut SystemDisk, path, rights, envelope)
}

fn sign_with(
    disk: &mut dyn Disk,
    path: &Path,
    rights: &Rights,
    envelope: &Envelope,
) -> Result<Revocation, RevokeError> {
    let mut operations = match lines(path, rights) {
        Err(RevokeError::Unreadable {
            cause: Cause(io::ErrorKind::NotFound),
            ..
        }) => Vec::new(),
        lines => lines?,
    };
    operations.push(hex::encode(&envelope.encode()));
    let revocation = checked(path, rights, &operations).map_err(|refused| match refused {
        RevokeError::Line { rank, fault, .. }
            if rank.0 == operations.len() && matches!(*fault, LineFault::SameAdmin(_)) =>
        {
            RevokeError::AlreadySigned {
                path: path.to_owned(),
            }
        }
        RevokeError::NotEnrolled { path, key, .. } => RevokeError::NotEnrolled {
            path,
            key,
            consequence: " : rien n'est signé",
        },
        refused => refused,
    })?;
    let file = RevocationFile {
        version: VERSION,
        theatre: rights.theatre().to_owned(),
        operations,
    };
    toml::to_string_pretty(&file)
        .map_err(io::Error::other)
        .and_then(|text| install(disk, path, text.as_bytes(), 0o644))
        .map_err(|error| RevokeError::NotWritten {
            path: path.to_owned(),
            cause: Cause(error.kind()),
        })?;
    Ok(revocation)
}

#[cfg(test)]
mod tests;
