//! Création des fichiers d'un essai de deux à cinq nœuds en chaîne.

use std::io;
use std::path::{Path, PathBuf};

use matrix::mx_core::{
    EntityName, EntityPrefix, EntityPrefixError, Hlc, Operation, OperationError, Priority,
};
use matrix::mx_crypto::{seal, Ed25519Signer, SealError};
use matrix::mx_registry::{self, RegistryError};
use matrix::ports::Signer;
use mx_adapter_cot::{AreaError, EntityArea};

use crate::files::{self, SEED_BYTES};
use crate::hex;
use crate::rights::{RightsFile, VERSION};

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

/// Dossiers des nœuds d'un essai, dans l'ordre de la chaîne.
const NAMES: [&str; 5] = ["a", "b", "c", "d", "e"];
/// Premier port d'exemple : le lien de rang `k` prend `BASE_PORT + 2k` du côté de `a` et le
/// suivant de l'autre.
const BASE_PORT: u16 = 7400;

/// Nombre de nœuds d'un essai, de 2 à 5 ; 2 par défaut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChainLength(usize);

impl Default for ChainLength {
    fn default() -> Self {
        Self(2)
    }
}

/// Nombre de nœuds refusé.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("un essai compte de 2 à 5 nœuds, pas {0}")]
pub struct ChainLengthError(pub usize);

impl TryFrom<usize> for ChainLength {
    type Error = ChainLengthError;

    fn try_from(nodes: usize) -> Result<Self, ChainLengthError> {
        match nodes {
            2..=5 => Ok(Self(nodes)),
            _ => Err(ChainLengthError(nodes)),
        }
    }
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

/// [`create_chain`] à deux nœuds.
///
/// # Errors
///
/// Une variante de [`CreateError`].
pub fn create(
    directory: &Path,
    theatre: &str,
    cell: &str,
    entropy: impl FnMut() -> io::Result<[u8; SEED_BYTES]>,
) -> Result<(), CreateError> {
    create_chain(directory, theatre, cell, ChainLength::default(), entropy).map(|_| ())
}

/// Crée sous `directory` les fichiers d'un essai en chaîne : `admin/anchor.key`, puis pour chaque
/// nœud, `a`, `b` et la suite, la configuration, l'identité, la même clé partagée et le même
/// fichier des droits. Chaque nœud y est enrôlé, peut écrire sous `<cell>/obs` et `<cell>/state`,
/// et a pour voisins ceux qui le précèdent et le suivent. La clé d'administration n'est écrite que dans `admin`. Ni
/// journal ni fichier d'époque n'est créé. Rend les noms des dossiers des nœuds, dans l'ordre de la
/// chaîne.
///
/// `entropy` rend les graines dans cet ordre : administration, chaque nœud, clé partagée. En
/// donner une autre que [`system_entropy`] ne convient qu'à un test.
///
/// Sous Unix, les dossiers sont en mode 0700 et les clés en 0600 ; ailleurs, aucun droit d'accès
/// n'est posé. `Ok` ne dit pas que les fichiers survivent à une coupure de courant.
///
/// # Errors
///
/// Une variante de [`CreateError`]. Les noms, l'aléa et un dossier non vide sont jugés avant
/// toute écriture ; après [`CreateError::Write`], `directory` peut rester incomplet.
pub fn create_chain(
    directory: &Path,
    theatre: &str,
    cell: &str,
    length: ChainLength,
    mut entropy: impl FnMut() -> io::Result<[u8; SEED_BYTES]>,
) -> Result<&'static [&'static str], CreateError> {
    refuse_occupied(directory)?;
    EntityArea::new(theatre, cell)?;
    let mut seed = || {
        entropy().map_err(|error| match error.kind() {
            io::ErrorKind::Unsupported => CreateError::Unsupported,
            kind => CreateError::Entropy { kind },
        })
    };
    let admin_seed = seed()?;
    let names = NAMES.get(..length.0).unwrap_or(&NAMES);
    let seeds = names
        .iter()
        .map(|_| seed())
        .collect::<Result<Vec<_>, _>>()?;
    let psk = seed()?;
    let rights = rights(theatre, cell, admin_seed, &seeds)?;
    let public_key = |seed| hex::encode(&Ed25519Signer::from_seed(seed).public_key().0);
    let mut links: Vec<Vec<Link>> = names.iter().map(|_| Vec::new()).collect();
    // Un lien entre deux nœuds qui se suivent : un port de chaque côté.
    let ports = (BASE_PORT..).step_by(2);
    for (pair, (ends, port)) in seeds.windows(2).zip(ports).enumerate() {
        let &[first, second] = ends else {
            continue;
        };
        let (near, far) = (port, port.saturating_add(1));
        if let Some(links) = links.get_mut(pair) {
            links.push(Link {
                neighbor: public_key(second),
                listen: near,
                remote: far,
            });
        }
        if let Some(links) = links.get_mut(pair.saturating_add(1)) {
            links.push(Link {
                neighbor: public_key(first),
                listen: far,
                remote: near,
            });
        }
    }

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
    for ((name, seed), links) in names.iter().zip(&seeds).zip(&links) {
        let node = directory_of(name)?;
        secret(node.join("identity.key"), seed)?;
        secret(node.join("link.key"), &psk)?;
        public(node.join("rights.toml"), &rights)?;
        public(node.join("node.toml"), &configuration(cell, length, links))?;
    }
    Ok(names)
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
    nodes: &[[u8; SEED_BYTES]],
) -> Result<String, CreateError> {
    let admin = Ed25519Signer::from_seed(admin_seed);
    let prefixes = ["obs", "state"].map(|class| format!("{cell}/{class}").parse::<EntityPrefix>());
    let mut operations = Vec::new();
    for &node in nodes {
        let key = Ed25519Signer::from_seed(node).public_key();
        operations.push(signed(mx_registry::enrolment(theatre, &key)?, &admin)?);
        for prefix in &prefixes {
            let prefix = prefix.as_ref().map_err(|error| *error)?;
            operations.push(signed(
                mx_registry::acl_grant(theatre, &key, prefix)?,
                &admin,
            )?);
        }
    }
    Ok(toml::to_string(&RightsFile {
        version: VERSION,
        theatre: theatre.to_owned(),
        anchor: vec![hex::encode(&admin.public_key().0)],
        operations,
    })?)
}

