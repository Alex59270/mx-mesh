//! Types du domaine et leur forme sur le fil : noms d'entité, opérations,
//! horloge logique hybride, classes et priorités, clés publiques, attestations et
//! enveloppe ; encodage et décodage canoniques de l'opération, de l'enveloppe, des
//! formes compressées (avec le trait [`Resolver`]) et des valeurs génériques.
//!
//! L'encodage est un ensemble de fonctions, pas un port. Aucune entrée-sortie.
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

extern crate alloc;

mod compressed;
mod custody;
#[cfg(test)]
mod depth_tests;
mod envelope;
mod equivocation;
mod hlc;
mod operation;
pub mod ordered;
mod prefix;
mod rng;
pub mod sort;
mod value;

pub use compressed::{
    AuthorFingerprint, CompressedBatch, CompressedBatchProof, CompressedOp, CompressedUnit,
    NameRef, ParentPrefix, Resolver, ShortNameId, TryResolver,
};
pub use custody::{CustodyAck, CustodyAckError, MAX_CUSTODY_PREFIXES};
pub use envelope::{proof_path_len, WireEnvelope, MAX_BATCH_OPS};
pub use equivocation::{EquivocationError, EquivocationProof};
pub use hlc::{Hlc, HlcError, Reception, UnixMillis, DEFAULT_MAX_DRIFT_MS};
pub use prefix::{EntityPrefix, EntityPrefixError, MAX_PREFIX_LEN};
pub use rng::splitmix64;
pub use value::{Map, Value, MAX_DEPTH};

use alloc::borrow::ToOwned;
use alloc::string::String;
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::str::FromStr;

/// Longueur maximale du texte complet d'un nom d'entité, `/` compris, en octets.
pub const MAX_NAME_LEN: usize = 40;

/// Nombre maximal de parents d'une opération.
pub const MAX_PARENTS: usize = 3;

/// Nom unique d'une entité, de la forme `/theatre/cell/class/type/id`.
///
/// Exemple : `/t1/c42/state/track/7f3a`.
///
/// Invariant, vérifié à la construction : exactement 5 segments `[a-z0-9_-]{1,64}`, le
/// troisième étant `obs`, `state` ou `order`, et un texte complet de [`MAX_NAME_LEN`]
/// octets au plus, `/` compris. Les champs sont privés pour qu'aucun nom invalide ne puisse
/// exister.
///
/// Se construit par [`str::parse`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct EntityName {
    text: String,
    class: DataClass,
}

impl EntityName {
    /// Forme textuelle du nom, `/` initial compris.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Théâtre : premier segment du nom.
    pub fn theatre(&self) -> &str {
        self.segment(0)
    }

    /// Cellule : deuxième segment du nom.
    pub fn cell(&self) -> &str {
        self.segment(1)
    }

    /// Classe de donnée, lue dans le troisième segment.
    pub fn class(&self) -> DataClass {
        self.class
    }

    fn segment(&self, index: usize) -> &str {
        self.text.split('/').skip(1).nth(index).unwrap_or_default()
    }

    pub(crate) fn relative_segments(&self) -> impl Iterator<Item = &str> {
        self.text.split('/').skip(2)
    }
}

// Ordre écrit à la main : celui du texte seul, dont la classe découle.
impl Ord for EntityName {
    fn cmp(&self, other: &Self) -> Ordering {
        self.text.cmp(&other.text)
    }
}

