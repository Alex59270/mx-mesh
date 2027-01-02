//! Fichier d'exclusion : la même révocation, signée par un ou plusieurs administrateurs.

use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::{Envelope, Hlc, Operation, OperationError, Priority, PublicKey, UnixMillis};
use matrix::mx_crypto::{seal, Ed25519Signer, SealError};
use matrix::mx_registry::{self, RegistryError};
use matrix::ports::Signer;
use mx_adapter_cot::{date_time, unix_millis};
use serde::{Deserialize, Serialize};

use crate::cause::Cause;
use crate::config::same_file;
use crate::epoch::{beside, install, Disk, SystemDisk};
use crate::files::{self, FileError, SEED_BYTES, TEXT_LIMIT};
use crate::hex;
use crate::rights::{
    right_of, signed_op, OperationFault, OperationRank, Right, Rights, RightsError, COUNTER_BITS,
    VERSION,
};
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
#[non_exhaustive]
pub enum LineFault {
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

/// Exclusion non préparée, fichier d'exclusion refusé en entier ou non écrit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RevokeError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Rights(#[from] RightsError),
    #[error("{path:?} : une clé d'administration de 32 octets est attendue")]
    KeyLength { path: PathBuf },
    #[error(
        "la clé de {path:?} n'est pas une clé d'administration de ces droits : rien n'est signé"
    )]
    NotOurKey { path: PathBuf },
    #[error("clé publique visée : 64 chiffres hexadécimaux en minuscules attendus")]
    Target,
    #[error("date refusée : `AAAA-MM-JJTHH:MM:SSZ` attendu, en UTC, à partir de 1970")]
    Date,
    #[error(
        "date à plus de 5 minutes dans le futur ; heure de ce poste : {}",
        readable(*.now)
    )]
    FutureDate { now: UnixMillis },
    #[error("{path:?} et {other:?} sont le même fichier : rien n'est écrit")]
    SameFile { path: PathBuf, other: PathBuf },
    #[error(
        "{path:?} : opération {rank} : {} ; le fichier porte l'exclusion de {} à la date {} : \
         signer la même clé à la même date exactement ; rien n'est ajouté",
        LineFault::OtherTarget,
        hex::encode(&.target.0),
        readable(millis(*.horizon))
    )]
    OtherRequest {
        path: PathBuf,
        rank: OperationRank,
        target: PublicKey,
        horizon: Hlc,
    },
    #[error("opération impossible à construire : {0}")]
    Build(RegistryError),
    #[error("opération refusée : {0}")]
    Operation(#[from] OperationError),
    #[error("signature impossible : {0}")]
    Seal(#[from] SealError),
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
    #[error(
        "{path:?} : la signature est peut-être déjà écrite, mais le fichier ne se relit pas : \
         {cause} ; rétablir l'accès à ce fichier, puis relancer la même commande sans `--sign` : \
         elle le relit, et la réponse « a déjà signé » confirme alors l'écriture"
    )]
    NotReadBack {
        path: PathBuf,
        cause: Box<RevokeError>,
    },
}

/// Un chemin illisible de la ligne de commande n'est pas à chercher dans la configuration.
fn unreadable(refused: FileError) -> RevokeError {
    match refused {
        FileError::Read { path, kind } => RevokeError::Unreadable {
            path,
            cause: Cause(kind),
        },
        refused => refused.into(),
    }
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
    /// Horizon que le registre des droits retient pour la cible avec ces lignes, `None` si elle
    /// n'est pas exclue.
    excluded_from: Option<Hlc>,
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

/// Juge toutes les lignes, puis les admet dans une copie du registre des droits, où se lit
/// l'effet. Le registre des droits n'est pas modifié.
fn checked(path: &Path, rights: &Rights, lines: &[String]) -> Result<Revocation, RevokeError> {
    let mut accepted: Option<Revocation> = None;
    let mut verified = Vec::with_capacity(lines.len());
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
                    excluded_from: None,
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
        verified.push((rank, op));
    }
    let mut revocation = accepted.ok_or_else(|| RevokeError::NoOperation {
        path: path.to_owned(),
    })?;
    let mut registry = rights.registry().clone();
    for (rank, op) in &verified {
        registry.admit(op).map_err(|cause| RevokeError::Line {
            path: path.to_owned(),
            rank: *rank,
            fault: Box::new(OperationFault::Refused(cause).into()),
        })?;
    }
    revocation.excluded_from = registry.revocation_horizon(&revocation.target);
    Ok(revocation)
}

