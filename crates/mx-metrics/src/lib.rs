//! Compteurs d'un nœud et instantané lu par l'hôte, sans horloge ni export.
//!
//! Le moteur nourrit un [`Metrics`] aux points de passage réels : octets et trames à l'émission,
//! vérifications et signatures effectives, rejets, réémissions. L'hôte lit un [`Snapshot`] ;
//! l'export JSON et Prometheus n'est pas ici.
#![no_std]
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

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// Catégorie d'octets d'une trame émise. Une trame simple ou composite se répartit entre elles ;
/// la somme des catégories vaut la taille de la trame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Category {
    /// Opération `obs`.
    Obs,
    /// Opération `state`.
    State,
    /// Opération du registre sous `_mx`.
    Mx,
    /// Message de réconciliation (type `06`).
    Sync,
    ParentsRequest,
    NameHint,
    CustodyAck,
    /// Empreinte du registre (type `05`).
    RegistryFingerprint,
    /// Étiquette de type (y compris celle d'une trame simple) et longueurs des éléments
    /// composites.
    Framing,
    /// Octets d'une trame que le moteur n'a pas su classer.
    Unclassified,
}

const CATEGORIES: usize = 10;

impl Category {
    pub const ALL: [Self; CATEGORIES] = [
        Self::Obs,
        Self::State,
        Self::Mx,
        Self::Sync,
        Self::ParentsRequest,
        Self::NameHint,
        Self::CustodyAck,
        Self::RegistryFingerprint,
        Self::Framing,
        Self::Unclassified,
    ];

    const fn slot(self) -> usize {
        match self {
            Self::Obs => 0,
            Self::State => 1,
            Self::Mx => 2,
            Self::Sync => 3,
            Self::ParentsRequest => 4,
            Self::NameHint => 5,
            Self::CustodyAck => 6,
            Self::RegistryFingerprint => 7,
            Self::Framing => 8,
            Self::Unclassified => 9,
        }
    }
}

/// Motif fermé de rejet d'une trame reçue : jamais une valeur fournie par un pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum RejectReason {
    /// Trame illisible, non canonique ou trop grande.
    Frame,
    /// Signature ou clé refusée sur une forme canonique.
    Signature,
    /// Forme compressée refusée : aucun candidat ne donne une signature valide, opération
    /// reconstruite invalide ou plafond de résolution dépassé. Une référence sans candidat attend
    /// et n'est pas un rejet.
    Resolution,
    /// Classe de donnée non traitée.
    Class,
    /// Auteur non autorisé ou sans droit d'écriture.
    Authorization,
    Clock,
    Registry,
    /// Parent d'une autre entité.
    Parents,
    /// Plafond de têtes concurrentes par auteur.
    Heads,
    Mutation,
}

const REASONS: usize = 10;

impl RejectReason {
    pub const ALL: [Self; REASONS] = [
        Self::Frame,
        Self::Signature,
        Self::Resolution,
        Self::Class,
        Self::Authorization,
        Self::Clock,
        Self::Registry,
        Self::Parents,
        Self::Heads,
        Self::Mutation,
    ];

    const fn slot(self) -> usize {
        match self {
            Self::Frame => 0,
            Self::Signature => 1,
            Self::Resolution => 2,
            Self::Class => 3,
            Self::Authorization => 4,
            Self::Clock => 5,
            Self::Registry => 6,
            Self::Parents => 7,
            Self::Heads => 8,
            Self::Mutation => 9,
        }
    }
}

fn bump<const N: usize>(counters: &mut [u64; N], slot: usize, by: u64) {
    if let Some(counter) = counters.get_mut(slot) {
        *counter = counter.saturating_add(by);
    }
}

/// `value` en `u64`, saturé au maximum.
#[must_use]
pub fn wide(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Répartition des octets d'une trame : tout est d'abord de l'encadrement, puis chaque élément
/// retire ses octets de l'encadrement pour sa catégorie. La somme reste la taille de la trame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    bytes: [usize; CATEGORIES],
    items: [u64; CATEGORIES],
}