/// L'opération de registre sur `entity`, signée par `admin`, en hexadécimal.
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

/// Un lien d'un nœud de l'essai, en boucle locale.
struct Link {
    /// Clé publique du voisin, en hexadécimal.
    neighbor: String,
    listen: u16,
    remote: u16,
}

/// Configuration d'un nœud de l'essai, `[link]` pour un voisin et `[[link]]` pour plusieurs.
/// `cell` est déjà validée et les clés sont en hexadécimal : aucun caractère à échapper.
fn configuration(cell: &str, length: ChainLength, links: &[Link]) -> String {
    let (nodes, machines) = match length.0 {
        2 => ("les deux nœuds", "deux machines"),
        _ => ("tous les nœuds", "plusieurs machines"),
    };
    let header = match links.len() {
        1 => "[link]",
        _ => "[[link]]",
    };
    let links = links
        .iter()
        .map(|link| {
            format!(
                "{header}\nneighbor = \"{}\"\nlisten = \"127.0.0.1:{}\"\nremote = \
                 \"127.0.0.1:{}\"\n",
                link.neighbor, link.listen, link.remote
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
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

# Même clé partagée et même `key_id` sur {nodes}. L'époque ne se copie ni ne se restaure.
[transport.encryption]
mode = "aead_psk"
key_file = "link.key"
key_id = 0
epoch_file = "link.epoch"

# Adresses d'exemple en boucle locale, à remplacer pour {machines}.
{links}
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
