//! Fichier de configuration d'un nœud, et tout ce qu'il désigne, lu et jugé avant toute
//! connexion.

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::{EntityPrefix, EntityPrefixError, Hlc, NodeId, PublicKey};
use matrix::mx_crypto::Ed25519Signer;
use matrix::ports::{AccessPolicy, Signer};
use mx_adapter_cot::{
    AreaError, ClientIdentity, ConnectionId, CotClientConfig, EntityArea, FieldError, Uid,
};
use mx_crypto_link::{KeyId, LinkBudget, Psk, Reason};
use serde::Deserialize;

use crate::clock::wall_time;
use crate::epoch;
use crate::files::{self, FileError, SEED_BYTES, TEXT_LIMIT};
use crate::hex;
use crate::rights::{Rights, RightsError};
use crate::settings::{self, Addresses, Choice, LinkList, LinkSettingError, TransportSection};
use crate::syntax::TomlFault;
use crate::LinkRank;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeFile {
    journal: PathBuf,
    rights: PathBuf,
    matrix: toml::Table,
    cot: CotSection,
    tak: Option<TakSection>,
    #[serde(default)]
    transport: TransportSection,
    link: Option<LinkList>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CotSection {
    cell: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TakSection {
    connection: String,
    address: String,
    server_name: String,
    authorities: PathBuf,
    certificate: Option<PathBuf>,
    key: Option<PathBuf>,
    presentation: Option<String>,
    #[serde(default)]
    publish: bool,
}

/// Configuration refusée. Rien n'a été connecté ni écrit.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error("{path:?} n'est pas un texte UTF-8")]
    NotText { path: PathBuf },
    #[error("configuration refusée, {0}")]
    Syntax(TomlFault),
    #[error(transparent)]
    Link(LinkSettingError),
    /// Refus d'un lien écrit dans une liste `[[link]]`.
    #[error("lien {rank} : {fault}")]
    LinkAt {
        rank: LinkRank,
        fault: LinkSettingError,
    },
    #[error("la clé partagée {path:?} ne fait pas 32 octets")]
    KeyLength { path: PathBuf },
    #[error(
        "{path:?} : 32 octets identiques, ce n'est pas une clé tirée au hasard ; en faire une \
         avec « head -c 32 /dev/urandom »"
    )]
    WeakKey { path: PathBuf },
    #[error(
        "{path:?} a le même contenu que l'identité du nœud : en faire une neuve avec « head -c \
         32 /dev/urandom » et la copier sur tous les nœuds qui la partagent"
    )]
    KeyIsIdentity { path: PathBuf },
    #[error("fichier d'époque {path:?} : un fichier dans un dossier existant est attendu")]
    EpochFile { path: PathBuf },
    /// `path`, que le nœud ou son journal écrit ou efface, est aussi `other`.
    #[error(
        "{path:?} est aussi {other:?}, un autre fichier du nœud : l'un des deux est écrit ou \
         effacé, chacun doit avoir un nom à lui"
    )]
    FileInUse { path: PathBuf, other: PathBuf },
    /// Une écriture pourrait suivre le lien et créer sa cible, quelle qu'elle soit.
    #[error(
        "{path:?} est un lien symbolique sans cible, et le nœud écrit ce fichier : donner le \
         fichier lui-même"
    )]
    DanglingLink { path: PathBuf },
    /// Sans le chemin réel d'un fichier écrit, rien ne dit qu'il n'en est pas un autre.
    #[error("{path:?} : {}", unresolved_advice(*.kind))]
    Unresolved { path: PathBuf, kind: io::ErrorKind },
    #[error("chemin {path:?} qui n'est pas en UTF-8")]
    Path { path: PathBuf },
    #[error("section [matrix] : {0}")]
    Matrix(Box<matrix::ConfigError>),
    #[error("section [matrix] refusée (lignes comptées dans la seule section réécrite), {0}")]
    MatrixSyntax(TomlFault),
    #[error("section [matrix] impossible à réécrire : {0}")]
    Rewrite(#[from] toml::ser::Error),
    #[error("identité manquante : `matrix.node.identity`")]
    MissingIdentity,
    #[error("l'identité {path:?} ne fait pas 32 octets")]
    IdentityLength { path: PathBuf },
    #[error("journal {path:?} : un fichier dans un dossier existant est attendu")]
    Journal { path: PathBuf },
    #[error("`cot.cell` : {0}")]
    Area(#[from] AreaError),
    #[error("`tak.connection` : {0}")]
    Connection(FieldError),
    #[error("`tak.certificate` et `tak.key` : les deux ou aucun")]
    HalfClientIdentity,
    /// `config` est le fichier lu, `None` avec [`Config::from_toml`].
    #[error("section [tak]{} : {error} ; corriger {fix}", of_file(.config.as_deref()))]
    Tak {
        config: Option<PathBuf>,
        error: mx_adapter_cot::ConfigError,
        fix: TakFix,
    },
    #[error("droits : {0}")]
    Rights(#[from] RightsError),
    #[error(
        "la clé publique du nœud, {}, n'est pas enrôlée dans les droits, ou est révoquée ou \
         expirée",
        hex::encode(&.key.0)
    )]
    NotEnrolled { key: PublicKey },
    #[error(
        "la clé publique du nœud, {}, n'a pas le droit d'écrire ses objets CoT, sous `{}` de la \
         cellule `cot.cell`",
        hex::encode(&.key.0),
        .prefix.as_str()
    )]
    NoWriteRight {
        key: PublicKey,
        prefix: EntityPrefix,
    },
    /// Ne se produit pas : la cellule est jugée avant.
    #[error("préfixe refusé : {0}")]
    Prefix(#[from] EntityPrefixError),
    #[error("`--json` et une section [tak] s'excluent : ôter la section, ou lancer sans `--json`")]
    TakWithText,
    #[error(
        "section [cot] absente : `--json` exige sa `cell`, la cellule que la ligne `ready` annonce"
    )]
    NoCell,
}