impl Split {
    #[must_use]
    pub fn new(frame_len: usize) -> Self {
        let mut bytes = [0; CATEGORIES];
        if let Some(framing) = bytes.get_mut(Category::Framing.slot()) {
            *framing = frame_len;
        }
        Self {
            bytes,
            items: [0; CATEGORIES],
        }
    }

    /// Compte un élément de `category` de `len` octets, pris sur l'encadrement (au plus ce qu'il
    /// en reste).
    pub fn assign(&mut self, category: Category, len: usize) {
        bump(&mut self.items, category.slot(), 1);
        if category == Category::Framing {
            return;
        }
        let framing = self
            .bytes
            .get(Category::Framing.slot())
            .copied()
            .unwrap_or(0);
        let moved = len.min(framing);
        if let Some(from) = self.bytes.get_mut(Category::Framing.slot()) {
            *from = from.saturating_sub(moved);
        }
        if let Some(to) = self.bytes.get_mut(category.slot()) {
            *to = to.saturating_add(moved);
        }
    }
}

/// Identifiant d'un lien, tel que l'hôte le désigne au moteur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LinkKey(pub u32);

/// Octets, trames et éléments émis, par catégorie.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Traffic {
    frames: u64,
    bytes: [u64; CATEGORIES],
    items: [u64; CATEGORIES],
}

impl Traffic {
    fn add(&mut self, split: &Split) {
        self.frames = self.frames.saturating_add(1);
        for category in Category::ALL {
            let slot = category.slot();
            bump(
                &mut self.bytes,
                slot,
                split.bytes.get(slot).copied().map_or(0, wide),
            );
            bump(
                &mut self.items,
                slot,
                split.items.get(slot).copied().unwrap_or(0),
            );
        }
    }

    #[must_use]
    pub fn frames(&self) -> u64 {
        self.frames
    }

    #[must_use]
    pub fn bytes(&self, category: Category) -> u64 {
        self.bytes.get(category.slot()).copied().unwrap_or(0)
    }

    #[must_use]
    pub fn items(&self, category: Category) -> u64 {
        self.items.get(category.slot()).copied().unwrap_or(0)
    }
}

/// Proxy énergétique à 4 compteurs bruts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Energy {
    pub bytes_tx: u64,
    pub frames_tx: u64,
    /// Appels effectifs à `verify_strict`.
    pub verify_strict: u64,
    pub ed25519_signs: u64,
}

/// Niveaux et compteurs que le moteur expose déjà, relus tels quels à l'instantané.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Levels {
    pub awaiting_parents: u64,
    pub awaiting_references: u64,
    pub deferred_frames: u64,
    pub cached_states: u64,
    pub awaiting_recalc: u64,
    pub abandoned: u64,
    pub evicted: u64,
    pub answers_dropped: u64,
    pub deactivated: u64,
    pub flash_repeats_capped: u64,
}

/// Compteurs d'un nœud. L'état par lien existe de l'ouverture à la fermeture du lien, donc borné
/// par le nombre de liens ouverts ; les totaux du nœud survivent à la fermeture.
#[derive(Debug, Clone, Default)]
pub struct Metrics {
    node: Traffic,
    links: BTreeMap<LinkKey, Traffic>,
    bytes_tx: u64,
    verify_strict: u64,
    ed25519_signs: u64,
    rejected: [u64; REASONS],
    custody_retransmits: u64,
    parent_retries: u64,
}

impl Metrics {
    pub fn open_link(&mut self, link: LinkKey) {
        self.links.entry(link).or_default();
    }

    pub fn close_link(&mut self, link: LinkKey) {
        self.links.remove(&link);
    }

    /// Une trame de `frame_len` octets quitte le nœud sur `link`. Un lien non ouvert n'a pas
    /// d'état propre : seuls les totaux du nœud comptent.
    pub fn record_sent(&mut self, link: LinkKey, frame_len: usize, split: &Split) {
        self.bytes_tx = self.bytes_tx.saturating_add(wide(frame_len));
        self.node.add(split);
        if let Some(traffic) = self.links.get_mut(&link) {
            traffic.add(split);
        }
    }

    pub fn record_verifies(&mut self, calls: u64) {
        self.verify_strict = self.verify_strict.saturating_add(calls);
    }

