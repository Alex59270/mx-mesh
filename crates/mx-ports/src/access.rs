use alloc::collections::{BTreeMap, BTreeSet};

use mx_core::{DataClass, EntityName, EntityPrefix, Hlc, PublicKey};

pub(crate) const RESERVED_CELL: &str = "_mx";

/// Politique d'accès en écriture : décide si `author` peut écrire `entity` à l'horloge `hlc`.
///
/// Port d'écriture seule : il ne s'applique ni à la garde (un gardien n'a pas besoin de droit
/// d'écriture pour émettre un accusé) ni au relais ni à la lecture. Une entité de cellule
/// `_mx` ou de classe `order` n'est jamais autorisée par les politiques fournies ici.
pub trait AccessPolicy {
    /// Vrai si `author` peut écrire `entity` à l'horloge `hlc`.
    ///
    /// `hlc` sert aux politiques à horizon comme les règles propagées dans `_mx` ; une
    /// entité de cellule `_mx` ou de classe `order` rend toujours `false`.
    #[must_use]
    fn can_write(&self, author: &PublicKey, entity: &EntityName, hlc: Hlc) -> bool;
}

/// Politique ouverte pour les tests et les réseaux de confiance : autorise toute écriture
/// hors `_mx` et hors classe `order`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AllowAll;

impl AccessPolicy for AllowAll {
    fn can_write(&self, _author: &PublicKey, entity: &EntityName, _hlc: Hlc) -> bool {
        entity.cell() != RESERVED_CELL && entity.class() != DataClass::Order
    }
}

/// Politique statique locale : règles `(PublicKey, EntityPrefix)` et refus par défaut.
///
/// Sans règle, aucune écriture n'est autorisée. Une règle autorise son auteur sous les
/// préfixes qui le concernent ; `hlc` est ignoré.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StaticAccessPolicy {
    rules: BTreeMap<PublicKey, BTreeSet<EntityPrefix>>,
}

impl StaticAccessPolicy {
    /// Politique sans règle, qui refuse toute écriture.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Politique construite depuis `rules` ; sans règle, elle refuse toute écriture.
    #[must_use]
    pub fn from_rules(rules: impl IntoIterator<Item = (PublicKey, EntityPrefix)>) -> Self {
        let mut policy = Self::default();
        for (author, prefix) in rules {
            policy.allow(author, prefix);
        }
        policy
    }

    /// Accorde à `author` le droit d'écrire sous `prefix`. Sans effet si le couple est déjà
    /// présent.
    pub fn allow(&mut self, author: PublicKey, prefix: EntityPrefix) {
        self.rules.entry(author).or_default().insert(prefix);
    }
}

impl AccessPolicy for StaticAccessPolicy {
    fn can_write(&self, author: &PublicKey, entity: &EntityName, _hlc: Hlc) -> bool {
        self.rules
            .get(author)
            .is_some_and(|prefixes| prefixes.iter().any(|prefix| prefix.matches(entity)))
    }
}
