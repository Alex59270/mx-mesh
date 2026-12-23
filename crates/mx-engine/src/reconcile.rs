use alloc::collections::{BTreeMap, BTreeSet, VecDeque};
use core::num::NonZeroUsize;

use mx_core::{Millis, NodeId, OpId, UnixMillis};

use crate::engine::LinkId;

/// Nombre maximal de pairs dont la fenêtre de travail est suivie.
const MAX_TRACKED_PEERS: usize = 64;

const fn non_zero(value: usize) -> NonZeroUsize {
    match NonZeroUsize::new(value) {
        Some(value) => value,
        None => NonZeroUsize::MIN,
    }
}

/// Réglages de la réconciliation d'un nœud avec ses voisins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct SyncConfig {
    /// Vrai : le nœud ouvre des réconciliations. Faux : il n'en ouvre aucune, ni à l'ouverture
    /// d'un lien ni périodiquement, et répond seulement à celles de ses voisins.
    pub initiates: bool,
    /// Délai entre deux ouvertures de réconciliation sur un même lien, qui répare aussi un
    /// message perdu.
    pub period: Millis,
    /// Durée de la fenêtre où le travail demandé par un pair est plafonné.
    pub peer_window: Millis,
    /// Messages de réconciliation qu'un pair peut faire traiter par fenêtre, tous liens
    /// confondus. Chacun est déjà borné par le plafond de travail par message de `mx-sync`.
    pub peer_messages_per_window: NonZeroUsize,
    /// Identifiants d'opérations en attente d'envoi par lien ; l'excédent repart à une
    /// réconciliation suivante.
    pub outbox_capacity: NonZeroUsize,
    /// Opérations retenues par lien comme trop grandes pour lui, avec leurs descendants.
    pub blocked_capacity: NonZeroUsize,
}

/// Délai par défaut entre deux ouvertures de réconciliation : 30 s.
pub const DEFAULT_SYNC_PERIOD: Millis = Millis(30_000);

impl SyncConfig {
    pub(crate) fn class_0() -> Self {
        Self {
            outbox_capacity: non_zero(32),
            blocked_capacity: non_zero(8),
            ..Self::default()
        }
    }
}

impl Default for SyncConfig {
    fn default() -> Self {
        Self {
            initiates: true,
            period: DEFAULT_SYNC_PERIOD,
            peer_window: Millis(10_000),
            peer_messages_per_window: non_zero(128),
            outbox_capacity: non_zero(512),
            blocked_capacity: non_zero(64),
        }
    }
}

#[derive(Debug)]
struct LinkSync {
    due: UnixMillis,
    outbox: VecDeque<OpId>,
    queued: BTreeSet<OpId>,
    blocked: BTreeSet<OpId>,
}

#[derive(Debug, Clone, Copy)]
struct Window {
    start: UnixMillis,
    used: usize,
}

/// Ce que le moteur retient de la réconciliation : échéance, file d'envoi et opérations trop
/// grandes par lien, travail demandé par chaque pair.
#[derive(Debug)]
pub(crate) struct SyncBook {
    config: SyncConfig,
    links: BTreeMap<LinkId, LinkSync>,
    windows: BTreeMap<NodeId, Window>,
    throttled: u64,
}

impl SyncBook {
    pub(crate) fn new(config: SyncConfig) -> Self {
        Self {
            config,
            links: BTreeMap::new(),
            windows: BTreeMap::new(),
            throttled: 0,
        }
    }

    pub(crate) fn throttled(&self) -> u64 {
        self.throttled
    }

    /// Prévoit une ouverture dès que possible sur `link`, en gardant ce que le lien retient.
    pub(crate) fn arm(&mut self, link: LinkId) {
        let entry = self.links.entry(link).or_insert_with(|| LinkSync {
            due: UnixMillis(0),
            outbox: VecDeque::new(),
            queued: BTreeSet::new(),
            blocked: BTreeSet::new(),
        });
        entry.due = UnixMillis(0);
    }

    pub(crate) fn disarm(&mut self, link: LinkId) {
        self.links.remove(&link);
    }