    pub fn record_signs(&mut self, calls: u64) {
        self.ed25519_signs = self.ed25519_signs.saturating_add(calls);
    }

    pub fn record_rejection(&mut self, reason: RejectReason) {
        bump(&mut self.rejected, reason.slot(), 1);
    }

    /// Opérations de garde remises en file pour réémission.
    pub fn record_custody_retransmits(&mut self, count: u64) {
        self.custody_retransmits = self.custody_retransmits.saturating_add(count);
    }

    /// Demandes de parents ou de références renvoyées après un délai sans réponse.
    pub fn record_parent_retries(&mut self, count: u64) {
        self.parent_retries = self.parent_retries.saturating_add(count);
    }

    #[must_use]
    pub fn snapshot(&self, levels: Levels) -> Snapshot {
        Snapshot {
            energy: Energy {
                bytes_tx: self.bytes_tx,
                frames_tx: self.node.frames,
                verify_strict: self.verify_strict,
                ed25519_signs: self.ed25519_signs,
            },
            node: self.node.clone(),
            links: self.links.iter().map(|(id, t)| (*id, t.clone())).collect(),
            rejected: self.rejected,
            custody_retransmits: self.custody_retransmits,
            parent_retries: self.parent_retries,
            levels,
        }
    }
}

/// Valeur lue par l'hôte : les compteurs à un instant, sans horloge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    energy: Energy,
    node: Traffic,
    links: Vec<(LinkKey, Traffic)>,
    rejected: [u64; REASONS],
    custody_retransmits: u64,
    parent_retries: u64,
    levels: Levels,
}

impl Snapshot {
    #[must_use]
    pub fn energy(&self) -> Energy {
        self.energy
    }

    #[must_use]
    pub fn node(&self) -> &Traffic {
        &self.node
    }

    /// Liens ouverts, par identifiant croissant.
    #[must_use]
    pub fn links(&self) -> &[(LinkKey, Traffic)] {
        &self.links
    }

    #[must_use]
    pub fn link(&self, link: LinkKey) -> Option<&Traffic> {
        self.links
            .iter()
            .find(|(id, _)| *id == link)
            .map(|(_, t)| t)
    }

    #[must_use]
    pub fn rejected(&self, reason: RejectReason) -> u64 {
        self.rejected.get(reason.slot()).copied().unwrap_or(0)
    }

    /// Opérations de garde remises en file pour réémission (distinct des réponses aux demandes).
    #[must_use]
    pub fn custody_retransmits(&self) -> u64 {
        self.custody_retransmits
    }

    /// Demandes de parents ou de références renvoyées après un délai sans réponse.
    #[must_use]
    pub fn parent_retries(&self) -> u64 {
        self.parent_retries
    }

    #[must_use]
    pub fn levels(&self) -> Levels {
        self.levels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sent_frame_is_counted_on_its_link_and_on_the_node() {
        let mut metrics = Metrics::default();
        metrics.open_link(LinkKey(7));
        let mut split = Split::new(10);
        split.assign(Category::Obs, 6);
        metrics.record_sent(LinkKey(7), 10, &split);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.energy().bytes_tx, 10);
        assert_eq!(snapshot.energy().frames_tx, 1);
        assert_eq!(snapshot.node().bytes(Category::Obs), 6);
        assert_eq!(snapshot.node().bytes(Category::Framing), 4);
        assert_eq!(snapshot.node().items(Category::Obs), 1);
        let link = snapshot.link(LinkKey(7)).expect("lien ouvert");
        assert_eq!((link.frames(), link.bytes(Category::Obs)), (1, 6));
    }

    #[test]
    fn closing_a_link_forgets_it_but_keeps_the_node_totals() {
        let mut metrics = Metrics::default();
        metrics.open_link(LinkKey(1));
        metrics.record_sent(LinkKey(1), 5, &Split::new(5));
        metrics.close_link(LinkKey(1));
        let snapshot = metrics.snapshot(Levels::default());
        assert!(snapshot.link(LinkKey(1)).is_none());
        assert_eq!(snapshot.energy().bytes_tx, 5);
    }