/// Ce à quoi le nœud sera relié.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interface {
    Tak,
    Text,
    /// Aucun : le journal ou l'époque sont à remettre en état, rien n'est écrit pour le nœud.
    Repair,
}

/// Ce qu'un refus de la section `[tak]` demande de corriger.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TakFix {
    Setting(&'static str),
    File(PathBuf),
    /// Aucun réglage en particulier.
    Section,
}

impl core::fmt::Display for TakFix {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Setting(name) => write!(f, "`{name}`"),
            Self::File(path) => write!(f, "{path:?}"),
            Self::Section => f.write_str("la section [tak]"),
        }
    }
}

/// ` de "<fichier>"`, ou rien sans fichier.
fn of_file(file: Option<&Path>) -> String {
    file.map_or_else(String::new, |file| format!(" de {file:?}"))
}

/// Ce que dit un chemin écrit qui ne se résout pas, après le chemin.
fn unresolved_advice(kind: io::ErrorKind) -> String {
    if kind == io::ErrorKind::PermissionDenied {
        return "accès refusé à ce chemin, et le nœud y écrit : donner à ce compte les droits sur \
                ce dossier et ceux qui le contiennent"
            .to_owned();
    }
    format!(
        "le dossier de ce fichier est introuvable ou son chemin ne se résout pas ({kind}), et le \
         nœud y écrit : créer ce dossier ou corriger le chemin ; si le chemin réel est très long, \
         en donner un plus court"
    )
}

impl From<LinkSettingError> for ConfigError {
    fn from(fault: LinkSettingError) -> Self {
        Self::Link(fault)
    }
}

impl From<settings::Refused> for ConfigError {
    fn from(refused: settings::Refused) -> Self {
        let fault = refused.fault;
        match refused.rank {
            Some(rank) => Self::LinkAt { rank, fault },
            None => Self::Link(fault),
        }
    }
}

/// Configuration d'un nœud, jugée avec les fichiers qu'elle désigne.
#[derive(Debug)]
pub struct Config {
    pub(crate) node: matrix::NodeConfig,
    journal: PathBuf,
    pub(crate) rights: Rights,
    /// Le fichier que [`Config::rights`] a lu, que les messages nomment.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "lu par `run` seulement")
    )]
    pub(crate) rights_file: PathBuf,
    pub(crate) area: EntityArea,
    public_key: PublicKey,
    /// `cot.cell`.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "lu par `run` seulement")
    )]
    pub(crate) cell: String,
    pub(crate) tak: Option<CotClientConfig>,
    pub(crate) publish: bool,
    pub(crate) mode: Mode,
    /// Un par voisin, au moins un, dans l'ordre du fichier.
    pub(crate) addresses: Vec<Addresses>,
    /// Octets d'une trame mx, écrits dans `matrix.transport.frame_bytes` ou le budget du lien.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "lu par `run` seulement")
    )]
    pub(crate) frame_bytes: usize,
}

