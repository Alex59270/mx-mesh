//! Types du domaine et leur forme sur le fil (D-017) : noms d'entité, opérations,
//! horloge logique hybride, classes et priorités ; encodage et décodage canoniques de
//! l'opération, de l'enveloppe et des valeurs génériques (D-004, D-019, D-021).
//!
//! Remplace `mx-model` et `mx-codec-cbor`. L'encodage est un ensemble de fonctions, pas un
//! port. Dépendances externes admises : `minicbor` et `thiserror`, rien d'autre. Aucune
//! entrée-sortie (voir `docs/ARCHITECTURE.md`).
//!
//! Statut : **déclarations seulement**. La validation (grammaire des noms, D-015), l'HLC
//! (D-008, D-022), l'`Envelope`, `UnixMillis`, les codes sur le fil (D-023) et le codec
//! canonique arrivent avec les issues de la tranche 1.
#![forbid(unsafe_code)]

/// Nom unique d'une entité, de la forme `/theatre/cell/class/type/id` (D-015).
///
/// Exemple : `/t1/c42/state/track/7f3a`.
///
/// Invariant, vérifié à la construction (tranche 1) : exactement 5 segments
/// `[a-z0-9_-]{1,64}`, le troisième étant `obs`, `state` ou `order`. Le champ est privé pour
/// qu'aucun nom invalide ne puisse exister.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EntityName(String);

impl EntityName {
    /// Forme textuelle du nom, `/` initial compris.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Horodatage logique hybride sur 64 bits : 48 bits de millisecondes Unix, puis 16 bits de
/// compteur (D-008).
///
/// L'ordre total des opérations départage les égalités d'HLC par `author`, puis par `OpId`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hlc(u64);

impl Hlc {
    /// Construit un HLC à partir de sa représentation brute sur le fil.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Représentation brute sur le fil.
    pub const fn to_raw(self) -> u64 {
        self.0
    }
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
    /// Contenu propre à la classe, lui-même en CBOR déterministe.
    pub payload: Vec<u8>,
}

/// Opération accompagnée de la signature de son auteur.
///
/// Les trois formes de signature (unitaire, lot entier, lot avec preuve, D-018) et
/// l'`Envelope` (D-019) seront définies à la tranche 1.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedOp {
    /// L'opération signée.
    pub op: Operation,
    /// Signature Ed25519 de l'auteur.
    pub signature: Signature,
}

/// Opération dont la signature a été vérifiée et dont l'identifiant a été calculé.
///
/// Seul ce type entre dans le `Store` : rien n'est stocké ni relayé sans vérification.
/// Invariant : construit uniquement par la vérification de `mx-crypto`, via
/// `VerifiedOp::assume_verified` (D-025, tranche 1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedOp {
    /// Identifiant calculé de l'opération.
    pub id: OpId,
    /// L'opération et sa signature.
    pub signed: SignedOp,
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
    /// Taille encodée, signature comprise, en octets.
    pub encoded_len: usize,
}

/// Échec de décodage (déplacé depuis `mx-ports`, D-017).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum CodecError {
    /// Les octets ne forment pas une opération.
    Malformed,
    /// Opération valide mais pas sous sa forme canonique : rejetée (D-004).
    NonCanonical,
    /// Version de format inconnue.
    UnsupportedVersion(u8),
}
