//! Fichier de configuration d'un nœud, et tout ce qu'il désigne, lu et jugé avant toute
//! connexion.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use matrix::mx_core::{Hlc, PublicKey};
use matrix::mx_crypto::Ed25519Signer;
use matrix::ports::{AccessPolicy, Signer};
use mx_adapter_cot::{
    AreaError, ClientIdentity, ConnectionId, CotClientConfig, EntityArea, FieldError, Uid,
};
use serde::Deserialize;

use crate::files::{self, FileError, SEED_BYTES, TEXT_LIMIT};
use crate::rights::{Rights, RightsError};
use crate::syntax::TomlFault;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NodeFile {
    journal: PathBuf,
    rights: PathBuf,
    matrix: toml::Table,
    cot: CotSection,
    tak: Option<TakSection>,
    /// Lu pour être refusé par son nom.
    link: Option<toml::Value>,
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
    #[error(
        "section [link] : le lien entre nœuds n'est pas encore pris en charge, retirer la section"
    )]
    LinkNotSupported,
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
    #[error("section [tak] : {0}")]
    Tak(#[from] mx_adapter_cot::ConfigError),
    #[error("droits : {0}")]
    Rights(#[from] RightsError),
    #[error(
        "la clé publique du nœud, {key:?}, n'est pas enrôlée dans les droits, ou est révoquée ou \
         expirée"
    )]
    NotEnrolled { key: PublicKey },
    #[error("la clé publique du nœud, {key:?}, n'a pas le droit d'écrire ses objets CoT")]
    NoWriteRight { key: PublicKey },
}

/// Configuration d'un nœud, jugée avec les fichiers qu'elle désigne.
#[derive(Debug)]
pub struct Config {
    pub(crate) node: matrix::NodeConfig,
    journal: PathBuf,
    pub(crate) rights: Rights,
    pub(crate) area: EntityArea,
    public_key: PublicKey,
    pub(crate) tak: Option<CotClientConfig>,
    pub(crate) publish: bool,
}

impl Config {
    /// Comme [`Config::from_toml`], les chemins relatifs partant du dossier de `path`.
    ///
    /// # Errors
    ///
    /// Une variante de [`ConfigError`].
    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let path = path.as_ref();
        let bytes = files::read(path, TEXT_LIMIT)?;
        let text = String::from_utf8(bytes).map_err(|_| ConfigError::NotText {
            path: path.to_owned(),
        })?;
        Self::from_toml(&text, path.parent().unwrap_or(Path::new("")))
    }

    /// Lit une configuration déjà en mémoire et les fichiers qu'elle désigne, les chemins
    /// relatifs partant de `directory` (vide : le dossier courant). L'enrôlement et le droit du
    /// nœud sont jugés à l'heure du système.
    ///
    /// `Ok` ne dit ni que le serveur TAK répond, acceptera le certificat ou que les certificats
    /// sont encore valides, ni que le journal s'ouvrira : il n'est pas lu.
    ///
    /// # Errors
    ///
    /// Une variante de [`ConfigError`].
    pub fn from_toml(text: &str, directory: impl AsRef<Path>) -> Result<Self, ConfigError> {
        let mut directory = directory.as_ref();
        if directory.as_os_str().is_empty() {
            directory = Path::new(".");
        }
        let mut file: NodeFile = toml::from_str(text)
            .map_err(|error| ConfigError::Syntax(TomlFault::new(text, error)))?;
        if file.link.is_some() {
            return Err(ConfigError::LinkNotSupported);
        }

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
        let block = toml::to_string(&file.matrix)?;
        // L'erreur TOML de `matrix` recopie la ligne fautive : elle est refaite sans.
        let node = matrix::NodeConfig::from_toml(&block).map_err(|error| match error {
            matrix::ConfigError::Toml(error) => {
                ConfigError::MatrixSyntax(TomlFault::new(&block, error))
            }
            error => ConfigError::Matrix(Box::new(error)),
        })?;
        let public_key = public_key(&identity.ok_or(ConfigError::MissingIdentity)?)?;

        let journal = directory.join(&file.journal);
        let in_a_directory = journal.parent().is_some_and(Path::is_dir);
        if file.journal.as_os_str().is_empty() || journal.is_dir() || !in_a_directory {
            return Err(ConfigError::Journal { path: journal });
        }

        let rights = Rights::from_file(directory.join(&file.rights))?;
        let area = EntityArea::new(rights.theatre(), &file.cot.cell)?;
        may_write(&rights, &area, public_key)?;

        let publish = file.tak.as_ref().is_some_and(|tak| tak.publish);
        let tak = file
            .tak
            .map(|section| tak(section, directory))
            .transpose()?;
        Ok(Self {
            node,
            journal,
            rights,
            area,
            public_key,
            tak,
            publish,
        })
    }

    /// Chemin du journal, complété par le dossier de la configuration.
    #[must_use]
    pub fn journal(&self) -> &Path {
        &self.journal
    }

    #[must_use]
    pub fn public_key(&self) -> PublicKey {
        self.public_key
    }

    #[must_use]
    pub fn rights(&self) -> &Rights {
        &self.rights
    }

    #[must_use]
    pub fn has_tak(&self) -> bool {
        self.tak.is_some()
    }
}

/// Clé publique de l'identité : 32 octets bruts, ni plus ni moins.
fn public_key(path: &Path) -> Result<PublicKey, ConfigError> {
    let wrong_length = || ConfigError::IdentityLength {
        path: path.to_owned(),
    };
    let bytes = files::read_secret(path, TEXT_LIMIT)?;
    let seed = <[u8; SEED_BYTES]>::try_from(bytes).map_err(|_| wrong_length())?;
    Ok(Ed25519Signer::from_seed(seed).public_key())
}

/// Refuse un nœud que les droits n'enrôlent pas ou qui ne peut pas écrire dans `area`.
fn may_write(rights: &Rights, area: &EntityArea, key: PublicKey) -> Result<(), ConfigError> {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let now =
        Hlc::from_raw(u64::try_from(millis).map_or(u64::MAX, |ms| ms.saturating_mul(1 << 16)));
    if !rights.registry().is_authorized(&key, now) {
        return Err(ConfigError::NotEnrolled { key });
    }
    // Tous les objets CoT ont un nom sous le même préfixe : celui d'un UID quelconque suffit.
    let writable = Uid::new("mx-node")
        .ok()
        .and_then(|uid| area.entity(&uid).ok())
        .is_some_and(|entity| rights.registry().can_write(&key, &entity, now));
    if !writable {
        return Err(ConfigError::NoWriteRight { key });
    }
    Ok(())
}

fn tak(section: TakSection, directory: &Path) -> Result<CotClientConfig, ConfigError> {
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
    let mut config = CotClientConfig::new(
        &section.address,
        &section.server_name,
        &authorities,
        identity,
        connection,
    )?;
    if let Some(name) = &section.presentation {
        config = config.with_presentation(name)?;
    } else if section.publish {
        // La publication se branche à l'assemblage : sa condition est jugée dès maintenant.
        return Err(mx_adapter_cot::ConfigError::PublicationWithoutPresentation.into());
    }
    Ok(config)
}
