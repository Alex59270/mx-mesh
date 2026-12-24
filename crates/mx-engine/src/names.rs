use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroUsize;

use mx_core::{EntityName, Millis, ShortNameId, UnixMillis};
use mx_crypto::name_short_id;

use crate::clock_guard::shifted;
use crate::emission::ShortNameUse;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Slot {
    Name(EntityName),
    Conflict,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    slot: Slot,
    active_until: Option<UnixMillis>,
    stamp: u64,
}

/// Dictionnaire borné des noms d'entités d'un nœud, unifiant résolution des identifiants
/// courts, détection de conflit et suivi d'inactivité.
///
/// Quand la capacité est atteinte, l'entrée évincée est la plus ancienne des entrées inactives,
/// à défaut la plus ancienne des actives ; l'ancienneté est celle du dernier apprentissage.
#[derive(Debug)]
pub(crate) struct NameTable {
    capacity: NonZeroUsize,
    inactivity: Millis,
    entries: BTreeMap<ShortNameId, Entry>,
    clock: u64,
    deactivated: u64,
}

impl NameTable {
    #[must_use]
    pub(crate) fn new(capacity: NonZeroUsize, inactivity: Millis) -> Self {
        Self {
            capacity,
            inactivity,
            entries: BTreeMap::new(),
            clock: 0,
            deactivated: 0,
        }
    }

    /// Retient `name` comme actif jusqu'à `now + inactivity` et le plus récent, en évinçant une
    /// entrée si la table est pleine.
    pub(crate) fn learn(&mut self, name: &EntityName, now: UnixMillis) {
        self.learn_under(name_short_id(name), name, now);
    }

