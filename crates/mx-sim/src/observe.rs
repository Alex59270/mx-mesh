//! Ce que `TraceEntry` ne porte pas et que la trace d'observation écrit : coupures,
//! rétablissements, écritures et état des journaux, placés par rapport à la trace.

use std::collections::{BTreeMap, BTreeSet};

use mx_core::{EntityName, Priority, UnixMillis};
use mx_ports::{Store, StoreError, SyncDigest, SyncKey, SyncRange};

#[derive(Debug)]
pub(crate) enum Mark {
    Cut {
        link: usize,
    },
    Restore {
        link: usize,
    },
    Write {
        node: usize,
        entity: EntityName,
        priority: Priority,
    },
    Journal {
        node: usize,
        held: usize,
        missing: usize,
    },
}

#[derive(Debug)]
pub(crate) struct Placed {
    /// Nombre d'entrées de la trace qui précèdent la marque.
    pub(crate) after: usize,
    pub(crate) at: UnixMillis,
    pub(crate) mark: Mark,
}

#[derive(Debug, Default)]
struct Journal {
    keys: BTreeSet<SyncKey>,
    digests: [SyncDigest; 3],
    reported: Option<(usize, usize)>,
}

#[derive(Debug)]
pub(crate) struct Observer {
    journals: Vec<Journal>,
    /// Nombre de nœuds qui détiennent chaque opération : ses clés sont l'union des journaux.
    holders: BTreeMap<SyncKey, usize>,
    pub(crate) marks: Vec<Placed>,
}

impl Observer {
    pub(crate) fn new(nodes: usize) -> Self {
        Self {
            journals: std::iter::repeat_with(Journal::default)
                .take(nodes)
                .collect(),
            holders: BTreeMap::new(),
            marks: Vec::new(),
        }
    }

    pub(crate) fn mark(&mut self, after: usize, at: UnixMillis, mark: Mark) {
        self.marks.push(Placed { after, at, mark });
    }

    /// Relit le journal du nœud si son empreinte a changé. L'empreinte ignore la cellule `_mx`,
    /// où un scénario n'écrit rien : ses nœuds qui écrivent ne portent pas l'ancre.
    pub(crate) fn refresh(&mut self, node: usize, store: &impl Store) -> Result<(), StoreError> {
        let mut digests = [SyncDigest::EMPTY; 3];
        for (digest, priority) in
            digests
                .iter_mut()
                .zip([Priority::Flash, Priority::Immediate, Priority::Routine])
        {
            *digest = store.sync_digest(SyncRange::ALL, priority)?;
        }
        let Some(journal) = self.journals.get_mut(node) else {
            return Ok(());
        };
        if digests == journal.digests {
            return Ok(());
        }
        journal.digests = digests;
        let keys: BTreeSet<SyncKey> = store.sync_keys(None, usize::MAX)?.into_iter().collect();
        for gone in journal.keys.difference(&keys) {
            if let Some(count) = self.holders.get_mut(gone) {
                *count = count.saturating_sub(1);
                if *count == 0 {
                    self.holders.remove(gone);
                }
            }
        }
        for new in keys.difference(&journal.keys) {
            let count = self.holders.entry(*new).or_default();
            *count = count.saturating_add(1);
        }
        journal.keys = keys;
        Ok(())
    }

    /// Marque chaque nœud dont le nombre d'opérations détenues ou manquantes a changé.
    pub(crate) fn report(&mut self, after: usize, at: UnixMillis) {
        let union = self.holders.len();
        for (node, journal) in self.journals.iter_mut().enumerate() {
            let held = journal.keys.len();
            let missing = union.saturating_sub(held);
            if journal.reported != Some((held, missing)) {
                journal.reported = Some((held, missing));
                self.marks.push(Placed {
                    after,
                    at,
                    mark: Mark::Journal {
                        node,
                        held,
                        missing,
                    },
                });
            }
        }
    }
}