/// Mode de chiffrement, sa clé lue.
#[derive(Debug)]
pub(crate) enum Mode {
    /// `identity` est relu à l'ouverture des liens, pour signer la clé de lien.
    Noise {
        identity: PathBuf,
    },
    AeadPsk {
        psk: Psk,
        key_id: KeyId,
        epoch_file: PathBuf,
    },
    External {
        reason: Reason,
    },
}

impl Config {
    /// Comme [`Config::from_toml`], les chemins relatifs partant du dossier de `path`. Refuse
    /// en plus un fichier écrit qui est `path` lui-même et, sous Unix, un `path` que le groupe ou
    /// les autres peuvent modifier.
    ///
    /// # Errors
    ///
    /// Une variante de [`ConfigError`].
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::read(path.as_ref(), Interface::Tak)
    }

    /// Comme [`from_file`](Self::from_file), pour le mode texte : une section `[tak]` est
    /// refusée, et le droit d'écrire les objets CoT n'est pas exigé.
    ///
    /// # Errors
    ///
    /// Ceux de [`from_file`](Self::from_file), et le refus de `[tak]` ou d'un `[cot]` absent.
    pub fn for_text(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::read(path.as_ref(), Interface::Text)
    }

    /// Comme [`from_file`](Self::from_file), pour [`reset_journal`](Self::reset_journal) et
    /// [`reset_epoch`](Self::reset_epoch), qui ne demandent pas quel mode fera tourner le nœud :
    /// le droit d'écrire les objets CoT n'est pas exigé.
    ///
    /// # Errors
    ///
    /// Ceux de [`from_file`](Self::from_file), hors ce droit.
    pub fn for_repair(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::read(path.as_ref(), Interface::Repair)
    }

    fn read(path: &Path, interface: Interface) -> Result<Self, ConfigError> {
        let bytes = files::read_unshared(path, TEXT_LIMIT)?;
        let text = String::from_utf8(bytes).map_err(|_| ConfigError::NotText {
            path: path.to_owned(),
        })?;
        let directory = path.parent().unwrap_or(Path::new(""));
        Self::judge(&text, directory, path.file_name(), interface)
    }

    /// Lit une configuration déjà en mémoire et les fichiers qu'elle désigne, les chemins
    /// relatifs partant de `directory` (vide : le dossier courant). Ils sont rendus absolus ici :
    /// un changement de dossier courant ensuite est sans effet. L'enrôlement et le droit du nœud
    /// sont jugés à l'heure du système.
    ///
    /// Le nœud écrit ou efface le journal et, en `aead_psk`, le fichier d'époque, chacun avec son
    /// `.new` et son `.lock` ; ceux d'un journal qui est un lien symbolique sont aussi à côté de sa
    /// cible. Sont refusés : un de ces fichiers qui est un autre d'entre eux ou un fichier
    /// seulement lu (identité, clé partagée, droits, fichiers TAK), chemins résolus et, sous Unix,
    /// liens durs compris ; l'un d'eux qui est un lien symbolique sans cible ; et l'un d'eux dont le
    /// dossier, ou lui-même s'il existe, ne se résout pas. Ne sont pas vus :
    /// le fichier de configuration, qui n'est pas comparé ([`Config::from_file`] le compare), et qui,
    /// nommé comme le `.new` du journal ou de l'époque, est effacé à l'ouverture ; pour un fichier
    /// pas encore créé, deux noms qui ne diffèrent que par la casse sur un système de fichiers qui
    /// l'ignore, et un même dossier monté à deux endroits ; un lien créé après la lecture.
    ///
    /// `Ok` ne dit ni que le serveur TAK répond, acceptera le certificat ou que les certificats
    /// sont encore valides, ni que le journal s'ouvrira : il n'est pas lu. Il ne dit pas non plus
    /// qu'un voisin répond ou a la même clé partagée, ni que le fichier d'époque est sain : il
    /// n'est pas lu.
    ///
    /// # Errors
    ///
    /// Une variante de [`ConfigError`].
    pub fn from_toml(text: &str, directory: impl AsRef<Path>) -> Result<Self, ConfigError> {
        Self::judge(text, directory.as_ref(), None, Interface::Tak)
    }

    /// [`Config::from_toml`] ; `itself` est le nom, dans `directory`, du fichier lu.
    fn judge(
        text: &str,
        directory: &Path,
        itself: Option<&OsStr>,
        interface: Interface,
    ) -> Result<Self, ConfigError> {
        let mut directory = directory;
        if directory.as_os_str().is_empty() {
            directory = Path::new(".");
        }
        let absolute = std::path::absolute(directory).map_err(|error| FileError::Read {
            path: directory.to_owned(),
            kind: error.kind(),
        })?;
        let directory = absolute.as_path();
        if interface == Interface::Text
            && toml::from_str::<toml::Table>(text).is_ok_and(|table| !table.contains_key("cot"))
        {
            return Err(ConfigError::NoCell);
        }
        let mut file: NodeFile = toml::from_str(text)
            .map_err(|error| ConfigError::Syntax(TomlFault::new(text, error).in_link(text)))?;
        if interface == Interface::Text && file.tak.is_some() {
            return Err(ConfigError::TakWithText);
        }
        let choice = settings::choice(file.transport)?;
        let links = settings::links(file.link)?;

        // `matrix` ouvre l'identité depuis le dossier courant : le chemin est complété ici.
        let mut identity = None;
        if let Some(toml::Value::String(written)) = file
            .matrix
            .get_mut("node")
            .and_then(|node| node.get_mut("identity"))
        {
            let path = directory.join(&*written);
            *written = path
                .to_str()
                .ok_or_else(|| ConfigError::Path { path: path.clone() })?
                .to_owned();
            identity = Some(path);
        }
        let budget = choice.budget();
        let written = frame_bytes(&mut file.matrix, budget);
        let block = toml::to_string(&file.matrix)?;
        // L'erreur TOML de `matrix` recopie la ligne fautive : elle est refaite sans.
        let node = matrix::NodeConfig::from_toml(&block).map_err(|error| match error {
            matrix::ConfigError::Toml(error) => {
                ConfigError::MatrixSyntax(TomlFault::new(&block, error))
            }
            error => ConfigError::Matrix(Box::new(error)),
        })?;
        if written.is_some_and(|bytes| usize::try_from(bytes).is_ok_and(|bytes| bytes > budget)) {
            let budget = LinkBudget(budget);
            return Err(LinkSettingError::FrameBytes { budget }.into());
        }
        let frame_bytes = written.map_or(budget, |bytes| usize::try_from(bytes).unwrap_or(budget));
        let identity = identity.ok_or(ConfigError::MissingIdentity)?;
        let public_key = public_key(&identity)?;
        let own = links
            .addresses
            .iter()
            .position(|link| link.neighbor.0 == public_key.0);
        if let Some(index) = own {
            return Err(links.refused(index, LinkSettingError::SelfNeighbor).into());
        }

        let journal = directory.join(&file.journal);
        let in_a_directory = journal.parent().is_some_and(Path::is_dir);
        if file.journal.as_os_str().is_empty()
            || names_a_directory(&file.journal)
            || journal.is_dir()
            || !in_a_directory
        {
            return Err(ConfigError::Journal { path: journal });
        }
        let mut read = vec![identity.clone(), directory.join(&file.rights)];
        read.extend(itself.map(|name| directory.join(name)));
        read.extend(cited(&choice, file.tak.as_ref()).map(|path| directory.join(path)));
        let mode = mode(choice, directory, identity, public_key)?;
        let epoch_file = match &mode {
            Mode::AeadPsk { epoch_file, .. } => Some(epoch_file.as_path()),
            Mode::Noise { .. } | Mode::External { .. } => None,
        };
        keep_apart(&journal, epoch_file, &read)?;

        let rights_file = directory.join(&file.rights);
        let rights = Rights::from_file(&rights_file)?;
        let area = EntityArea::new(rights.theatre(), &file.cot.cell)?;
        may_write(&rights, &area, &file.cot.cell, public_key, interface)?;

        let publish = file.tak.as_ref().is_some_and(|tak| tak.publish);
        let config = itself.map(|name| directory.join(name));
        let tak = file
            .tak
            .map(|section| tak(section, directory, config.as_deref()))
            .transpose()?;
        Ok(Self {
            node,
            journal,
            rights,
            rights_file,
            area,
            public_key,
            cell: file.cot.cell,
            tak,
            publish,
            mode,
            addresses: links.addresses,
            frame_bytes,
        })
    }

    /// Mode de chiffrement choisi, tel qu'il s'écrit : `noise`, `aead_psk` ou `external`.
    #[must_use]
    pub fn encryption(&self) -> &'static str {
        match self.mode {
            Mode::Noise { .. } => "noise",
            Mode::AeadPsk { .. } => "aead_psk",
            Mode::External { .. } => "external",
        }
    }

    /// Les voisins des liens, au moins un, dans l'ordre du fichier, à donner à
    /// [`Config::assemble`].
    #[must_use]
    pub fn neighbors(&self) -> Vec<NodeId> {
        self.addresses.iter().map(|link| link.neighbor).collect()
    }

    /// Chemin absolu du journal, complété par le dossier de la configuration.
    #[must_use]
    pub fn journal(&self) -> &Path {
        &self.journal
    }

    #[must_use]
    pub fn public_key(&self) -> PublicKey {
        self.public_key
    }

    /// La clé publique du nœud en hexadécimal, forme à donner en `link.neighbor`.
    #[must_use]
    pub fn public_key_text(&self) -> String {
        hex::encode(&self.public_key.0)
    }

    #[must_use]
    pub fn rights(&self) -> &Rights {
        &self.rights
    }

    /// Vrai quand le nœud mène les sessions de ses liens, en `noise`.
    #[cfg_attr(
        not(target_os = "linux"),
        expect(dead_code, reason = "lu par `start` seulement")
    )]
    pub(crate) fn runs_sessions(&self) -> bool {
        matches!(self.mode, Mode::Noise { .. })
    }

    #[must_use]
    pub fn has_tak(&self) -> bool {
        self.tak.is_some()
    }
}

