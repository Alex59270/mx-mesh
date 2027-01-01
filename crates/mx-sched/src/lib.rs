//! Implémentation du port `Scheduler` : une file par priorité, priorité stricte
//! `Flash` > `Immediate` > `Routine`, héritage de priorité, réserve `Routine` et
//! coalescence des `obs`, sous un budget d'octets par trame.
//!
//! Une instance par lien. Un élément rangé seul part sous son type de trame ; plusieurs
//! éléments partent dans une trame composite (`02`), chaque élément portant son type et la
//! longueur big-endian sur deux octets de son corps.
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

use alloc::collections::VecDeque;
use alloc::vec;
use alloc::vec::Vec;

use mx_core::{DataClass, EntityName, OpId, Priority};
use mx_ports::{Frame, Outgoing, Scheduler};

/// Type de trame d'une enveloppe seule.
pub const TYPE_ENVELOPE: u8 = 0x00;
/// Type de trame d'une demande de parents seule.
pub const TYPE_PARENTS_REQUEST: u8 = 0x01;
/// Type d'une trame composite : un type, une longueur de corps sur deux octets, puis le corps.
pub const TYPE_COMPOSITE: u8 = 0x02;
/// Type réservé à un accusé de garde seul.
pub const TYPE_CUSTODY_ACK: u8 = 0x03;
/// Type réservé à un indice de nom seul.
pub const TYPE_NAME_HINT: u8 = 0x04;
/// Type d'une trame ou d'un élément portant l'empreinte du registre.
pub const TYPE_REGISTRY_FINGERPRINT: u8 = 0x05;
/// Type d'une trame ou d'un élément portant un message de réconciliation.
pub const TYPE_SYNC: u8 = 0x06;

pub const MAX_COMPOSITE_ITEMS: usize = 8;

pub const MAX_ROUTINE_RESERVE_PERCENT: u8 = 50;

