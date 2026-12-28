use std::path::PathBuf;

use mx_core::{CodecError, PublicKey};
use mx_ports::StoreError;

use crate::{Arrival, SchemaVersion};

/// Journal refusé par [`RedbStore::open`](crate::RedbStore::open) : aucun `Store` n'est rendu.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RedbOpenError {
    #[error("journal déjà ouvert")]
    AlreadyOpen,
    /// Sous Unix seulement : le verrou `<journal>.lock` est un dossier, un tube ou un autre objet
    /// qu'un fichier ordinaire. Hors d'Unix, ce cas rend [`Io`](Self::Io).
    #[error("le verrou {path:?} n'est pas un fichier ordinaire")]
    LockNotAFile { path: PathBuf },
    /// [`RedbStore::reset`](crate::RedbStore::reset) seul la rend : le journal s'ouvre.
    #[error("journal sain : rien à remettre à zéro")]
    NotDamaged,
    /// Le fichier est là mais ne contient rien : un journal créé ici n'est jamais vide.
    #[error("le journal est vide (0 octet)")]
    Empty,
    /// `redb` ne reconnaît pas le contenu du fichier.
    #[error("le fichier n'est pas un fichier redb")]
    NotRedb,
    /// Le fichier finit avant ce que `redb` y cherche.
    #[error("le fichier du journal est tronqué")]
    Truncated,
    #[error("accès au fichier impossible : {0}")]
    Io(std::io::ErrorKind),
    #[error("redb : {0}")]
    Redb(#[source] Box<redb::Error>),
    /// Fichier `redb` qui porte des tables sans être un journal de `mx`.
    #[error("le fichier redb n'est pas un journal mx")]
    NotAJournal,
    #[error("métadonnées du journal absentes ou mal formées")]
    Metadata,
    #[error("version de journal inconnue : {found:?}")]
    UnsupportedSchema { found: SchemaVersion },
    /// `found` : octets du théâtre lus dans le fichier.
    #[error("journal d'un autre théâtre : {found:?}")]
    OtherTheatre { found: Vec<u8> },
    #[error("journal d'un autre nœud : {found:?}")]
    OtherNode { found: PublicKey },
    /// La somme ne convient pas à la ligne et à son numéro d'arrivée, ou la ligne est plus
    /// courte que la somme.
    #[error("ligne {arrival:?} abîmée : somme de contrôle fausse")]
    Checksum { arrival: Arrival },
    #[error("ligne {arrival:?} illisible : {source}")]
    Decode {
        arrival: Arrival,
        source: CodecError,
    },
    #[error("ligne {arrival:?} non vérifiée : {source}")]
    Verify {
        arrival: Arrival,
        source: mx_crypto::OpenError,
    },
    #[error("numéros d'arrivée épuisés")]
    ArrivalExhausted,
    #[error("index en mémoire : {0}")]
    Index(#[from] StoreError),
}

impl RedbOpenError {
    /// Vrai pour un journal abîmé, le seul que [`RedbStore::reset`](crate::RedbStore::reset)
    /// peut remettre à zéro : la remise à zéro peut encore échouer sur le disque. Faux quand le
    /// journal n'est pas en cause : sain, déjà ouvert, accès refusé, autre théâtre, autre nœud,
    /// version inconnue, fichier `redb` qui n'est pas un journal, ou verrou qui n'est pas un
    /// fichier ordinaire.
    ///
    /// Un journal dont l'en-tête est détruit ne se distingue pas d'un fichier étranger : les deux
    /// rendent [`NotRedb`](Self::NotRedb), compté ici comme abîmé.
    #[must_use]
    pub fn is_damaged(&self) -> bool {
        match self {
            Self::Empty
            | Self::NotRedb
            | Self::Truncated
            | Self::Metadata
            | Self::Checksum { .. }
            | Self::Decode { .. }
            | Self::Verify { .. }
            | Self::ArrivalExhausted
            | Self::Index(_) => true,
            // Ce journal n'est écrit qu'au format courant : une version ancienne est un dégât.
            Self::Redb(error) => matches!(
                **error,
                redb::Error::Corrupted(_) | redb::Error::UpgradeRequired(_)
            ),
            Self::AlreadyOpen
            | Self::LockNotAFile { .. }
            | Self::NotDamaged
            | Self::Io(_)
            | Self::NotAJournal
            | Self::UnsupportedSchema { .. }
            | Self::OtherTheatre { .. }
            | Self::OtherNode { .. } => false,
        }
    }
}

impl From<redb::Error> for RedbOpenError {
    fn from(error: redb::Error) -> Self {
        match error {
            redb::Error::DatabaseAlreadyOpen => Self::AlreadyOpen,
            // `redb` rapporte ainsi un fichier dont l'en-tête n'est pas le sien.
            redb::Error::Io(io) if io.kind() == std::io::ErrorKind::InvalidData => Self::NotRedb,
            // Une fin de fichier prématurée vient du contenu, pas de l'accès.
            redb::Error::Io(io) if io.kind() == std::io::ErrorKind::UnexpectedEof => {
                Self::Truncated
            }
            redb::Error::Io(io) => Self::Io(io.kind()),
            other => Self::Redb(Box::new(other)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::ErrorKind;

    use super::*;

    /// Une panne d'accès prise pour une troncature ferait dire abîmé un journal sain.
    #[test]
    fn only_a_premature_end_of_file_reads_as_truncated() {
        let of = |kind: ErrorKind| RedbOpenError::from(redb::Error::Io(kind.into()));
        assert!(matches!(
            of(ErrorKind::UnexpectedEof),
            RedbOpenError::Truncated
        ));
        assert!(matches!(
            of(ErrorKind::PermissionDenied),
            RedbOpenError::Io(ErrorKind::PermissionDenied)
        ));
    }
}
