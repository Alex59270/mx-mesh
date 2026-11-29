//! Types du domaine et leur forme sur le fil (D-017) : noms d'entité, opérations,
//! horloge logique hybride, classes et priorités, clés publiques, attestations et
//! enveloppe ; encodage et décodage canoniques de l'opération, de l'enveloppe et des
//! valeurs génériques (D-004, D-019, D-021).
//!
//! Remplace `mx-model` et `mx-codec-cbor`. L'encodage est un ensemble de fonctions, pas un
//! port. Dépendances externes admises : `minicbor` et `thiserror`, rien d'autre. Aucune
//! entrée-sortie (voir `docs/ARCHITECTURE.md`).
//!
//! Statut : validation des noms d'entité (D-015), codes sur le fil (D-023), HLC (D-008,
//! D-022, D-042), forme canonique des valeurs génériques (D-021, D-050) et codec de
//! l'opération (D-038) en place ; le codec de l'enveloppe arrive avec les issues de la
//! tranche 1.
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

mod hlc;
mod operation;
mod value;

pub use hlc::{Hlc, HlcError, UnixMillis, DEFAULT_MAX_DRIFT_MS};
pub use value::{Map, Value, MAX_DEPTH};

use std::cmp::Ordering;
use std::str::FromStr;

/// Nom unique d'une entité, de la forme `/theatre/cell/class/type/id` (D-015).
///
/// Exemple : `/t1/c42/state/track/7f3a`.
///
/// Invariant, vérifié à la construction : exactement 5 segments `[a-z0-9_-]{1,64}`, le
/// troisième étant `obs`, `state` ou `order`. Les champs sont privés pour qu'aucun nom
/// invalide ne puisse exister.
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
        let segments: [&str; 5] = std::array::from_fn(|_| parts.next().unwrap_or_default());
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

/// Raison du refus d'un nom d'entité (D-015).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum NameError {
    /// Le nom ne commence pas par `/`.
    #[error("le nom ne commence pas par `/`")]
    MissingLeadingSlash,
    /// Le nom n'a pas cinq segments ; porte le nombre trouvé.
    #[error("{0} segments au lieu de 5")]
    SegmentCount(usize),
    /// Un segment est vide ou dépasse 64 caractères.
    #[error("segment {index} : {len} octets, hors de 1 à 64")]
    SegmentLength {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Longueur du segment en octets.
        len: usize,
    },
    /// Un segment porte un caractère hors de `[a-z0-9_-]`, majuscules comprises.
    #[error("segment {index} : caractère {character:?} hors de [a-z0-9_-]")]
    InvalidCharacter {
        /// Position du segment, à partir de 0.
        index: usize,
        /// Premier caractère refusé.
        character: char,
    },
    /// Le troisième segment n'est ni `obs`, ni `state`, ni `order`.
    #[error("classe inconnue : obs, state ou order attendu")]
    UnknownClass,
}

/// Temps local monotone, en millisecondes, fourni par le pilote du cœur.
///
/// Le cœur ne lit jamais d'horloge (D-002) : les échéances (réémission, réconciliation)
/// sont calculées à partir de cette valeur, passée en paramètre. Ce n'est pas un HLC et
/// elle ne circule pas sur le fil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Millis(pub u64);

/// Classe de donnée, troisième segment du nom d'entité (D-010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DataClass {
    /// Observation : dernière valeur par entité, perte acceptable, hors DAG (D-007).
    Obs,
    /// État : CRDT par deltas, DAG causal par entité, jamais perdu, sous garde.
    State,
    /// Réservée. Rejetée à l'ingestion : ni stockée, ni relayée (D-011).
    Order,
}

impl DataClass {
    /// Code sur le fil (D-023).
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

/// Code sur le fil qui ne désigne aucune valeur connue (D-023).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("code sur le fil inconnu : {0}")]
pub struct UnknownCode(pub u8);

/// Priorité de transmission.
///
/// L'ordre dérivé suit la déclaration : `Routine` < `Immediate` < `Flash`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// Trafic courant ; dispose d'une petite réserve de débit (D-013).
    Routine,
    /// Passe avant `Routine`.
    Immediate,
    /// Passe avant tout le reste ; promeut ses parents encore en attente (D-013).
    Flash,
}

impl Priority {
    /// Code sur le fil (D-023).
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
/// local, clés du registre (D-036).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey(pub [u8; 32]);

/// Voisin : un nœud vu du réseau, désigné par sa clé publique (D-036).
///
/// Ne désigne jamais l'auteur d'une opération, qui est une [`PublicKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub [u8; 32]);

/// Identifiant d'opération : BLAKE3, séparé par domaine, de l'encodage canonique de
/// l'opération (D-005). Toujours recalculé, jamais transporté dans l'opération.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OpId(pub [u8; 32]);

/// Signature Ed25519.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Signature(pub [u8; 64]);

/// Opération : unité du journal, signée par son auteur (docs/ARCHITECTURE.md §3.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    /// Version du format ; 1 au départ.
    pub version: u8,
    /// Entité visée (D-005).
    pub id: EntityName,
    /// Têtes connues de la même entité au moment de l'écriture (D-006) ; vide pour `obs`
    /// (D-007).
    pub parents: Vec<OpId>,
    /// Horodatage logique hybride de l'écriture.
    pub hlc: Hlc,
    /// Clé publique de l'auteur.
    pub author: PublicKey,
    /// Classe de donnée ; égale au segment `class` de `id`.
    pub class: DataClass,
    /// Priorité de transmission.
    pub priority: Priority,
    /// Contenu propre à la classe. Opaque pour une `obs` écrite par l'hôte ; sous forme
    /// canonique pour les contenus définis par mx (D-004, D-021).
    pub payload: Vec<u8>,
}

