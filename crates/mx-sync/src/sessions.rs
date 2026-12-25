use alloc::collections::BTreeMap;

use mx_core::NodeId;

pub(crate) type SessionKey = (NodeId, u32);

struct Slot<T> {
    born: u64,
    value: T,
}

/// Sessions d'initiateur d'un pair et d'une session, en nombre borné par pair : la plus ancienne
/// d'un pair cède la place à sa plus récente, et jamais à la session d'un autre pair. La mémoire
/// totale est bornée par le nombre de pairs, que `remove_peer` libère à la fermeture du lien.
pub(crate) struct Sessions<T> {
    slots: BTreeMap<SessionKey, Slot<T>>,
    capacity: usize,
    clock: u64,
}

impl<T> Sessions<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            slots: BTreeMap::new(),
            capacity: capacity.max(1),
            clock: 0,
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.slots.len()
    }

    pub(crate) fn insert(&mut self, key: SessionKey, value: T) {
        let peer = key.0;
        let own = || self.slots.range((peer, u32::MIN)..=(peer, u32::MAX));
        if !self.slots.contains_key(&key) && own().count() >= self.capacity {
            let oldest = own().min_by_key(|(_, slot)| slot.born).map(|(key, _)| *key);
            if let Some(oldest) = oldest {
                self.slots.remove(&oldest);
            }
        }
        self.clock = self.clock.wrapping_add(1);
        self.slots.insert(
            key,
            Slot {
                born: self.clock,
                value,
            },
        );
    }

    pub(crate) fn get_mut(&mut self, key: &SessionKey) -> Option<&mut T> {
        self.slots.get_mut(key).map(|slot| &mut slot.value)
    }

    pub(crate) fn remove(&mut self, key: &SessionKey) {
        self.slots.remove(key);
    }

    pub(crate) fn remove_peer(&mut self, peer: &NodeId) {
        self.slots.retain(|(owner, _), _| owner != peer);
    }
}

impl<T> core::fmt::Debug for Sessions<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sessions")
            .field("open", &self.slots.len())
            .field("capacity", &self.capacity)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(peer: u8, session: u32) -> SessionKey {
        (NodeId([peer; 32]), session)
    }

    #[test]
    fn the_oldest_session_of_a_peer_gives_way_when_its_slots_are_full() {
        let mut sessions = Sessions::new(2);
        sessions.insert(key(1, 0), 'a');
        sessions.insert(key(1, 1), 'b');
        sessions.insert(key(2, 0), 'c');
        assert_eq!(sessions.len(), 3);
        sessions.insert(key(1, 2), 'd');
        assert_eq!(sessions.len(), 3);
        assert_eq!(sessions.get_mut(&key(1, 0)), None);
        assert_eq!(sessions.get_mut(&key(1, 1)), Some(&mut 'b'));
        assert_eq!(sessions.get_mut(&key(1, 2)), Some(&mut 'd'));
        assert_eq!(sessions.get_mut(&key(2, 0)), Some(&mut 'c'));
    }

    #[test]
    fn peers_at_the_ends_of_the_key_space_keep_their_own_slots() {
        let mut sessions = Sessions::new(1);
        sessions.insert((NodeId([0; 32]), u32::MAX), 'a');
        sessions.insert((NodeId([0; 32]), u32::MIN), 'b');
        sessions.insert((NodeId([255; 32]), u32::MAX), 'c');
        sessions.insert((NodeId([255; 32]), u32::MIN), 'd');
        assert_eq!(sessions.len(), 2);
        assert_eq!(
            sessions.get_mut(&(NodeId([0; 32]), u32::MIN)),
            Some(&mut 'b')
        );
        assert_eq!(
            sessions.get_mut(&(NodeId([255; 32]), u32::MIN)),
            Some(&mut 'd')
        );
    }

    #[test]
    fn removing_a_peer_keeps_the_sessions_of_the_others() {
        let mut sessions = Sessions::new(4);
        sessions.insert(key(1, 0), 'a');
        sessions.insert(key(1, 1), 'b');
        sessions.insert(key(2, 0), 'c');
        sessions.remove_peer(&NodeId([1; 32]));
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions.get_mut(&key(2, 0)), Some(&mut 'c'));
    }

    #[test]
    fn the_table_describes_itself_without_its_contents() {
        let mut sessions = Sessions::new(3);
        sessions.insert(key(1, 0), 'a');
        sessions.insert(key(1, 1), 'b');
        assert_eq!(
            alloc::format!("{sessions:?}"),
            "Sessions { open: 2, capacity: 3 }"
        );
    }

    #[test]
    fn replacing_a_session_keeps_the_others_and_makes_it_the_newest() {
        let mut sessions = Sessions::new(2);
        sessions.insert(key(1, 0), 'a');
        sessions.insert(key(1, 1), 'b');
        sessions.insert(key(1, 0), 'z');
        assert_eq!(sessions.len(), 2);
        sessions.insert(key(1, 2), 'c');
        assert_eq!(sessions.get_mut(&key(1, 1)), None);
        assert_eq!(sessions.get_mut(&key(1, 0)), Some(&mut 'z'));
    }

    #[test]
    fn a_session_is_removed_and_the_table_never_holds_less_than_one_slot() {
        let mut sessions = Sessions::new(0);
        sessions.insert(key(1, 0), 'a');
        sessions.insert(key(1, 1), 'b');
        assert_eq!(sessions.len(), 1);
        sessions.remove(&key(1, 1));
        assert_eq!(sessions.len(), 0);
        assert_eq!(sessions.get_mut(&key(1, 1)), None);
    }
}
