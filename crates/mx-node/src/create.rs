//! Création des fichiers d'un essai à deux nœuds.

use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::{
    EntityName, EntityPrefix, EntityPrefixError, Hlc, Operation, OperationError, Priority,
};
use matrix::mx_crypto::{seal, Ed25519Signer, SealError};
use matrix::mx_registry::{self, RegistryError};
use matrix::ports::Signer;
use mx_adapter_cot::{AreaError, EntityArea};

use crate::files;
use crate::hex;
use crate::rights::{RightsFile, VERSION};

const SEED_BYTES: usize = 32;

/// Essai non créé.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CreateError {
    #[error("{path:?} n'est pas vide : rien n'est écrasé")]
    NotEmpty { path: PathBuf },
    #[error("les clés ne se créent que sous Linux ou un autre Unix")]
    Unsupported,
    #[error("aléa indisponible : {kind}")]
    Entropy { kind: io::ErrorKind },
    #[error("écriture de {path:?} impossible : {kind}")]
    Write { path: PathBuf, kind: io::ErrorKind },
    #[error("théâtre ou cellule refusés : {0}")]
    Area(#[from] AreaError),
    #[error("droits refusés : {0}")]
    Registry(#[from] RegistryError),
    #[error("préfixe refusé : {0}")]
    Prefix(#[from] EntityPrefixError),
    #[error("opération refusée : {0}")]
    Operation(#[from] OperationError),
    #[error("signature impossible : {0}")]
    Seal(#[from] SealError),
    #[error("fichier des droits impossible à écrire : {0}")]
    Serialize(#[from] toml::ser::Error),
}

/// 32 octets de `/dev/urandom`.
///
/// # Errors
///
/// Une erreur de lecture, et hors d'Unix [`io::ErrorKind::Unsupported`].
pub fn system_entropy() -> io::Result<[u8; SEED_BYTES]> {
    #[cfg(unix)]
    {
        use std::io::Read;
        let mut seed = [0; SEED_BYTES];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut seed)?;
        Ok(seed)
    }
    #[cfg(not(unix))]
    {
        Err(io::ErrorKind::Unsupported.into())
    }
}

/// Crée sous `directory` les fichiers d'un essai à deux nœuds : `admin/anchor.key`, puis pour
/// `a` et `b` la configuration, l'identité et le même fichier des droits. Chaque nœud y est
/// enrôlé et peut écrire sous `<cell>/obs`. La clé d'administration n'est écrite que dans
/// `admin`.
///
/// `entropy` rend trois graines : administration, nœud `a`, nœud `b`. En donner une autre que
/// [`system_entropy`] ne convient qu'à un test.
///
/// Sous Unix, les dossiers sont en mode 0700 et les clés en 0600 ; ailleurs, aucun droit d'accès
/// n'est posé. `Ok` ne dit pas que les fichiers survivent à une coupure de courant.
///
/// # Errors
///
/// Une variante de [`CreateError`]. Les noms, l'aléa et un dossier non vide sont jugés avant
/// toute écriture ; après [`CreateError::Write`], `directory` peut rester incomplet.
pub fn create(
    directory: &Path,
    theatre: &str,
    cell: &str,
    mut entropy: impl FnMut() -> io::Result<[u8; SEED_BYTES]>,
) -> Result<(), CreateError> {
    refuse_occupied(directory)?;
    EntityArea::new(theatre, cell)?;
    let mut seed = || {
        entropy().map_err(|error| match error.kind() {
            io::ErrorKind::Unsupported => CreateError::Unsupported,
            kind => CreateError::Entropy { kind },
        })
    };
    let admin_seed = seed()?;
    let seeds = [("a", seed()?), ("b", seed()?)];
    let rights = rights(theatre, cell, admin_seed, seeds.map(|(_, seed)| seed))?;
    let config = configuration(cell);

    let directory_of = |name: &str| {
        let path = directory.join(name);
        files::private_directory(&path).map_err(|error| unwritten(&path, &error))?;
        Ok::<_, CreateError>(path)
    };
    directory_of("")?;
    let secret = |path: PathBuf, content: &[u8]| {
        files::write_new_secret(&path, content).map_err(|error| unwritten(&path, &error))
    };
    let public = |path: PathBuf, content: &str| {
        files::write_new(&path, content.as_bytes()).map_err(|error| unwritten(&path, &error))
    };
    secret(directory_of("admin")?.join("anchor.key"), &admin_seed)?;
    for (name, seed) in &seeds {
        let node = directory_of(name)?;
        secret(node.join("identity.key"), seed)?;
        public(node.join("rights.toml"), &rights)?;
        public(node.join("node.toml"), &config)?;
    }
    Ok(())
}

fn unwritten(path: &Path, error: &io::Error) -> CreateError {
    CreateError::Write {
        path: path.to_owned(),
        kind: error.kind(),
    }
}

fn refuse_occupied(directory: &Path) -> Result<(), CreateError> {
    match std::fs::read_dir(directory) {
        Ok(mut entries) => match entries.next() {
            Some(_) => Err(CreateError::NotEmpty {
                path: directory.to_owned(),
            }),
            None => Ok(()),
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(unwritten(directory, &error)),
    }
}

/// Texte du fichier des droits.
fn rights(
    theatre: &str,
    cell: &str,
    admin_seed: [u8; SEED_BYTES],
    nodes: [[u8; SEED_BYTES]; 2],
) -> Result<String, CreateError> {
    let admin = Ed25519Signer::from_seed(admin_seed);
    let prefix: EntityPrefix = format!("{cell}/obs").parse()?;
    let mut operations = Vec::new();
    for node in nodes {
        let key = Ed25519Signer::from_seed(node).public_key();
        operations.push(signed(mx_registry::enrolment(theatre, &key)?, &admin)?);
        operations.push(signed(
            mx_registry::acl_grant(theatre, &key, &prefix)?,
            &admin,
        )?);
    }
    Ok(toml::to_string(&RightsFile {
        version: VERSION,
        theatre: theatre.to_owned(),
        anchor: vec![hex::encode(&admin.public_key().0)],
        operations,
    })?)
}

/// L'opération de registre `content`, signée par `admin`, en hexadécimal.
fn signed(
    (entity, payload): (EntityName, Vec<u8>),
    admin: &Ed25519Signer,
) -> Result<String, CreateError> {
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(1_000),
        admin.public_key(),
        Priority::Flash,
        payload,
    )?;
    Ok(hex::encode(&seal(&op, admin)?.encode()))
}

/// Configuration d'un nœud de l'essai. `cell` est déjà validée : aucun caractère à échapper.
fn configuration(cell: &str) -> String {
    format!(
        r#"# Les chemins relatifs partent du dossier de ce fichier.
journal = "journal.redb"
rights = "rights.toml"

[matrix.node]
identity = "identity.key"

[matrix.transport]
frame_bytes = 1200

[cot]
cell = "{cell}"

# Serveur TAK : remplir puis décommenter (voir le mode d'emploi de mx-node).
# [tak]
# connection = "tak-a"
# address = "tak.example:8089"
# server_name = "tak.example"
# authorities = "tak/ca.pem"
# certificate = "tak/client.pem"
# key = "tak/client.key"
# presentation = "mx-a"
# publish = true
"#
    )
}