/// Clé publique de l'identité.
fn public_key(path: &Path) -> Result<PublicKey, ConfigError> {
    Ok(signer(path)?.public_key())
}

/// Le signataire de l'identité : 32 octets bruts, ni plus ni moins.
pub(crate) fn signer(path: &Path) -> Result<Ed25519Signer, ConfigError> {
    let wrong_length = || ConfigError::IdentityLength {
        path: path.to_owned(),
    };
    let bytes = files::read_secret(path, TEXT_LIMIT)?;
    let seed = <[u8; SEED_BYTES]>::try_from(bytes).map_err(|_| wrong_length())?;
    Ok(Ed25519Signer::from_seed(seed))
}

/// Valeur de `transport.frame_bytes` écrite dans `matrix` ; absente, `budget` y est mis.
fn frame_bytes(matrix: &mut toml::Table, budget: usize) -> Option<i64> {
    let transport = matrix
        .entry("transport")
        .or_insert_with(|| toml::Value::Table(toml::Table::new()))
        .as_table_mut()?;
    if let Some(written) = transport.get("frame_bytes") {
        return written.as_integer();
    }
    let budget = i64::try_from(budget).unwrap_or(i64::MAX);
    transport.insert("frame_bytes".to_owned(), toml::Value::Integer(budget));
    None
}

