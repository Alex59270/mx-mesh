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
    stale: UnixMillis,
}

/// Ce que [`References::follow`] a fait d'un contenu.
#[derive(Debug)]
pub(crate) enum Followed {
    /// `observation` est la référence de l'entité ; `freed` lui a cédé sa place.
    Held {
        observation: CotObservation,
        freed: Option<EntityName>,
    },
    /// Le contenu n'est pas une observation CoT lisible.
    NotCot,
    /// L'entité n'est pas de l'espace.
    OutsideArea,
    /// L'UID du contenu donne un autre nom que celui de l'entité.
    OtherUid,
    /// Expirée, pour une entité nouvelle quand la borne est atteinte.
    Expired,
    /// Non expirée, laissée de côté faute de place.
    LeftOut,
}

pub(crate) fn expired(stale: UnixMillis, now: UnixMillis) -> bool {
    stale <= now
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

    /// Vrai si une entité nouvelle peut être suivie à `now`.
    pub(crate) fn has_room(&self, now: UnixMillis) -> bool {
        !self.is_full() || self.first_expired(now).is_some()
    }

    fn is_full(&self) -> bool {
        self.entries.len() >= self.max
    }

    /// Entité dont la référence expirée cède sa place : le `stale` le plus ancien, puis le nom.
    fn first_expired(&self, now: UnixMillis) -> Option<&EntityName> {
        self.entries
            .iter()
            .filter(|(_, reference)| expired(reference.stale, now))
            .min_by_key(|(name, reference)| (reference.stale, *name))
            .map(|(name, _)| name)
    }

    /// `content` devient la référence de `entity`. Un contenu illisible, d'une entité hors de
    /// l'espace, ou dont l'UID ne donne pas le nom de l'entité ne change rien. Une entité
    /// nouvelle, quand la borne est atteinte, prend la place d'une référence expirée, sauf si
    /// `content` est lui-même expiré.
    pub(crate) fn follow(
        &mut self,
        entity: &EntityName,
        content: &[u8],
        now: UnixMillis,
    ) -> Followed {
        let Ok(observation) = CotObservation::decode(content) else {
            return Followed::NotCot;
        };
        let Some(named) = self
            .entity(&observation.uid)
            .filter(|named| parent(named) == parent(entity))
        else {
            return Followed::OutsideArea;
        };
        if named != *entity {
            return Followed::OtherUid;
        }
        let mut freed = None;
        if !self.entries.contains_key(entity) && self.is_full() {
            if expired(observation.stale, now) {
                return Followed::Expired;
            }
            let Some(expired) = self.first_expired(now).cloned() else {
                return Followed::LeftOut;
            };
            self.entries.remove(&expired);
            freed = Some(expired);
        }
        let reference = Reference {
            uid: observation.uid.clone(),
            time: observation.time,
            stale: observation.stale,
        };
        self.entries.insert(entity.clone(), reference);
        Followed::Held { observation, freed }
    }

    /// Suit toutes les opérations du journal, de tous les auteurs, dans l'ordre des clés de
    /// réconciliation, et passe à `followed` ce qu'il en a fait. Rend le nombre d'observations
    /// non expirées à `now` laissées de côté faute de place.
    pub(crate) fn reload(
        &mut self,
        store: &impl Store,
        now: UnixMillis,
        mut followed: impl FnMut(&EntityName, Followed),
    ) -> Result<u64, StoreError> {
        let mut left_out = 0_u64;
        let mut after = None;
        loop {
            let page = store.sync_keys(after.as_ref(), PAGE)?;
            let Some(last) = page.last().copied() else {
                return Ok(left_out);
            };
            for key in &page {
                if let Some(held) = store.get(&key.id)? {
                    let done = self.follow(held.op().id(), held.op().payload(), now);
                    if matches!(done, Followed::LeftOut) {
                        left_out = left_out.saturating_add(1);
                    }
                    followed(held.op().id(), done);
                }
            }
            after = Some(last);
        }
    }
}

#[cfg(test)]
impl References {
    /// Met `uid` sous `entity` sans passer par [`References::follow`] : deux UID de même nom ne
    /// se fabriquent pas.
    pub(crate) fn plant(&mut self, entity: EntityName, uid: Uid, time: UnixMillis) {
        let stale = UnixMillis(u64::MAX);
        self.entries.insert(entity, Reference { uid, time, stale });
    }
}

/// Le nom sans son dernier segment : `/theatre/cell/class/type`.
fn parent(name: &EntityName) -> Option<&str> {
    name.as_str().rsplit_once('/').map(|(parent, _)| parent)
}
