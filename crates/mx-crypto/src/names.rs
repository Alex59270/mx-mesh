use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{EntityName, ShortNameId};

use crate::compressed::name_short_id;

/// Ce que [`NameDictionary::learn`] a fait d'un nom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Learned {
    New,
    Known,
    /// Un autre nom porte le même identifiant court : l'entrée ne résout plus rien et le
    /// nom complet est exigé.
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Slot {
    Name(EntityName),
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    slot: Slot,
    active: bool,
    stamp: u64,
}

/// Dictionnaire identifiant court de nom → nom complet, propre à un nœud, à capacité bornée.
///
/// Un nom n'y entre que par [`learn`](Self::learn), que l'appelant n'invoque que pour un nom
/// reçu, relayé ou écrit par ce nœud. Quand la capacité est atteinte, l'entrée évincée est la
/// plus ancienne des entrées inactives, à défaut la plus ancienne des actives ; l'ancienneté
/// est celle du dernier [`learn`](Self::learn). Une entrée en conflit compte dans la
/// capacité et peut être évincée comme les autres.
#[derive(Debug, Clone)]
pub struct NameDictionary {
    capacity: NonZeroUsize,
    entries: BTreeMap<ShortNameId, Entry>,
    clock: u64,
}

impl NameDictionary {
    #[must_use]
    pub fn new(capacity: NonZeroUsize) -> Self {
        Self {
            capacity,
            entries: BTreeMap::new(),
            clock: 0,
        }
    }

    #[must_use]
    pub fn capacity(&self) -> NonZeroUsize {
        self.capacity
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Retient `name` comme actif et le plus récent, en évinçant une entrée si le dictionnaire
    /// est plein.
    pub fn learn(&mut self, name: &EntityName) -> Learned {
        self.learn_under(name_short_id(name), name)
    }

    fn learn_under(&mut self, short: ShortNameId, name: &EntityName) -> Learned {
        self.clock = self.clock.saturating_add(1);
        let stamp = self.clock;
        if let Some(entry) = self.entries.get_mut(&short) {
            entry.active = true;
            entry.stamp = stamp;
            return match &entry.slot {
                Slot::Name(known) if known == name => Learned::Known,
                Slot::Name(_) | Slot::Conflict => {
                    entry.slot = Slot::Conflict;
                    Learned::Conflict
                }
            };
        }
        if self.entries.len() >= self.capacity.get() {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| (entry.active, entry.stamp))
                .map(|(short, _)| *short);
            if let Some(victim) = victim {
                self.entries.remove(&victim);
            }
        }
        self.entries.insert(
            short,
            Entry {
                slot: Slot::Name(name.clone()),
                active: true,
                stamp,
            },
        );
        Learned::New
    }

    /// Marque inactive l'entrée indexée par [`name_short_id`]`(name)` (y compris si cette
    /// entrée est en conflit) : elle sera évincée avant toute entrée active. Sans effet si
    /// l'entrée est absente.
    pub fn deactivate(&mut self, name: &EntityName) {
        if let Some(entry) = self.entries.get_mut(&name_short_id(name)) {
            entry.active = false;
        }
    }

    /// Le nom connu de `short`, ou aucun : identifiant inconnu, nom évincé ou conflit.
    #[must_use]
    pub fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        match self.entries.get(&short) {
            Some(Entry {
                slot: Slot::Name(name),
                ..
            }) => vec![name.clone()],
            Some(Entry {
                slot: Slot::Conflict,
                ..
            })
            | None => Vec::new(),
        }
    }

    /// Vrai si deux noms ont été vus pour `short` : l'émetteur doit alors envoyer le nom
    /// complet.
    #[must_use]
    pub fn requires_full_name(&self, short: ShortNameId) -> bool {
        matches!(
            self.entries.get(&short),
            Some(Entry {
                slot: Slot::Conflict,
                ..
            })
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> EntityName {
        text.parse().expect("nom")
    }

    #[test]
    fn two_names_under_one_short_id_are_a_conflict_that_requires_the_full_name() {
        let (first, second) = (name("/t1/c42/state/track/1"), name("/t1/c42/state/track/2"));
        let short = ShortNameId([9; 8]);
        let mut dictionary = NameDictionary::new(NonZeroUsize::new(4).expect("non nul"));
        assert_eq!(dictionary.learn_under(short, &first), Learned::New);
        assert_eq!(dictionary.name_candidates(short), vec![first.clone()]);
        assert!(!dictionary.requires_full_name(short));

        assert_eq!(dictionary.learn_under(short, &second), Learned::Conflict);
        assert!(dictionary.name_candidates(short).is_empty());
        assert!(dictionary.requires_full_name(short));

        assert_eq!(dictionary.learn_under(short, &first), Learned::Conflict);
        assert_eq!(dictionary.learn_under(short, &second), Learned::Conflict);
        assert!(dictionary.requires_full_name(short));
        assert_eq!(dictionary.len(), 1);
    }

    #[test]
    fn a_conflict_counts_in_the_capacity_and_can_be_evicted() {
        let mut dictionary = NameDictionary::new(NonZeroUsize::MIN);
        let short = ShortNameId([9; 8]);
        dictionary.learn_under(short, &name("/t1/c42/state/track/1"));
        dictionary.learn_under(short, &name("/t1/c42/state/track/2"));
        assert_eq!(dictionary.len(), 1);
        dictionary.learn(&name("/t1/c42/state/track/3"));
        assert_eq!(dictionary.len(), 1);
        assert!(!dictionary.requires_full_name(short));
    }
}