/// Lit la clé partagée et juge l'emplacement du fichier d'époque, sans le lire.
fn mode(
    choice: Choice,
    directory: &Path,
    identity: PathBuf,
    node: PublicKey,
) -> Result<Mode, ConfigError> {
    Ok(match choice {
        Choice::Noise => Mode::Noise { identity },
        Choice::External { reason } => Mode::External { reason },
        Choice::AeadPsk {
            key_file,
            key_id,
            epoch_file,
        } => {
            let path = directory.join(key_file);
            let bytes = files::read_secret(&path, TEXT_LIMIT)?;
            let key = <[u8; SEED_BYTES]>::try_from(bytes)
                .map_err(|_| ConfigError::KeyLength { path: path.clone() })?;
            if key.iter().all(|byte| Some(byte) == key.first()) {
                return Err(ConfigError::WeakKey { path });
            }
            // La clé publique que donnerait la clé partagée : le contenu est comparé sans garder
            // la graine du nœud.
            if Ed25519Signer::from_seed(key).public_key() == node {
                return Err(ConfigError::KeyIsIdentity { path });
            }
            let written = epoch_file;
            let epoch_file = directory.join(&written);
            let in_a_directory = epoch_file.parent().is_some_and(Path::is_dir);
            if written.as_os_str().is_empty()
                || names_a_directory(&written)
                || epoch_file.is_dir()
                || !in_a_directory
            {
                return Err(ConfigError::EpochFile { path: epoch_file });
            }
            Mode::AeadPsk {
                psk: Psk::new(key),
                key_id,
                epoch_file,
            }
        }
    })
}