/// Les lignes du fichier, sa forme et son théâtre contrôlés.
fn lines(path: &Path, rights: &Rights) -> Result<Vec<String>, RevokeError> {
    // Les droits du fichier ne comptent pas : chaque ligne est signée.
    let bytes = files::read(path, TEXT_LIMIT).map_err(unreadable)?;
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

/// Les lignes du fichier, `envelope` ajoutée, et ce qu'elles portent. Rien n'est écrit.
fn appended(
    path: &Path,
    rights: &Rights,
    envelope: &Envelope,
) -> Result<(Vec<String>, Revocation), RevokeError> {
    let mut operations = match lines(path, rights) {
        Err(RevokeError::Unreadable {
            cause: Cause(io::ErrorKind::NotFound),
            ..
        }) => Vec::new(),
        lines => lines?,
    };
    operations.push(hex::encode(&envelope.encode()));
    let revocation = checked(path, rights, &operations).map_err(|refused| match refused {
        RevokeError::Line { rank, fault, .. } if rank.0 == operations.len() => {
            let path = path.to_owned();
            match *fault {
                LineFault::SameAdmin(_) => RevokeError::AlreadySigned { path },
                LineFault::OtherTarget => {
                    let before = operations.get(..operations.len().saturating_sub(1));
                    match checked(&path, rights, before.unwrap_or_default()) {
                        Ok(first) => RevokeError::OtherRequest {
                            path,
                            rank,
                            target: first.target,
                            horizon: first.horizon,
                        },
                        Err(refused) => refused,
                    }
                }
                fault => RevokeError::Line {
                    path,
                    rank,
                    fault: Box::new(fault),
                },
            }
        }
        RevokeError::NotEnrolled { path, key, .. } => RevokeError::NotEnrolled {
            path,
            key,
            consequence: " : rien n'est signé",
        },
        refused => refused,
    })?;
    Ok((operations, revocation))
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
    let (operations, revocation) = appended(path, rights, envelope)?;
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

/// Avance tolérée de la date demandée sur l'heure de ce poste.
const AHEAD: u64 = 5 * 60 * 1_000;

fn millis(at: Hlc) -> UnixMillis {
    UnixMillis(at.to_raw() >> COUNTER_BITS)
}

/// La date en UTC, sans les millisecondes quand elles sont nulles.
fn readable(at: UnixMillis) -> String {
    date_time(at).replace(".000Z", "Z")
}

fn requested(date: &str, now: UnixMillis) -> Result<UnixMillis, RevokeError> {
    // 20 caractères finis par `Z` : ni fraction ni décalage.
    let date = Some(date)
        .filter(|date| date.len() == 20 && date.ends_with('Z'))
        .and_then(unix_millis)
        .ok_or(RevokeError::Date)?;
    if date.0 > now.0.saturating_add(AHEAD) {
        return Err(RevokeError::FutureDate { now });
    }
    Ok(date)
}

/// Ce qu'il faut pour préparer une signature d'exclusion.
#[derive(Debug, Clone, Copy)]
pub struct RevocationRequest<'a> {
    /// Fichier des droits d'un nœud.
    pub rights: &'a Path,
    /// Graine de la clé d'administration qui signe.
    pub admin_key: &'a Path,
    /// Clé publique de la machine à exclure, en hexadécimal.
    pub target: &'a str,
    /// Dernière date dont les écritures restent acceptées, `AAAA-MM-JJTHH:MM:SSZ`.
    pub date: &'a str,
    /// Fichier d'exclusion, créé ou complété.
    pub file: &'a Path,
}

/// Une signature d'exclusion prête, et l'effet du fichier qui la porterait. Son texte dit aussi
/// ce que l'exclusion ne fait pas.
#[derive(Debug)]
pub struct PreparedRevocation {
    rights: Rights,
    file: PathBuf,
    envelope: Envelope,
    signer: PublicKey,
    /// Heure de ce poste.
    now: UnixMillis,
    revocation: Revocation,
    written: bool,
}

/// Signe en mémoire et lit l'effet du fichier qui porterait cette signature. Rien n'est écrit.
/// `now` est l'heure de ce poste.
///
/// # Errors
///
/// Une variante de [`RevokeError`].
pub fn prepare_revocation(
    request: &RevocationRequest<'_>,
    now: UnixMillis,
) -> Result<PreparedRevocation, RevokeError> {
    let RevocationRequest {
        rights,
        admin_key,
        target,
        date,
        file,
    } = *request;
    let date = requested(date, now)?;
    let target = hex::decode(target)
        .and_then(|bytes| bytes.try_into().ok())
        .map(PublicKey)
        .ok_or(RevokeError::Target)?;
    distinct(file, &[rights, admin_key])?;
    let rights = Rights::from_file(rights).map_err(|refused| match refused {
        RightsError::File(refused) => unreadable(refused),
        refused => refused.into(),
    })?;
    // Lue au-delà de 32 octets : une clé trop longue est dite de mauvaise longueur.
    let seed = files::read_secret(admin_key, TEXT_LIMIT).map_err(unreadable)?;
    let seed: [u8; SEED_BYTES] = seed.try_into().map_err(|_| RevokeError::KeyLength {
        path: admin_key.to_owned(),
    })?;
    let admin = Ed25519Signer::from_seed(seed);
    let signer = admin.public_key();
    if !rights.anchor().contains(&signer) {
        return Err(RevokeError::NotOurKey {
            path: admin_key.to_owned(),
        });
    }
    let stamp = |at: UnixMillis| Hlc::from_raw(at.0.saturating_mul(1 << COUNTER_BITS));
    // Toutes les écritures de la milliseconde demandée restent sous l'horizon.
    let last = (1 << COUNTER_BITS) - 1;
    let horizon = Hlc::from_raw(stamp(date).to_raw().saturating_add(last));
    let (entity, payload) =
        mx_registry::revocation(rights.theatre(), &target, horizon).map_err(RevokeError::Build)?;
    let op = Operation::new(
        entity,
        Vec::new(),
        stamp(now),
        signer,
        Priority::Flash,
        payload,
    )?;
    let envelope = seal(&op, &admin)?;
    let (_, revocation) = appended(file, &rights, &envelope)?;
    Ok(PreparedRevocation {
        rights,
        file: file.to_owned(),
        envelope,
        signer,
        now,
        revocation,
        written: false,
    })
}

/// Refuse un `file` dont l'écriture toucherait l'un de `kept`.
fn distinct(file: &Path, kept: &[&Path]) -> Result<(), RevokeError> {
    let absolute = |path: &Path| std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    // `install` remplace aussi `<fichier>.new`.
    for name in [file.to_owned(), beside(file, ".new")] {
        if let Some(other) = kept
            .iter()
            .find(|other| same_file(&absolute(&name), &absolute(other)))
        {
            return Err(RevokeError::SameFile {
                path: name,
                other: (*other).to_owned(),
            });
        }
    }
    Ok(())
}

impl PreparedRevocation {
    /// Écrit la signature et relit le fichier : l'effet rendu est celui de ce qui est écrit.
    ///
    /// # Errors
    ///
    /// Une variante de [`RevokeError`] ; après [`RevokeError::NotWritten`] ou
    /// [`RevokeError::NotReadBack`], le fichier peut déjà porter la signature.
    pub fn sign(mut self) -> Result<Self, RevokeError> {
        sign(&self.file, &self.rights, &self.envelope)?;
        self.revocation =
            read(&self.file, &self.rights).map_err(|cause| RevokeError::NotReadBack {
                path: self.file.clone(),
                cause: Box::new(cause),
            })?;
        self.written = true;
        Ok(self)
    }
}

impl core::fmt::Display for PreparedRevocation {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let revocation = &self.revocation;
        let file = &self.file;
        writeln!(
            f,
            "Exclusion de la machine {}",
            hex::encode(&revocation.target().0)
        )?;
        writeln!(
            f,
            "  date demandée     : {}",
            readable(millis(revocation.horizon()))
        )?;
        writeln!(f, "  heure de ce poste : {}", readable(self.now))?;
        writeln!(f, "  signée par        : {}", hex::encode(&self.signer.0))?;
        writeln!(f, "  signatures        : {}", revocation.signatures())?;
        let asked = revocation.horizon();
        match revocation.excluded_from {
            Some(from) if from <= asked => {
                writeln!(
                    f,
                    "Effet lu dans le registre des droits : machine exclue à partir du {} ; ses \
                     écritures datées d'après sont refusées.",
                    readable(millis(from))
                )?;
                writeln!(
                    f,
                    "À faire, dans cet ordre :\n  \
                     1. Compléter d'abord la copie des droits donnée à cette commande avec les \
                     lignes `operations` de {file:?}, et lancer toute exclusion suivante avec \
                     cette copie complétée.\n  \
                     2. Ajouter ensuite ces lignes au fichier des droits d'un seul nœud en service et \
                     relancer ce nœud : il les transmet aux autres. Si la machine exclue reliait \
                     seule deux parties du réseau, comme au milieu d'une chaîne, faire de même sur \
                     un nœud de chaque côté.\n\
                     Un nœud en marche ne lit pas le fichier ; un nœud coupé des autres ne \
                     l'apprend qu'à son retour. `mx-node` n'affiche pas les exclusions reçues : \
                     dans le doute sur un nœud, lui ajouter aussi les lignes et le relancer."
                )?;
            }
            held => {
                match held {
                    Some(from) => writeln!(
                        f,
                        "Effet lu dans le registre des droits : la date demandée {} n'est PAS \
                         atteinte. Le registre retient le {} : les écritures datées jusque-là \
                         restent acceptées.",
                        readable(millis(asked)),
                        readable(millis(from))
                    )?,
                    None => writeln!(
                        f,
                        "Effet lu dans le registre des droits : la machine n'est PAS exclue."
                    )?,
                }
                if revocation.missing() > 0 {
                    writeln!(
                        f,
                        "Il manque au moins {} signature(s).",
                        revocation.missing()
                    )?;
                }
                writeln!(
                    f,
                    "À faire : faire signer {file:?} par un autre administrateur, à la même date."
                )?;
            }
        }
        writeln!(
            f,
            "Ce que l'exclusion ne fait pas :\n\
             - la machine reçoit toujours tant que son lien et la clé partagée ne changent pas ;\n\
             - qui détient sa clé peut dater ses écritures d'avant l'exclusion : choisir la date \
             du dernier contact sûr ;\n\
             - révocation garantie hors partition simultanée."
        )?;
        if self.written {
            write!(f, "Signature écrite dans {file:?}.")
        } else {
            write!(
                f,
                "Rien n'est écrit sans `--sign` : relancer la même commande avec `--sign`."
            )
        }
    }
}

#[cfg(test)]
mod tests;