    pub(crate) fn due_links(&self, now: UnixMillis) -> impl Iterator<Item = LinkId> + '_ {
        self.links
            .iter()
            .filter(move |(_, sync)| self.config.initiates && sync.due <= now)
            .map(|(link, _)| *link)
    }

    pub(crate) fn rearm(&mut self, link: LinkId, now: UnixMillis) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.due = UnixMillis(now.0.saturating_add(self.config.period.0));
        }
    }

    /// Prochaine ouverture prévue parmi les liens que `eligible` retient.
    pub(crate) fn next_deadline(&self, eligible: impl Fn(LinkId) -> bool) -> Option<UnixMillis> {
        if !self.config.initiates {
            return None;
        }
        self.links
            .iter()
            .filter(|(link, _)| eligible(**link))
            .map(|(_, sync)| sync.due)
            .min()
    }

    /// Compte un message du pair `peer` dans sa fenêtre ; faux quand le plafond est atteint.
    pub(crate) fn admit_message(&mut self, peer: NodeId, now: UnixMillis) -> bool {
        let window_ms = self.config.peer_window.0;
        let cap = self.config.peer_messages_per_window.get();
        if !self.windows.contains_key(&peer) && self.windows.len() >= MAX_TRACKED_PEERS {
            self.purge(now);
            if self.windows.len() >= MAX_TRACKED_PEERS {
                self.throttled = self.throttled.saturating_add(1);
                return false;
            }
        }
        let window = self.windows.entry(peer).or_insert(Window {
            start: now,
            used: 0,
        });
        if now.0.saturating_sub(window.start.0) >= window_ms {
            *window = Window {
                start: now,
                used: 0,
            };
        }
        if window.used >= cap {
            self.throttled = self.throttled.saturating_add(1);
            return false;
        }
        window.used = window.used.saturating_add(1);
        true
    }

    /// Oublie les fenêtres échues.
    pub(crate) fn purge(&mut self, now: UnixMillis) {
        let window_ms = self.config.peer_window.0;
        self.windows
            .retain(|_, window| now.0.saturating_sub(window.start.0) < window_ms);
    }

    /// Met `id` en file d'envoi du lien ; faux quand il y est déjà ou que la file est pleine.
    pub(crate) fn push_send(&mut self, link: LinkId, id: OpId) -> bool {
        let capacity = self.config.outbox_capacity.get();
        let Some(sync) = self.links.get_mut(&link) else {
            return false;
        };
        if sync.outbox.len() >= capacity || !sync.queued.insert(id) {
            return false;
        }
        sync.outbox.push_back(id);
        true
    }

    pub(crate) fn pop_send(&mut self, link: LinkId) -> Option<OpId> {
        let sync = self.links.get_mut(&link)?;
        let id = sync.outbox.pop_front()?;
        sync.queued.remove(&id);
        Some(id)
    }

    pub(crate) fn has_outbox(&self, link: LinkId) -> bool {
        self.links
            .get(&link)
            .is_some_and(|sync| !sync.outbox.is_empty())
    }

    pub(crate) fn any_outbox(&self, eligible: impl Fn(LinkId) -> bool) -> bool {
        self.links
            .iter()
            .any(|(link, sync)| eligible(*link) && !sync.outbox.is_empty())
    }

    pub(crate) fn is_blocked(&self, link: LinkId, id: &OpId) -> bool {
        self.links
            .get(&link)
            .is_some_and(|sync| sync.blocked.contains(id))
    }

    /// Retient `id` comme impossible à envoyer sur `link`, tant que la place le permet.
    pub(crate) fn block(&mut self, link: LinkId, id: OpId) {
        let capacity = self.config.blocked_capacity.get();
        if let Some(sync) = self.links.get_mut(&link) {
            if sync.blocked.len() < capacity {
                sync.blocked.insert(id);
            }
        }
    }

    pub(crate) fn clear_blocked(&mut self, link: LinkId) {
        if let Some(sync) = self.links.get_mut(&link) {
            sync.blocked.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use super::*;

    const LINK: LinkId = LinkId(1);
    const PEER: NodeId = NodeId([7; 32]);

    fn book(configure: impl FnOnce(&mut SyncConfig)) -> SyncBook {
        let mut config = SyncConfig::default();
        configure(&mut config);
        SyncBook::new(config)
    }

    #[test]
    fn a_link_is_due_at_once_when_armed_then_one_period_after_each_opening() {
        let mut book = book(|config| config.period = Millis(100));
        assert_eq!(book.due_links(UnixMillis(0)).count(), 0);
        book.arm(LINK);
        assert_eq!(
            book.due_links(UnixMillis(0)).collect::<Vec<_>>(),
            vec![LINK]
        );
        book.rearm(LINK, UnixMillis(50));
        assert_eq!(book.due_links(UnixMillis(149)).count(), 0);
        assert_eq!(book.due_links(UnixMillis(150)).count(), 1);
        assert_eq!(book.next_deadline(|_| true), Some(UnixMillis(150)));
        assert_eq!(book.next_deadline(|_| false), None);
    }

    #[test]
    fn the_class_0_profile_shrinks_the_queues_and_keeps_the_rest() {
        let class_0 = SyncConfig::class_0();
        assert_eq!(class_0.outbox_capacity.get(), 32);
        assert_eq!(class_0.blocked_capacity.get(), 8);
        assert_eq!(
            SyncConfig {
                outbox_capacity: SyncConfig::default().outbox_capacity,
                blocked_capacity: SyncConfig::default().blocked_capacity,
                ..class_0
            },
            SyncConfig::default()
        );
    }

    #[test]
    fn a_known_peer_is_still_admitted_when_the_table_is_full() {
        let mut book = book(|_| {});
        for byte in 0..64_u8 {
            assert!(book.admit_message(NodeId([byte; 32]), UnixMillis(0)));
        }
        assert!(book.admit_message(NodeId([0; 32]), UnixMillis(1)));
        assert!(!book.admit_message(NodeId([99; 32]), UnixMillis(1)));
    }

    #[test]
    fn a_passive_node_never_has_a_link_due() {
        let mut book = book(|config| config.initiates = false);
        book.arm(LINK);
        assert_eq!(book.due_links(UnixMillis(u64::MAX)).count(), 0);
        assert_eq!(book.next_deadline(|_| true), None);
        assert!(book.push_send(LINK, OpId([1; 32])));
    }

    #[test]
    fn arming_again_keeps_what_the_link_retains() {
        let mut book = book(|_| {});
        book.arm(LINK);
        book.push_send(LINK, OpId([1; 32]));
        book.block(LINK, OpId([2; 32]));
        book.arm(LINK);
        assert!(book.has_outbox(LINK));
        assert!(book.is_blocked(LINK, &OpId([2; 32])));
        book.disarm(LINK);
        assert!(!book.has_outbox(LINK));
        assert!(!book.is_blocked(LINK, &OpId([2; 32])));
    }

    #[test]
    fn the_window_admits_the_ceiling_then_refuses_until_it_ends() {
        let mut book = book(|config| {
            config.peer_messages_per_window = non_zero(2);
            config.peer_window = Millis(100);
        });
        assert!(book.admit_message(PEER, UnixMillis(10)));
        assert!(book.admit_message(PEER, UnixMillis(109)));
        assert!(!book.admit_message(PEER, UnixMillis(109)));
        assert_eq!(book.throttled(), 1);
        assert!(book.admit_message(PEER, UnixMillis(110)));
        assert!(book.admit_message(NodeId([8; 32]), UnixMillis(110)));
    }

    #[test]
    fn the_peer_table_is_bounded_and_forgets_ended_windows() {
        let mut book = book(|config| config.peer_window = Millis(100));
        for byte in 0..64_u8 {
            assert!(book.admit_message(NodeId([byte; 32]), UnixMillis(0)));
        }
        assert!(!book.admit_message(NodeId([200; 32]), UnixMillis(50)));
        assert!(book.admit_message(NodeId([200; 32]), UnixMillis(100)));
        book.purge(UnixMillis(1_000));
        assert!(book.admit_message(NodeId([201; 32]), UnixMillis(1_000)));
    }

    #[test]
    fn the_outbox_is_bounded_deduplicated_and_first_in_first_out() {
        let mut book = book(|config| config.outbox_capacity = non_zero(2));
        assert!(!book.push_send(LINK, OpId([1; 32])));
        book.arm(LINK);
        assert!(book.push_send(LINK, OpId([1; 32])));
        assert!(!book.push_send(LINK, OpId([1; 32])));
        assert!(book.push_send(LINK, OpId([2; 32])));
        assert!(!book.push_send(LINK, OpId([3; 32])));
        assert!(book.any_outbox(|_| true));
        assert!(!book.any_outbox(|_| false));
        assert_eq!(book.pop_send(LINK), Some(OpId([1; 32])));
        assert!(book.push_send(LINK, OpId([1; 32])));
        assert_eq!(book.pop_send(LINK), Some(OpId([2; 32])));
        assert_eq!(book.pop_send(LINK), Some(OpId([1; 32])));
        assert_eq!(book.pop_send(LINK), None);
        assert_eq!(book.pop_send(LinkId(9)), None);
    }

    #[test]
    fn the_blocked_set_is_bounded_and_can_be_cleared() {
        let mut book = book(|config| config.blocked_capacity = non_zero(1));
        book.block(LINK, OpId([1; 32]));
        book.arm(LINK);
        book.block(LINK, OpId([1; 32]));
        book.block(LINK, OpId([2; 32]));
        assert!(book.is_blocked(LINK, &OpId([1; 32])));
        assert!(!book.is_blocked(LINK, &OpId([2; 32])));
        book.clear_blocked(LINK);
        assert!(!book.is_blocked(LINK, &OpId([1; 32])));
    }
}