    #[test]
    fn a_frame_on_an_unopened_link_counts_for_the_node_only() {
        let mut metrics = Metrics::default();
        metrics.record_sent(LinkKey(99), 5, &Split::new(5));
        let snapshot = metrics.snapshot(Levels::default());
        assert!(snapshot.link(LinkKey(99)).is_none());
        assert_eq!(snapshot.links().len(), 0);
        assert_eq!(snapshot.energy().frames_tx, 1);
    }

    #[test]
    fn counters_saturate_instead_of_wrapping() {
        let mut metrics = Metrics::default();
        metrics.record_sent(LinkKey(1), usize::MAX, &Split::new(usize::MAX));
        metrics.record_sent(LinkKey(1), usize::MAX, &Split::new(usize::MAX));
        metrics.record_verifies(u64::MAX);
        metrics.record_verifies(1);
        metrics.record_signs(u64::MAX);
        metrics.record_signs(1);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.energy().verify_strict, u64::MAX);
        assert_eq!(snapshot.energy().ed25519_signs, u64::MAX);
        assert!(snapshot.energy().bytes_tx >= u64::from(u32::MAX));
    }

    #[test]
    fn rejections_are_counted_by_closed_reason() {
        let mut metrics = Metrics::default();
        metrics.record_rejection(RejectReason::Signature);
        metrics.record_rejection(RejectReason::Signature);
        metrics.record_rejection(RejectReason::Frame);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.rejected(RejectReason::Signature), 2);
        assert_eq!(snapshot.rejected(RejectReason::Frame), 1);
        assert_eq!(snapshot.rejected(RejectReason::Clock), 0);
    }

    #[test]
    fn retransmissions_are_split_between_custody_and_parents() {
        let mut metrics = Metrics::default();
        metrics.record_custody_retransmits(3);
        metrics.record_parent_retries(2);
        let snapshot = metrics.snapshot(Levels::default());
        assert_eq!(snapshot.custody_retransmits(), 3);
        assert_eq!(snapshot.parent_retries(), 2);
    }

    #[test]
    fn frames_items_links_and_levels_accumulate_and_are_read_back() {
        let mut metrics = Metrics::default();
        metrics.open_link(LinkKey(1));
        metrics.open_link(LinkKey(2));
        for _ in 0..2 {
            let mut split = Split::new(20);
            split.assign(Category::State, 5);
            split.assign(Category::State, 5);
            metrics.record_sent(LinkKey(2), 20, &split);
        }
        let levels = Levels {
            awaiting_parents: 3,
            cached_states: 4,
            ..Levels::default()
        };
        let snapshot = metrics.snapshot(levels);
        assert_eq!(snapshot.node().frames(), 2);
        assert_eq!(snapshot.node().items(Category::State), 4);
        assert_eq!(snapshot.link(LinkKey(2)).expect("ouvert").frames(), 2);
        assert_eq!(snapshot.link(LinkKey(1)).expect("ouvert").frames(), 0);
        assert_eq!(snapshot.link(LinkKey(3)), None);
        assert_eq!(snapshot.links().len(), 2);
        assert_eq!(snapshot.levels(), levels);
        assert_eq!(snapshot.energy().frames_tx, 2);
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn the_categories_of_a_split_always_sum_to_the_frame_length(
            len in 0usize..5_000,
            parts in proptest::collection::vec((0usize..10, 0usize..2_000), 0..12),
        ) {
            let mut split = Split::new(len);
            for (category, bytes) in parts {
                split.assign(Category::ALL[category], bytes);
            }
            let mut metrics = Metrics::default();
            metrics.open_link(LinkKey(1));
            metrics.record_sent(LinkKey(1), len, &split);
            let snapshot = metrics.snapshot(Levels::default());
            let sum: u64 = Category::ALL.iter().map(|c| snapshot.node().bytes(*c)).sum();
            prop_assert_eq!(sum, snapshot.energy().bytes_tx);
            let link = snapshot.link(LinkKey(1)).expect("ouvert");
            let link_sum: u64 = Category::ALL.iter().map(|c| link.bytes(*c)).sum();
            prop_assert_eq!(link_sum, snapshot.energy().bytes_tx);
        }
    }
}