/// Ce qui prouve qu'une opération vient de son auteur (D-018, D-041).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Attestation {
    /// Signature unitaire de l'opération.
    Unit(Signature),
    /// Preuve d'inclusion dans un lot et signature de la racine du lot (D-020).
    BatchProof {
        /// Position de la feuille dans le lot, à partir de 0.
        position: u32,
        /// Nombre d'opérations du lot (`N`).
        batch_size: u32,
        /// Hachages frères qui permettent de recalculer la racine.
        siblings: Vec<[u8; 32]>,
        /// Signature de la racine du lot.
        root_signature: Signature,
    },
}

/// Unité sur le fil qui porte une opération ou un lot avec son attestation, sous trois
/// formes (D-018, D-019, D-040). Rien n'y est vérifié : `mx-crypto` en tire des
/// [`VerifiedOp`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Envelope {
    /// Signature unitaire (forme 0).
    Unit {
        /// L'opération.
        op: Operation,
        /// Signature de l'opération.
        signature: Signature,
    },
    /// Lot entier (forme 1) : aucune preuve ne circule.
    Batch {
        /// Les opérations du lot, dans l'ordre des feuilles.
        ops: Vec<Operation>,
        /// Signature de la racine du lot.
        root_signature: Signature,
    },
    /// Lot avec preuve (forme 2) : une opération voyage seule.
    BatchProof {
        /// L'opération.
        op: Operation,
        /// Position de la feuille dans le lot, à partir de 0.
        position: u32,
        /// Nombre d'opérations du lot (`N`).
        batch_size: u32,
        /// Hachages frères qui permettent de recalculer la racine.
        siblings: Vec<[u8; 32]>,
        /// Signature de la racine du lot.
        root_signature: Signature,
    },
}

/// Opération dont l'attestation a été vérifiée et dont l'identifiant a été calculé.
///
/// Seul ce type entre dans le `Store` : rien n'est stocké ni relayé sans vérification. Les
/// champs sont privés : le seul constructeur est [`VerifiedOp::assume_verified`] (D-025).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedOp {
    id: OpId,
    op: Operation,
    attestation: Attestation,
}

impl VerifiedOp {
    /// Construit une opération vérifiée **sans rien vérifier**.
    ///
    /// L'appelant s'engage sur deux points : `id` est l'identifiant calculé de `op`
    /// (D-005), et `attestation` a été vérifiée pour cet identifiant et pour l'auteur de
    /// `op`. Réservé à `mx-crypto` et au code de test (D-025).
    pub fn assume_verified(id: OpId, op: Operation, attestation: Attestation) -> Self {
        Self {
            id,
            op,
            attestation,
        }
    }

    /// Identifiant calculé de l'opération.
    pub fn id(&self) -> OpId {
        self.id
    }

    /// L'opération.
    pub fn op(&self) -> &Operation {
        &self.op
    }

    /// L'attestation vérifiée, conservée pour pouvoir relayer l'opération (D-018).
    pub fn attestation(&self) -> &Attestation {
        &self.attestation
    }
}

/// Métadonnées d'une opération, sans son contenu : ce dont l'ordonnanceur et la garde ont
/// besoin pour décider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpMeta {
    /// Identifiant de l'opération.
    pub id: OpId,
    /// Entité visée.
    pub entity: EntityName,
    /// Classe de donnée.
    pub class: DataClass,
    /// Priorité de transmission.
    pub priority: Priority,
    /// Horodatage logique hybride.
    pub hlc: Hlc,
    /// Auteur.
    pub author: PublicKey,
    /// Taille en octets de l'enveloppe entière : opération et attestation (D-045).
    pub encoded_len: usize,
}

/// Échec de décodage (déplacé depuis `mx-ports`, D-017).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum CodecError {
    /// Les octets ne forment pas une opération, ou pas une valeur générique.
    #[error("octets mal formés")]
    Malformed,
    /// CBOR lisible mais pas sous la forme canonique : rejeté (D-004, D-021).
    #[error("forme non canonique")]
    NonCanonical,
    /// Version de format inconnue.
    #[error("version inconnue : {0}")]
    UnsupportedVersion(u64),
    /// Valeur générique de profondeur supérieure à [`MAX_DEPTH`] (D-050).
    #[error("profondeur supérieure à {MAX_DEPTH}")]
    TooDeep,
    /// Le champ `id` n'est pas un nom d'entité.
    #[error("nom d'entité refusé : {0}")]
    Name(#[from] NameError),
    /// La classe de l'opération n'est pas celle que porte son nom.
    #[error("classe {field:?} dans le champ, {name:?} dans le nom")]
    ClassMismatch {
        /// Classe du champ `class`.
        field: DataClass,
        /// Classe du segment de classe du nom.
        name: DataClass,
    },
    /// Code de classe inconnu.
    #[error("code de classe inconnu : {0}")]
    UnknownClassCode(u64),
    /// Code de priorité inconnu.
    #[error("code de priorité inconnu : {0}")]
    UnknownPriorityCode(u64),
    /// Les parents ne sont pas en octets strictement croissants.
    #[error("parents non strictement croissants")]
    UnsortedParents,
    /// Une `obs` cite des parents.
    #[error("une obs ne cite pas de parent")]
    ObservationWithParents,
}
