use mx_core::{EntityName, NameError};
use sha2::{Digest, Sha256};

use crate::content::text;
use crate::{Field, FieldError};

/// Octets de SHA-256(UID) gardés dans le nom : 120 bits, soit 24 caractères de base32.
const ID_BYTES: usize = 15;

/// Longueur maximale d'un UID CoT, en octets UTF-8.
const MAX_UID_LEN: usize = 64;

/// Cellule des opérations de registre, où l'hôte n'écrit pas.
const RESERVED_CELL: &str = "_mx";

/// Théâtre et cellule refusés par [`EntityArea::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AreaError {
    #[error("cellule `_mx` réservée au registre")]
    ReservedCell,
    #[error(transparent)]
    Name(#[from] NameError),
}

/// UID d'un événement CoT : 1 à 64 octets UTF-8, sans autre restriction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uid(String);

impl Uid {
    /// # Errors
    ///
    /// [`FieldError::TextLength`] si `uid` est vide ou dépasse 64 octets.
    pub fn new(uid: &str) -> Result<Self, FieldError> {
        text(Field::Uid, uid, MAX_UID_LEN).map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Théâtre et cellule sous lesquels l'adaptateur nomme ses entités,
/// `/theatre/cell/obs/cot/{id}`.
///
/// Le nom fait 40 octets au plus : théâtre et cellule en ont au plus 5 à eux deux.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntityArea {
    prefix: String,
}

impl EntityArea {
    /// # Errors
    ///
    /// [`AreaError::ReservedCell`] pour la cellule `_mx` ; sinon [`AreaError::Name`] avec la
    /// [`NameError`] du nom qu'ils donneraient : segment vide ou hors de `[a-z0-9_-]`, `/` dans
    /// un segment, ou nom de plus de 40 octets.
    pub fn new(theatre: &str, cell: &str) -> Result<Self, AreaError> {
        if cell == RESERVED_CELL {
            return Err(AreaError::ReservedCell);
        }
        let area = Self {
            prefix: format!("/{theatre}/{cell}/obs/cot/"),
        };
        area.named(&base32(&[0; ID_BYTES]))?;
        Ok(area)
    }

    /// Nom de l'entité de `uid` : la base32 (RFC 4648, minuscule, sans bourrage) des 15
    /// premiers octets de SHA-256(UID). Deux UID différents peuvent partager un nom : le
    /// contenu de l'observation garde l'UID pour le voir.
    ///
    /// # Errors
    ///
    /// Aucune en pratique : [`EntityArea::new`] a validé un nom de même longueur, dont
    /// l'identifiant a le même alphabet.
    pub fn entity(&self, uid: &Uid) -> Result<EntityName, NameError> {
        let digest = Sha256::digest(uid.as_str().as_bytes());
        let mut head = [0; ID_BYTES];
        for (to, from) in head.iter_mut().zip(digest) {
            *to = from;
        }
        self.named(&base32(&head))
    }

    fn named(&self, id: &str) -> Result<EntityName, NameError> {
        format!("{}{id}", self.prefix).parse()
    }
}

/// Base32 minuscule de la RFC 4648 pour une entrée dont la longueur est un multiple de 5 :
/// aucun bourrage n'est alors nécessaire.
fn base32(bytes: &[u8; ID_BYTES]) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    bytes
        .chunks(5)
        .flat_map(|chunk| {
            let group = chunk
                .iter()
                .fold(0_u64, |group, &byte| (group << 8) | u64::from(byte));
            [35, 30, 25, 20, 15, 10, 5, 0]
                .into_iter()
                .filter_map(move |shift| {
                    let index = usize::try_from((group >> shift) & 31).ok()?;
                    ALPHABET.get(index).copied().map(char::from)
                })
        })
        .collect()
}
