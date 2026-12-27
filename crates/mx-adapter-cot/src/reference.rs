//! Dernier `time` connu de chaque entité CoT, tiré de son observation présente.

use std::collections::HashMap;

use mx_core::{EntityName, UnixMillis};
use mx_ports::{Store, StoreError};

use crate::{CotObservation, EntityArea, Uid};

/// Clés de réconciliation lues à la fois pendant la relecture du magasin.
const PAGE: usize = 256;

#[derive(Debug)]
pub(crate) struct Reference {
    pub(crate) uid: Uid,
    pub(crate) time: UnixMillis,
}

#[derive(Debug)]
pub(crate) struct References {
    area: EntityArea,
    max: usize,
    entries: HashMap<EntityName, Reference>,
}

impl References {
    pub(crate) fn new(area: EntityArea, max: usize) -> Self {
        Self {
            area,
            max,
            entries: HashMap::new(),
        }
    }

    pub(crate) fn entity(&self, uid: &Uid) -> Option<EntityName> {
        self.area.entity(uid).ok()
    }

    pub(crate) fn get(&self, entity: &EntityName) -> Option<&Reference> {
        self.entries.get(entity)
    }

    pub(crate) fn is_full(&self) -> bool {
        self.entries.len() >= self.max
    }

    /// `content` devient la référence de `entity`. Un contenu illisible, ou d'une entité hors de
    /// l'espace, ne change rien. Rend `false` si l'entité est nouvelle et qu'il n'y a plus de
    /// place.
    pub(crate) fn follow(&mut self, entity: &EntityName, content: &[u8]) -> bool {
        let Ok(observation) = CotObservation::decode(content) else {
            return true;
        };
        let ours = self
            .entity(&observation.uid)
            .is_some_and(|model| parent(&model) == parent(entity));
        if !ours {
            return true;
        }
        if !self.entries.contains_key(entity) && self.is_full() {
            return false;
        }
        let reference = Reference {
            uid: observation.uid,
            time: observation.time,
        };
        self.entries.insert(entity.clone(), reference);
        true
    }

    /// Suit toutes les opérations du journal, de tous les auteurs, dans l'ordre des clés de
    /// réconciliation. Rend le nombre d'opérations laissées de côté faute de place.
    pub(crate) fn reload(&mut self, store: &impl Store) -> Result<u64, StoreError> {
        let mut left_out = 0_u64;
        let mut after = None;
        loop {
            let page = store.sync_keys(after.as_ref(), PAGE)?;
            let Some(last) = page.last().copied() else {
                return Ok(left_out);
            };
            for key in &page {
                if let Some(held) = store.get(&key.id)? {
                    if !self.follow(held.op().id(), held.op().payload()) {
                        left_out = left_out.saturating_add(1);
                    }
                }
            }
            after = Some(last);
        }
    }
}

/// Le nom sans son dernier segment : `/theatre/cell/class/type`.
fn parent(name: &EntityName) -> Option<&str> {
    name.as_str().rsplit_once('/').map(|(parent, _)| parent)
}