/// Taille sur le fil d'une trame portant `item_count` éléments dont les corps totalisent
/// `body_bytes`, en-tête et longueurs compris ; `None` hors de 1 à [`MAX_COMPOSITE_ITEMS`].
#[must_use]
pub fn frame_wire_len(item_count: usize, body_bytes: usize) -> Option<usize> {
    match item_count {
        0 => None,
        count if count > MAX_COMPOSITE_ITEMS => None,
        1 => Some(body_bytes.saturating_add(1)),
        count => Some(
            1_usize
                .saturating_add(count.saturating_mul(3))
                .saturating_add(body_bytes),
        ),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ReserveError {
    /// Pourcentage hors de 0 à [`MAX_ROUTINE_RESERVE_PERCENT`].
    #[error("réserve Routine de {0} %, de 0 à {MAX_ROUTINE_RESERVE_PERCENT} permise")]
    OutOfRange(u8),
}

/// Part minimale du débit d'un lien réservée à `Routine`, en pourcentage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoutineReserve(u8);

impl RoutineReserve {
    /// Réserve par défaut : 5 %.
    pub const DEFAULT: Self = Self(5);
    /// Réserve nulle : priorité stricte sans part garantie à `Routine`.
    pub const NONE: Self = Self(0);

    /// Construit une réserve de 0 à [`MAX_ROUTINE_RESERVE_PERCENT`] pour cent.
    ///
    /// # Errors
    ///
    /// [`ReserveError::OutOfRange`] au-delà du maximum.
    pub fn new(percent: u8) -> Result<Self, ReserveError> {
        if percent > MAX_ROUTINE_RESERVE_PERCENT {
            return Err(ReserveError::OutOfRange(percent));
        }
        Ok(Self(percent))
    }

    #[must_use]
    pub fn percent(self) -> u8 {
        self.0
    }
}

impl Default for RoutineReserve {
    fn default() -> Self {
        Self::DEFAULT
    }
}

fn item_tag(item: &Outgoing) -> Option<u8> {
    match item {
        Outgoing::Operation { .. } => Some(TYPE_ENVELOPE),
        Outgoing::ParentRequest { .. } => Some(TYPE_PARENTS_REQUEST),
        Outgoing::CustodyAck { .. } => Some(TYPE_CUSTODY_ACK),
        Outgoing::NameHint { .. } => Some(TYPE_NAME_HINT),
        Outgoing::Sync { .. } => Some(TYPE_SYNC),
        _ => None,
    }
}

fn item_body(item: &Outgoing) -> &[u8] {
    match item {
        Outgoing::Operation { bytes, .. }
        | Outgoing::CustodyAck { bytes, .. }
        | Outgoing::ParentRequest { bytes, .. }
        | Outgoing::NameHint { bytes, .. }
        | Outgoing::Sync { bytes, .. } => bytes.as_slice(),
        _ => &[],
    }
}

fn obs_entity(item: &Outgoing) -> Option<&EntityName> {
    match item {
        Outgoing::Operation { meta, .. } if meta.class == DataClass::Obs => Some(&meta.entity),
        _ => None,
    }
}

fn is_operation_id(item: &Outgoing, id: &OpId) -> bool {
    matches!(item, Outgoing::Operation { meta, .. } if meta.id == *id)
}

fn fits_budget(item: &Outgoing, budget_bytes: usize) -> bool {
    item_body(item).len().saturating_add(1) <= budget_bytes
}

/// Ordonnanceur d'un lien : une file par priorité, priorité stricte, réserve `Routine`,
/// héritage de priorité et coalescence des `obs`. Une opération déjà en file, ou une réponse ou
/// une demande de mêmes octets, n'y entre pas une seconde fois ; des réponses ou des demandes qui
/// diffèrent d'un octet s'y accumulent, et la file n'a pas de capacité.
#[derive(Debug, Clone)]
pub struct LinkScheduler {
    reserve: RoutineReserve,
    flash: VecDeque<Outgoing>,
    immediate: VecDeque<Outgoing>,
    routine: VecDeque<Outgoing>,
    debt: i64,
    oversized_dropped: u64,
    last_was_reserve: bool,
}

impl LinkScheduler {
    #[must_use]
    pub fn new(reserve: RoutineReserve) -> Self {
        Self {
            reserve,
            flash: VecDeque::new(),
            immediate: VecDeque::new(),
            routine: VecDeque::new(),
            debt: 0,
            oversized_dropped: 0,
            last_was_reserve: false,
        }
    }

    /// Éléments retirés de la file par `next_frame` parce que leur trame simple dépasse le
    /// budget reçu ; ils ne bloquent pas les éléments suivants.
    #[must_use]
    pub fn oversized_dropped(&self) -> u64 {
        self.oversized_dropped
    }

    fn queue(&self, priority: Priority) -> &VecDeque<Outgoing> {
        match priority {
            Priority::Flash => &self.flash,
            Priority::Immediate => &self.immediate,
            Priority::Routine => &self.routine,
        }
    }

    fn queue_mut(&mut self, priority: Priority) -> &mut VecDeque<Outgoing> {
        match priority {
            Priority::Flash => &mut self.flash,
            Priority::Immediate => &mut self.immediate,
            Priority::Routine => &mut self.routine,
        }
    }

    fn has_high_priority(&self) -> bool {
        !self.flash.is_empty() || !self.immediate.is_empty()
    }

    /// Vrai si la réserve `Routine` prendrait la trame suivante à un `Flash` ou `Immediate`.
    fn reserve_due(&self) -> bool {
        !self.routine.is_empty() && self.debt > 0 && !self.last_was_reserve
    }

    fn replace_obs_in_place(
        &mut self,
        priority: Priority,
        entity: &EntityName,
        item: Outgoing,
    ) -> Option<Outgoing> {
        for other in [Priority::Flash, Priority::Immediate, Priority::Routine] {
            if other != priority {
                self.queue_mut(other)
                    .retain(|existing| obs_entity(existing) != Some(entity));
            }
        }
        if let Some(slot) = self
            .queue_mut(priority)
            .iter_mut()
            .find(|existing| obs_entity(existing) == Some(entity))
        {
            *slot = item;
            return None;
        }
        Some(item)
    }

    /// Une opération déjà en file n'y entre pas une seconde fois : sa priorité monte s'il le
    /// faut, et elle prend les octets les plus récents, encodés pour le budget actuel. Rend
    /// `item` s'il reste à mettre en file.
    fn merge_with_queued(&mut self, priority: Priority, item: Outgoing) -> Option<Outgoing> {
        let (meta, bytes) = match item {
            Outgoing::Operation { meta, bytes } => (meta, bytes),
            other => return self.merge_identical(priority, other),
        };
        let Some(from) = self.find_priority(&meta.id) else {
            return Some(Outgoing::Operation { meta, bytes });
        };
        self.promote(&meta.id, priority);
        let held = self
            .queue_mut(from.max(priority))
            .iter_mut()
            .find(|held| is_operation_id(held, &meta.id));
        if let Some(Outgoing::Operation { bytes: held, .. }) = held {
            *held = bytes;
        }
        None
    }

    /// Une réponse ou une demande de mêmes octets qu'une autre en file n'y entre pas : la plus
    /// haute priorité des deux l'emporte, à la fin de sa file si elle monte. Les accusés de garde
    /// ne sont pas concernés.
    fn merge_identical(&mut self, priority: Priority, item: Outgoing) -> Option<Outgoing> {
        if !matches!(
            item,
            Outgoing::Sync { .. } | Outgoing::ParentRequest { .. } | Outgoing::NameHint { .. }
        ) {
            return Some(item);
        }
        let same = |held: &Outgoing| {
            item_tag(held) == item_tag(&item) && item_body(held) == item_body(&item)
        };
        let found = [Priority::Flash, Priority::Immediate, Priority::Routine]
            .into_iter()
            .find_map(|from| {
                let at = self.queue(from).iter().position(same)?;
                Some((from, at))
            });
        let Some((from, at)) = found else {
            return Some(item);
        };
        if from < priority {
            self.queue_mut(from).remove(at);
            self.queue_mut(priority).push_back(item);
        }
        None
    }

    fn find_priority(&self, id: &OpId) -> Option<Priority> {
        if self.flash.iter().any(|item| is_operation_id(item, id)) {
            Some(Priority::Flash)
        } else if self.immediate.iter().any(|item| is_operation_id(item, id)) {
            Some(Priority::Immediate)
        } else if self.routine.iter().any(|item| is_operation_id(item, id)) {
            Some(Priority::Routine)
        } else {
            None
        }
    }

    fn take_priority(&mut self, id: &OpId, from: Priority) -> Option<Outgoing> {
        let queue = self.queue_mut(from);
        let position = queue.iter().position(|item| is_operation_id(item, id))?;
        queue.remove(position)
    }

    fn plan_queue(
        &self,
        priority: Priority,
        budget_bytes: usize,
        counts: &mut Counts,
        stopped: &mut bool,
    ) {
        for item in self.queue(priority).iter() {
            if *stopped {
                return;
            }
            if item_tag(item).is_none() {
                continue;
            }
            let body_len = item_body(item).len();
            let new_count = counts.total.saturating_add(1);
            if new_count > MAX_COMPOSITE_ITEMS {
                *stopped = true;
                return;
            }
            if new_count > 1 && (counts.has_oversized || u16::try_from(body_len).is_err()) {
                *stopped = true;
                return;
            }
            if new_count == 1 && u16::try_from(body_len).is_err() {
                counts.has_oversized = true;
            }
            let new_body = counts.body_bytes.saturating_add(body_len);
            let Some(size) = frame_wire_len(new_count, new_body) else {
                *stopped = true;
                return;
            };
            if size > budget_bytes {
                *stopped = true;
                return;
            }
            counts.total = new_count;
            counts.body_bytes = new_body;
            counts.add(priority);
        }
    }

    fn pop_selected(&mut self, counts: Counts) -> Vec<Outgoing> {
        let mut selected = Vec::with_capacity(counts.total);
        for (priority, count) in counts.pairs() {
            for _ in 0..count {
                if let Some(item) = self.queue_mut(priority).pop_front() {
                    selected.push(item);
                }
            }
        }
        selected
    }

    fn encode_frame(selected: &[Outgoing]) -> Option<Frame> {
        if let [only] = selected {
            let tag = item_tag(only)?;
            let body = item_body(only);
            let mut bytes = Vec::with_capacity(1_usize.saturating_add(body.len()));
            bytes.push(tag);
            bytes.extend_from_slice(body);
            return Some(Frame { bytes });
        }
        if selected.is_empty() {
            return None;
        }
        let mut bytes = vec![TYPE_COMPOSITE];
        for item in selected {
            let tag = item_tag(item)?;
            let body = item_body(item);
            let len = u16::try_from(body.len()).ok()?;
            bytes.push(tag);
            bytes.extend_from_slice(&len.to_be_bytes());
            bytes.extend_from_slice(body);
        }
        Some(Frame { bytes })
    }

    fn drop_oversized(&mut self, budget_bytes: usize) {
        let mut dropped = 0_u64;
        for queue in [&mut self.flash, &mut self.immediate, &mut self.routine] {
            let before = queue.len();
            queue.retain(|item| fits_budget(item, budget_bytes));
            let removed = before.saturating_sub(queue.len());
            dropped = dropped.saturating_add(u64::try_from(removed).unwrap_or(u64::MAX));
        }
        self.oversized_dropped = self.oversized_dropped.saturating_add(dropped);
    }

    fn account(
        &mut self,
        frame_bytes: usize,
        selected: &[Outgoing],
        high_pending: bool,
        routine_pending: bool,
    ) {
        let percent = self.reserve.percent();
        if percent == 0 {
            self.debt = 0;
            return;
        }
        if !high_pending || !routine_pending {
            self.debt = 0;
            return;
        }
        let mut routine_bytes = 0_usize;
        let composite = selected.len() > 1;
        for item in selected {
            if item.priority() == Priority::Routine {
                let body_len = item_body(item).len();
                let wire_len = if composite {
                    body_len.saturating_add(3)
                } else {
                    body_len.saturating_add(1)
                };
                routine_bytes = routine_bytes.saturating_add(wire_len);
            }
        }
        let high_bytes = frame_bytes.saturating_sub(routine_bytes);
        let high = i64::try_from(high_bytes).unwrap_or(i64::MAX);
        let routine = i64::try_from(routine_bytes).unwrap_or(i64::MAX);
        let added = high.saturating_mul(i64::from(percent));
        let paid = routine.saturating_mul(i64::from(100_u8.saturating_sub(percent)));
        self.debt = self.debt.saturating_add(added).saturating_sub(paid);
    }
}

impl Default for LinkScheduler {
    fn default() -> Self {
        Self::new(RoutineReserve::DEFAULT)
    }
}

#[derive(Default)]
struct Counts {
    total: usize,
    body_bytes: usize,
    flash: usize,
    immediate: usize,
    routine: usize,
    has_oversized: bool,
}

impl Counts {
    fn add(&mut self, priority: Priority) {
        match priority {
            Priority::Flash => self.flash = self.flash.saturating_add(1),
            Priority::Immediate => self.immediate = self.immediate.saturating_add(1),
            Priority::Routine => self.routine = self.routine.saturating_add(1),
        }
    }

    fn pairs(&self) -> [(Priority, usize); 3] {
        [
            (Priority::Flash, self.flash),
            (Priority::Immediate, self.immediate),
            (Priority::Routine, self.routine),
        ]
    }
}

impl Scheduler for LinkScheduler {
    fn next_frame_claimed(&self) -> bool {
        self.has_high_priority() || self.reserve_due()
    }

    fn enqueue(&mut self, item: Outgoing) {
        if item_tag(&item).is_none() {
            return;
        }
        let priority = item.priority();
        let Some(item) = self.merge_with_queued(priority, item) else {
            return;
        };
        let item = if let Some(entity) = obs_entity(&item).cloned() {
            let Some(item) = self.replace_obs_in_place(priority, &entity, item) else {
                return;
            };
            item
        } else {
            item
        };
        self.queue_mut(priority).push_back(item);
    }

    fn promote(&mut self, id: &OpId, to: Priority) {
        let Some(from) = self.find_priority(id) else {
            return;
        };
        if from >= to {
            return;
        }
        if let Some(item) = self.take_priority(id, from) {
            self.queue_mut(to).push_back(item);
        }
    }

    fn next_frame(&mut self, budget_bytes: usize) -> Option<Frame> {
        if budget_bytes == 0 {
            return None;
        }
        self.drop_oversized(budget_bytes);
        let high_pending = self.has_high_priority();
        let routine_pending = !self.routine.is_empty();
        let reserve_turn = high_pending && self.reserve_due();
        let mut counts = Counts::default();
        let mut stopped = false;
        if reserve_turn {
            self.plan_queue(Priority::Routine, budget_bytes, &mut counts, &mut stopped);
        } else {
            for priority in [Priority::Flash, Priority::Immediate, Priority::Routine] {
                if stopped {
                    break;
                }
                self.plan_queue(priority, budget_bytes, &mut counts, &mut stopped);
            }
        }
        if counts.total == 0 {
            return None;
        }
        let selected = self.pop_selected(counts);
        let frame = Self::encode_frame(&selected)?;
        self.account(frame.bytes.len(), &selected, high_pending, routine_pending);
        self.last_was_reserve = reserve_turn;
        Some(frame)
    }
}