/// Vrai pour un nom écrit avec un séparateur à la fin, que les fonctions de `Path` ignorent.
fn names_a_directory(path: &Path) -> bool {
    let last = path.as_os_str().as_encoded_bytes().last();
    last.is_some_and(|&byte| std::path::is_separator(char::from(byte)))
}

/// La clé partagée et les fichiers TAK, tels qu'écrits.
fn cited<'a>(choice: &'a Choice, tak: Option<&'a TakSection>) -> impl Iterator<Item = &'a PathBuf> {
    let key_file = match choice {
        Choice::AeadPsk { key_file, .. } => Some(key_file),
        Choice::Noise | Choice::External { .. } => None,
    };
    let tak = tak.map(|tak| {
        [
            Some(&tak.authorities),
            tak.certificate.as_ref(),
            tak.key.as_ref(),
        ]
    });
    key_file
        .into_iter()
        .chain(tak.into_iter().flatten().flatten())
}

/// Refuse qu'un fichier écrit ou effacé, par le nœud ou par son journal, soit aussi un autre
/// fichier du nœud, un lien symbolique sans cible, ou un chemin qui ne se résout pas. Deux
/// fichiers de `read`, seulement lus, peuvent être le même.
fn keep_apart(
    journal: &Path,
    epoch_file: Option<&Path>,
    read: &[PathBuf],
) -> Result<(), ConfigError> {
    let written = written(journal, epoch_file);
    if let Some(path) = written.iter().flatten().find(|path| dangling(path)) {
        return Err(ConfigError::DanglingLink { path: path.clone() });
    }
    for path in written.iter().flatten() {
        if let Some(error) = unresolved(path) {
            let (path, kind) = (path.clone(), error.kind());
            return Err(ConfigError::Unresolved { path, kind });
        }
    }
    for (rank, names) in written.iter().enumerate() {
        for path in names {
            let later = written.iter().skip(rank + 1).flatten();
            if let Some(other) = later.chain(read).find(|other| same_file(path, other)) {
                return Err(ConfigError::FileInUse {
                    path: path.clone(),
                    other: other.clone(),
                });
            }
        }
    }
    Ok(())
}

/// Les fichiers écrits ou effacés, chacun sous ses noms : le journal, son `.new` et son `.lock`,
/// au chemin donné et à la cible d'un lien symbolique, où `mx-store-redb` écrit ; puis ceux de
/// l'époque. Les `.damaged-N` d'une remise à zéro sont des liens durs, qui n'écrasent rien.
fn written(journal: &Path, epoch_file: Option<&Path>) -> Vec<Vec<PathBuf>> {
    const SUFFIXES: [&str; 3] = ["", ".new", ".lock"];
    let target = fs::canonicalize(journal).ok();
    let journal = SUFFIXES.map(|suffix| {
        let names = [Some(journal), target.as_deref()].into_iter().flatten();
        names.map(|name| epoch::beside(name, suffix)).collect()
    });
    let epoch_file = epoch_file
        .into_iter()
        .flat_map(|path| SUFFIXES.map(|suffix| vec![epoch::beside(path, suffix)]));
    journal.into_iter().chain(epoch_file).collect()
}

/// Vrai pour un lien symbolique dont la cible manque ou ne s'atteint pas.
fn dangling(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|it| it.is_symlink()) && fs::metadata(path).is_err()
}

/// L'échec à résoudre le dossier de `path`, ou `path` lui-même quand il existe : la comparaison
/// des fichiers le tiendrait à tort pour différent de tous.
fn unresolved(path: &Path) -> Option<io::Error> {
    let parent = path.parent().map_or(Ok(PathBuf::new()), fs::canonicalize);
    let itself = || fs::metadata(path).and_then(|_| fs::canonicalize(path));
    parent.err().or_else(|| match itself() {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Some(error),
        _ => None,
    })
}