    fn learn_under(&mut self, short: ShortNameId, name: &EntityName, now: UnixMillis) {
        self.clock = self.clock.saturating_add(1);
        let stamp = self.clock;
        let due = UnixMillis(now.0.saturating_add(self.inactivity.0));
        if let Some(entry) = self.entries.get_mut(&short) {
            entry.active_until = Some(due);
            entry.stamp = stamp;
            if !matches!(&entry.slot, Slot::Name(known) if known == name) {
                entry.slot = Slot::Conflict;
            }
            return;
        }
        if self.entries.len() >= self.capacity.get() {
            let victim = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| (entry.active_until.is_some(), entry.stamp))
                .map(|(short, _)| *short);
            if let Some(victim) = victim {
                self.entries.remove(&victim);
            }
        }
        self.entries.insert(
            short,
            Entry {
                slot: Slot::Name(name.clone()),
                active_until: Some(due),
                stamp,
            },
        );
    }

    /// Déplace de `shift` l'échéance d'inactivité de chaque entrée active.
    pub(crate) fn shift(&mut self, shift: i128) {
        for entry in self.entries.values_mut() {
            entry.active_until = entry.active_until.map(|due| shifted(due, shift));
        }
    }

    /// Marque inactives les entrées actives dont l'échéance d'inactivité est atteinte à `now`.
    pub(crate) fn deactivate_due(&mut self, now: UnixMillis) {
        for entry in self.entries.values_mut() {
            if entry.active_until.is_some_and(|due| due <= now) {
                entry.active_until = None;
                self.deactivated = self.deactivated.saturating_add(1);
            }
        }
    }

    #[must_use]
    pub(crate) fn deactivated(&self) -> u64 {
        self.deactivated
    }

    /// Le nom connu de `short`, ou aucun : identifiant inconnu, nom évincé ou conflit.
    #[must_use]
    pub(crate) fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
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

    /// Si l'identifiant court de `entity` peut l'annoncer : résolu en ce nom précisément ou libre ;
    /// pris par un autre nom ou en conflit, il faut envoyer le nom complet.
    #[must_use]
    pub(crate) fn short_name_use(&self, entity: &EntityName) -> ShortNameUse {
        match self.entries.get(&name_short_id(entity)) {
            None => ShortNameUse::Usable,
            Some(Entry {
                slot: Slot::Name(known),
                ..
            }) if known == entity => ShortNameUse::Usable,
            Some(_) => ShortNameUse::Unusable,
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::format;
    use core::num::NonZeroUsize;

    use mx_core::{EntityName, Millis, ShortNameId, UnixMillis};
    use mx_crypto::name_short_id;

    use super::*;

    fn cap(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).expect("capacité non nulle")
    }

    fn entity(suffix: &str) -> EntityName {
        format!("/t1/c42/obs/track/{suffix}")
            .parse()
            .expect("nom d'entité")
    }

    #[test]
    fn learn_resolves_short_name_and_allows_short_form() {
        let mut names = NameTable::new(cap(4), Millis(1_000));
        let a = entity("a");
        assert_eq!(names.short_name_use(&a), ShortNameUse::Usable);
        assert!(names.name_candidates(name_short_id(&a)).is_empty());

        names.learn(&a, UnixMillis(100));
        assert_eq!(names.short_name_use(&a), ShortNameUse::Usable);
        assert_eq!(names.name_candidates(name_short_id(&a)), vec![a]);
    }

    #[test]
    fn deactivate_due_marks_expired_entries_once_and_learn_reactivates() {
        let mut names = NameTable::new(cap(4), Millis(1_000));
        let a = entity("a");
        names.learn(&a, UnixMillis(500));

        names.deactivate_due(UnixMillis(1_499));
        assert_eq!(names.deactivated(), 0);

        names.deactivate_due(UnixMillis(1_500));
        assert_eq!(names.deactivated(), 1);

        names.deactivate_due(UnixMillis(2_500));
        assert_eq!(names.deactivated(), 1);

        names.learn(&a, UnixMillis(2_600));
        names.deactivate_due(UnixMillis(3_599));
        assert_eq!(names.deactivated(), 1);

        names.deactivate_due(UnixMillis(3_600));
        assert_eq!(names.deactivated(), 2);
    }

    #[test]
    fn inactive_entry_is_evicted_before_older_active_entry() {
        let mut names = NameTable::new(cap(2), Millis(1_000));
        let a = entity("a");
        let b = entity("b");
        let c = entity("c");

        names.learn(&b, UnixMillis(500));
        names.learn(&a, UnixMillis(100));
        names.deactivate_due(UnixMillis(1_100));
        assert_eq!(names.deactivated(), 1);

        names.learn(&c, UnixMillis(1_100));
        assert_eq!(names.short_name_use(&b), ShortNameUse::Usable);
        assert_eq!(names.short_name_use(&c), ShortNameUse::Usable);
        assert_eq!(names.short_name_use(&a), ShortNameUse::Usable);
    }

    #[test]
    fn active_entry_evicted_by_capacity_is_not_counted_as_deactivated() {
        let mut names = NameTable::new(cap(1), Millis(1_000));
        let a = entity("a");
        let b = entity("b");

        names.learn(&a, UnixMillis(100));
        names.learn(&b, UnixMillis(500));

        names.deactivate_due(UnixMillis(1_100));
        assert_eq!(names.deactivated(), 0);

        names.deactivate_due(UnixMillis(1_500));
        assert_eq!(names.deactivated(), 1);
    }

    #[test]
    fn colliding_names_under_one_short_id_yield_no_candidates_until_evicted() {
        let mut names = NameTable::new(cap(1), Millis(1_000));
        let a = entity("a");
        let b = entity("b");
        let c = entity("c");
        let short = ShortNameId([9; 8]);

        names.learn_under(short, &a, UnixMillis(100));
        assert_eq!(names.name_candidates(short), vec![a]);

        names.learn_under(short, &b, UnixMillis(200));
        assert!(names.name_candidates(short).is_empty());

        names.learn(&c, UnixMillis(300));
        assert_eq!(names.short_name_use(&c), ShortNameUse::Usable);
        assert!(names.name_candidates(short).is_empty());
    }

    #[test]
    fn a_short_id_taken_by_another_name_or_in_conflict_is_unusable() {
        let mut names = NameTable::new(cap(4), Millis(1_000));
        let a = entity("a");
        let b = entity("b");
        let taken = name_short_id(&a);

        names.learn_under(taken, &b, UnixMillis(100));
        assert_eq!(names.short_name_use(&a), ShortNameUse::Unusable);

        names.learn_under(taken, &a, UnixMillis(200));
        assert_eq!(names.short_name_use(&a), ShortNameUse::Unusable);
        assert_eq!(names.short_name_use(&b), ShortNameUse::Usable);
    }
}