impl PartialOrd for EntityName {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl FromStr for EntityName {
    type Err = NameError;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let path = name
            .strip_prefix('/')
            .ok_or(NameError::MissingLeadingSlash)?;
        // Compté sans allouer : l'entrée peut être hostile.
        let count = path.split('/').count();
        if count != 5 {
            return Err(NameError::SegmentCount(count));
        }
        let mut parts = path.split('/');
        let segments: [&str; 5] = core::array::from_fn(|_| parts.next().unwrap_or_default());
        for (index, segment) in segments.iter().enumerate() {
            let allowed = |c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-');
            if let Some(character) = segment.chars().find(|&c| !allowed(c)) {
                return Err(NameError::InvalidCharacter { index, character });
            }
            let len = segment.len();
            if !(1..=64).contains(&len) {
                return Err(NameError::SegmentLength { index, len });
            }
        }
        if name.len() > MAX_NAME_LEN {
            return Err(NameError::TooLong { len: name.len() });
        }
        let [_, _, class, _, _] = segments;
        let class = match class {
            "obs" => DataClass::Obs,
            "state" => DataClass::State,
            "order" => DataClass::Order,
            _ => return Err(NameError::UnknownClass),
        };
        Ok(Self {
            text: name.to_owned(),
            class,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    #[error("le nom ne commence pas par `/`")]
    MissingLeadingSlash,
    #[error("{0} segments au lieu de 5")]
    SegmentCount(usize),
    #[error("segment {index} : {len} octets, hors de 1 à 64")]
    SegmentLength {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Longueur du segment, en octets.
        len: usize,
    },
    /// Un segment porte un caractère hors de `[a-z0-9_-]`, majuscules comprises.
    #[error("segment {index} : caractère {character:?} hors de [a-z0-9_-]")]
    InvalidCharacter {
        /// Position du segment, à partir de 0.
        index: usize,
        character: char,
    },
    #[error("classe inconnue : obs, state ou order attendu")]
    UnknownClass,
    #[error("nom de {len} octets, au plus {MAX_NAME_LEN} permis")]
    TooLong {
        /// Longueur du nom entier, `/` compris, en octets.
        len: usize,
    },
}

/// Temps local monotone, en millisecondes, fourni par le pilote du cœur.
///
/// Le cœur ne lit jamais d'horloge : les échéances (réémission, réconciliation)
/// sont calculées à partir de cette valeur, passée en paramètre. Ce n'est pas un HLC et
/// elle ne circule pas sur le fil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Millis(pub u64);

/// Classe de donnée, troisième segment du nom d'entité.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataClass {
    /// Observation : dernière valeur par entité, perte acceptable, hors DAG.
    Obs,
    /// État : CRDT par deltas, DAG causal par entité, jamais perdu, sous garde.
    State,
    /// Se décode ; rejetée à l'ingestion.
    Order,
}

impl DataClass {
    /// Code sur le fil : `0` pour `Obs`, `1` pour `State`, `2` pour `Order`.
    pub const fn code(self) -> u8 {
        match self {
            Self::Obs => 0,
            Self::State => 1,
            Self::Order => 2,
        }
    }
}

impl TryFrom<u8> for DataClass {
    type Error = UnknownCode;

    fn try_from(code: u8) -> Result<Self, Self::Error> {
        match code {
            0 => Ok(Self::Obs),
            1 => Ok(Self::State),
            2 => Ok(Self::Order),
            _ => Err(UnknownCode(code)),
        }
    }
}

/// Code sur le fil qui ne désigne aucune valeur connue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("code sur le fil inconnu : {0}")]
pub struct UnknownCode(pub u8);

/// L'ordre dérivé suit la déclaration : `Routine` < `Immediate` < `Flash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// Trafic courant ; dispose d'une petite réserve de débit.
    Routine,
    /// Passe avant `Routine`.
    Immediate,
    /// Passe avant tout le reste ; promeut ses parents encore en attente.
    Flash,
}

impl Priority {
    /// Code sur le fil : `0` pour `Routine`, `1` pour `Immediate`, `2` pour `Flash`.
    pub const fn code(self) -> u8 {
        match self {
            Self::Routine => 0,
            Self::Immediate => 1,
            Self::Flash => 2,
        }
    }
}

impl TryFrom<u8> for Priority {
    type Error = UnknownCode;