/// Vrai si les deux chemins absolus mènent au même fichier, présent ou à créer, aux limites dites
/// par [`Config::from_toml`].
pub(crate) fn same_file(one: &Path, other: &Path) -> bool {
    resolved(one).any(|name| resolved(other).any(|it| it == name)) || same_inode(one, other)
}

/// L'entrée de `path` dans son dossier résolu, et ce que `path` désigne s'il existe.
fn resolved(path: &Path) -> impl Iterator<Item = PathBuf> {
    let entry = path
        .parent()
        .and_then(|parent| fs::canonicalize(parent).ok())
        .zip(path.file_name())
        .map(|(parent, name)| parent.join(name));
    entry.into_iter().chain(fs::canonicalize(path).ok())
}

/// Un lien dur. Hors d'Unix, il n'est pas vu.
fn same_inode(one: &Path, other: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let inode = |path| fs::metadata(path).ok().map(|it| (it.dev(), it.ino()));
        inode(one).is_some_and(|first| inode(other) == Some(first))
    }
    #[cfg(not(unix))]
    {
        let _ = (one, other);
        false
    }
}

/// Refuse un nœud que les droits n'enrôlent pas ou qui, relié à TAK, ne peut pas écrire dans
/// `area`.
fn may_write(
    rights: &Rights,
    area: &EntityArea,
    cell: &str,
    key: PublicKey,
    interface: Interface,
) -> Result<(), ConfigError> {
    let now = Hlc::from_raw(wall_time().0.saturating_mul(1 << 16));
    if !rights.registry().is_authorized(&key, now) {
        return Err(ConfigError::NotEnrolled { key });
    }
    if interface != Interface::Tak {
        return Ok(());
    }
    // Tous les objets CoT ont un nom sous le même préfixe : celui d'un UID quelconque suffit.
    let writable = Uid::new("mx-node")
        .ok()
        .and_then(|uid| area.entity(&uid).ok())
        .is_some_and(|entity| rights.registry().can_write(&key, &entity, now));
    if !writable {
        let prefix = format!("{cell}/obs/cot").parse()?;
        return Err(ConfigError::NoWriteRight { key, prefix });
    }
    Ok(())
}

fn tak(
    section: TakSection,
    directory: &Path,
    config: Option<&Path>,
) -> Result<CotClientConfig, ConfigError> {
    use mx_adapter_cot::ConfigError as Cot;
    let refused = |error: Cot| {
        let file = |name: &PathBuf| TakFix::File(directory.join(name));
        let fix = match error {
            Cot::Address => TakFix::Setting("tak.address"),
            Cot::ServerName => TakFix::Setting("tak.server_name"),
            Cot::PresentationName => TakFix::Setting("tak.presentation"),
            Cot::PublicationWithoutPresentation => TakFix::Setting("tak.publish"),
            Cot::NoAuthority | Cot::Authority => file(&section.authorities),
            Cot::ClientCertificate => section.certificate.as_ref().map_or(TakFix::Section, file),
            Cot::EncryptedKey | Cot::ClientKey => {
                section.key.as_ref().map_or(TakFix::Section, file)
            }
            // Aucun réglage d'ici ne les provoque ; l'énumération peut grandir.
            _ => TakFix::Section,
        };
        ConfigError::Tak {
            config: config.map(Path::to_owned),
            error,
            fix,
        }
    };
    let connection = ConnectionId::new(&section.connection).map_err(ConfigError::Connection)?;
    let authorities = files::read(&directory.join(&section.authorities), TEXT_LIMIT)?;
    let identity = match (&section.certificate, &section.key) {
        (Some(certificate), Some(key)) => Some((
            files::read(&directory.join(certificate), TEXT_LIMIT)?,
            files::read_secret(&directory.join(key), TEXT_LIMIT)?,
        )),
        (None, None) => None,
        _ => return Err(ConfigError::HalfClientIdentity),
    };
    let identity = identity
        .as_ref()
        .map(|(certificates, key)| ClientIdentity { certificates, key });
    let mut client = CotClientConfig::new(
        &section.address,
        &section.server_name,
        &authorities,
        identity,
        connection,
    )
    .map_err(refused)?;
    if let Some(name) = &section.presentation {
        client = client.with_presentation(name).map_err(refused)?;
    } else if section.publish {
        // La publication se branche à l'assemblage : sa condition est jugée dès maintenant.
        return Err(refused(Cot::PublicationWithoutPresentation));
    }
    Ok(client)
}
