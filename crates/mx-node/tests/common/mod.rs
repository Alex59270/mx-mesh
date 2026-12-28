//! Dossiers temporaires, aléa déterministe et fichiers de droits fabriqués à la main.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::mx_core::{Hlc, Operation, Priority, PublicKey};
use matrix::mx_crypto::{seal, Ed25519Signer};
use matrix::ports::Signer;

pub(crate) const ADMIN: u8 = 0xa0;
pub(crate) const NODE_A: u8 = 0xb0;
pub(crate) const NODE_B: u8 = 0xc0;
/// Graine de la clé partagée du lien.
pub(crate) const PSK: u8 = 0xd0;

/// Dossier neuf et vide.
pub(crate) fn empty_dir() -> PathBuf {
    static DIRS: AtomicUsize = AtomicUsize::new(0);
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "{}-{}",
        std::process::id(),
        DIRS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("dossier");
    dir
}

/// Graine reconnaissable : 32 octets qui se suivent depuis `first`.
pub(crate) fn seed(first: u8) -> [u8; 32] {
    let mut next = first;
    [(); 32].map(|()| {
        let byte = next;
        next = next.wrapping_add(1);
        byte
    })
}

/// Aléa qui rend la graine d'administration, celles des nœuds `a` et `b`, puis la clé partagée.
pub(crate) fn entropy() -> impl FnMut() -> io::Result<[u8; 32]> {
    let mut seeds = [ADMIN, NODE_A, NODE_B, PSK].into_iter();
    move || {
        seeds
            .next()
            .map(seed)
            .ok_or_else(|| io::Error::other("épuisé"))
    }
}

/// Essai à deux nœuds, théâtre `t1` et cellule `c1`.
pub(crate) fn trial() -> PathBuf {
    let dir = empty_dir().join("essai");
    mx_node::create(&dir, "t1", "c1", entropy()).expect("création");
    dir
}

pub(crate) fn signer(first: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed(first))
}

pub(crate) fn key(first: u8) -> PublicKey {
    signer(first).public_key()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// L'opération de registre `content`, signée par `author`, en hexadécimal.
pub(crate) fn signed(
    content: (matrix::mx_core::EntityName, Vec<u8>),
    author: &Ed25519Signer,
) -> String {
    let (entity, payload) = content;
    let op = Operation::new(
        entity,
        Vec::new(),
        Hlc::from_raw(1_000),
        author.public_key(),
        Priority::Flash,
        payload,
    )
    .expect("opération");
    let envelope = seal(&op, author).expect("scellement");
    hex(&envelope.encode())
}

/// Fichier de droits du théâtre `t1`, d'ancre `anchor`, portant `operations`.
pub(crate) fn rights_text(anchor: &[PublicKey], operations: &[String]) -> String {
    let list = |items: Vec<String>| {
        items
            .iter()
            .map(|item| format!("\"{item}\""))
            .collect::<Vec<_>>()
            .join(", ")
    };
    format!(
        "version = 1\ntheatre = \"t1\"\nanchor = [{}]\noperations = [{}]\n",
        list(anchor.iter().map(|key| hex(&key.0)).collect()),
        list(operations.to_vec())
    )
}

/// Un fichier neuf n'est modifiable que par son propriétaire, quel que soit l'`umask`.
pub(crate) fn write(path: &Path, content: impl AsRef<[u8]>) {
    #[cfg(unix)]
    let new = !path.exists();
    std::fs::write(path, content).expect("écriture");
    #[cfg(unix)]
    if new {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).expect("mode");
    }
}

/// Un bloc PEM de libellé `label` : l'option `pem` de `rcgen` n'est pas activée.
pub(crate) fn pem(label: &str, der: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in der.chunks(3) {
        let mut group = [0_u8; 4];
        group[1..=chunk.len()].copy_from_slice(chunk);
        let bits = u32::from_be_bytes(group);
        for index in 0..4 {
            text.push(if index <= chunk.len() {
                let value = (bits >> (18 - 6 * index)) & 63;
                char::from(ALPHABET[usize::try_from(value).expect("6 bits")])
            } else {
                '='
            });
        }
        if text.len() % 64 == 0 {
            text.push('\n');
        }
    }
    format!(
        "-----BEGIN {label}-----\n{}\n-----END {label}-----\n",
        text.trim_end()
    )
}

/// Certificat auto-signé de `tak.test` et sa clé, en PEM.
pub(crate) fn certificate() -> (String, String) {
    let pair = rcgen::generate_simple_self_signed(vec!["tak.test".to_owned()]).expect("certificat");
    (
        pem("CERTIFICATE", pair.cert.der()),
        pem("PRIVATE KEY", &pair.signing_key.serialize_der()),
    )
}