    fn try_from(code: u8) -> Result<Self, Self::Error> {
        match code {
            0 => Ok(Self::Routine),
            1 => Ok(Self::Immediate),
            2 => Ok(Self::Flash),
            _ => Err(UnknownCode(code)),
        }
    }
}

/// Clé publique Ed25519, d'un nœud ou d'administration : auteur d'une opération, signataire
/// local, clés du registre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey(pub [u8; 32]);

/// Voisin : un nœud vu du réseau, désigné par sa clé publique.
///
/// Ne désigne jamais l'auteur d'une opération, qui est une [`PublicKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub [u8; 32]);

/// Identifiant d'opération : SHA-256, séparé par domaine, de l'encodage canonique de
/// l'opération. Toujours recalculé, jamais transporté dans l'opération.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpId(pub [u8; 32]);

/// Signature Ed25519.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Signature(pub [u8; 64]);

/// Opération : unité du journal, signée par son auteur (docs/FORMAT.md §2.3).
///
/// Invariants, tenus par le constructeur et par le décodage : version 1, classe lue dans le
/// nom, parents en octets strictement croissants, au plus [`MAX_PARENTS`] parents, aucun
/// parent pour une `obs`. Les champs sont privés pour qu'aucune opération invalide ne puisse
/// exister.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    id: EntityName,
    parents: Vec<OpId>,
    hlc: Hlc,
    author: PublicKey,
    priority: Priority,
    payload: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum OperationError {
    #[error("une obs ne cite pas de parent")]
    ObservationWithParents,
    #[error("{0} parents, au plus {MAX_PARENTS} permis")]
    TooManyParents(usize),
}

/// Ce qui prouve qu'une opération vient de son auteur.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Attestation {
    Unit(Signature),
    /// Preuve d'inclusion dans un lot et signature de la racine du lot.
    BatchProof {
        /// Position de la feuille dans le lot, à partir de 0.
        position: u32,
        batch_size: u32,
        /// Hachages frères qui permettent de recalculer la racine.
        siblings: Vec<[u8; 32]>,
        root_signature: Signature,
    },
}

/// Unité sur le fil qui porte une opération ou un lot avec son attestation, sous trois
/// formes canoniques (0, 1 et 2). Rien n'y est vérifié : `mx-crypto` en tire des
/// [`VerifiedOp`].
///
/// Les champs étant publics, une enveloppe construite à la main n'est pas validée,
/// contrairement à [`Envelope::decode`]. Pour les formes compressées (3, 4 et 5), voir
/// [`CompressedUnit`], [`CompressedBatch`] et [`CompressedBatchProof`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Envelope {
    /// Signature unitaire (forme 0).
    Unit { op: Operation, signature: Signature },
    /// Lot entier (forme 1) : aucune preuve ne circule.
    Batch {
        ops: Vec<Operation>,
        root_signature: Signature,
    },
    /// Lot avec preuve (forme 2) : une opération voyage seule.
    BatchProof {
        op: Operation,
        /// Position de la feuille dans le lot, à partir de 0.
        position: u32,
        batch_size: u32,
        /// Hachages frères qui permettent de recalculer la racine.
        siblings: Vec<[u8; 32]>,
        root_signature: Signature,
    },
}

/// Opération accompagnée de son identifiant calculé et de son attestation.
///
/// Seul ce type entre dans le `Store`. L'attestation d'une opération reçue est vérifiée avant ;
/// une écriture locale est signée par le nœud, sans revérification ; un journal persistant relu
/// peut se fier à son fichier. Les champs sont privés : le seul constructeur est
/// [`VerifiedOp::assume_verified`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedOp {
    id: OpId,
    op: Operation,
    attestation: Attestation,
}

impl VerifiedOp {
    /// Construit une opération vérifiée **sans rien vérifier**.
    ///
    /// L'appelant s'engage sur deux points : `id` est l'identifiant calculé de `op`,
    /// et `attestation` a été vérifiée pour cet identifiant et pour l'auteur de
    /// `op`, ou vient d'être produite par le signataire de cet auteur. Réservé à `mx-crypto`, au
    /// code de test et à `mx-store-redb`, qui relit son journal : hors de la cellule `_mx`, il
    /// n'y revérifie pas la signature et se fie au fichier.
    pub fn assume_verified(id: OpId, op: Operation, attestation: Attestation) -> Self {
        Self {
            id,
            op,
            attestation,
        }
    }

    pub fn id(&self) -> OpId {
        self.id
    }

    pub fn op(&self) -> &Operation {
        &self.op
    }

    /// L'attestation, conservée pour pouvoir relayer l'opération.
    pub fn attestation(&self) -> &Attestation {
        &self.attestation
    }

    /// L'enveloppe qui relaie l'opération seule, sans nouvelle signature : forme 0 pour une
    /// attestation unitaire, forme 2 pour une preuve de lot.
    #[must_use]
    pub fn to_envelope(&self) -> Envelope {
        let op = self.op.clone();
        match &self.attestation {
            Attestation::Unit(signature) => Envelope::Unit {
                op,
                signature: *signature,
            },
            Attestation::BatchProof {
                position,
                batch_size,
                siblings,
                root_signature,
            } => Envelope::BatchProof {
                op,
                position: *position,
                batch_size: *batch_size,
                siblings: siblings.clone(),
                root_signature: *root_signature,
            },
        }
    }
}

/// Métadonnées d'une opération, sans son contenu : ce dont l'ordonnanceur et la garde ont
/// besoin pour décider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpMeta {
    pub id: OpId,
    pub entity: EntityName,
    pub class: DataClass,
    pub priority: Priority,
    pub hlc: Hlc,
    pub author: PublicKey,
    /// Taille en octets de l'enveloppe entière : opération et attestation.
    pub encoded_len: usize,
}

/// Échec d'encodage, de décodage ou de validation de forme sur le fil.
///
/// Couvre le décodage des formes canoniques et compressées, l'encodage de [`Value::encode`]
/// ainsi que la construction de [`CompressedBatch::new`] et [`CompressedBatchProof::new`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CodecError {
    /// Octets mal formés : CBOR illisible, structure inattendue ([`Operation`], [`Envelope`],
    /// formes compressées ou [`Value`]), ou champ de longueur fixe invalide.
    #[error("octets mal formés")]
    Malformed,
    /// CBOR lisible mais pas sous la forme canonique : rejeté.
    #[error("forme non canonique")]
    NonCanonical,
    #[error("version inconnue : {0}")]
    UnsupportedVersion(u64),
    #[error("forme d'enveloppe non prise en charge : {0}")]
    UnsupportedForm(u64),
    #[error("lot de {0} opérations, hors de 1 à {MAX_BATCH_OPS}")]
    BatchSize(usize),
    #[error("preuve incohérente : position {position}, lot de {batch_size}, {siblings} frères")]
    ProofShape {
        position: u64,
        batch_size: u64,
        siblings: usize,
    },
    #[error("profondeur supérieure à la borne")]
    TooDeep,
    #[error("nom d'entité refusé : {0}")]
    Name(#[from] NameError),
    /// La classe de l'opération n'est pas celle que porte son nom.
    #[error("classe {field:?} dans le champ, {name:?} dans le nom")]
    ClassMismatch {
        /// Classe lue dans le champ de l'opération.
        field: DataClass,
        /// Classe déduite du nom.
        name: DataClass,
    },
    #[error("code de classe inconnu : {0}")]
    UnknownClassCode(u64),
    #[error("code de priorité inconnu : {0}")]
    UnknownPriorityCode(u64),
    #[error("parents non strictement croissants")]
    UnsortedParents,
    #[error("une obs ne cite pas de parent")]
    ObservationWithParents,
    #[error("{0} parents, au plus {MAX_PARENTS} permis")]
    TooManyParents(usize),
}
