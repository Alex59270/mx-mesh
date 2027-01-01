use alloc::collections::BTreeMap;
use core::num::NonZeroUsize;

use mx_core::{Hlc, Millis, PublicKey, UnixMillis};

const MS_SHIFT: u32 = 16;

/// Écart par défaut à partir duquel des accusés de garde datés avant l'opération qu'ils accusent
/// font juger l'horloge locale en avance : 6 h.
pub const DEFAULT_CLOCK_EARLY_THRESHOLD: Millis = Millis(21_600_000);

/// Écart maximal entre deux gardiens pour que leurs accusés concordent : 1 h.
pub const DEFAULT_CLOCK_EARLY_CONCORDANCE: Millis = Millis(3_600_000);

/// Écart maximal entre deux auteurs pour que leurs opérations futures concordent : 100 s.
pub const DEFAULT_CLOCK_LATE_CONCORDANCE: Millis = Millis(100_000);

/// Durée de vie d'une preuve de pair : 24 h de temps monotone.
pub const DEFAULT_CLOCK_EVIDENCE_TTL: Millis = Millis(86_400_000);

/// Écart toléré entre l'horloge murale et le temps monotone, avant le terme proportionnel au
/// temps écoulé : 1 s.
pub const DEFAULT_CLOCK_JUMP_TOLERANCE: Millis = Millis(1_000);

const DEFAULT_EVIDENCE_CAPACITY: NonZeroUsize = match NonZeroUsize::new(16) {
    Some(capacity) => capacity,
    None => NonZeroUsize::MIN,
};

const DEFAULT_HOLDOVER_EXIT_TICKS: NonZeroUsize = match NonZeroUsize::new(3) {
    Some(ticks) => ticks,
    None => NonZeroUsize::MIN,
};

/// Réglages du garde-fou d'horloge physique locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ClockGuardConfig {
    /// Plancher de l'horloge au démarrage : l'horloge locale ne démarre jamais en dessous. Date de
    /// construction du binaire, fournie par l'hôte ; 0 : aucun plancher.
    pub build_epoch: UnixMillis,
    /// Écart toléré entre l'horloge murale et le temps monotone entre deux événements datés,
    /// auquel s'ajoute un millième du temps écoulé.
    pub jump_tolerance: Millis,
    /// `Tick` consécutifs où l'horloge murale suit le temps monotone avant de sortir du *holdover*.
    /// Seuls les `Tick` comptent, pas les autres événements datés. Après un saut (`Jump`), elle
    /// doit être revenue au temps dérivé du monotone ; après un démarrage sous le plancher
    /// (`BelowFloor`), elle doit seulement suivre le monotone en restant au-dessus du plancher et
    /// de l'HLC local, au plafond de tirage près.
    pub holdover_exit_ticks: NonZeroUsize,
    /// Avance d'une opération d'un pair sur l'heure locale au-delà de laquelle elle prouve une
    /// horloge locale en retard ; `None` : la fenêtre des `obs` (`max_clock_drift`).
    pub late_threshold: Option<Millis>,
    /// Écart maximal entre deux auteurs pour que leurs opérations futures concordent.
    pub late_concordance: Millis,
    /// Écart entre une opération de ce nœud et l'accusé daté avant elle au-delà duquel l'accusé
    /// prouve une horloge locale en avance.
    pub early_threshold: Millis,
    /// Écart maximal entre deux gardiens pour que leurs accusés concordent.
    pub early_concordance: Millis,
    /// Nombre maximal d'auteurs dont une preuve est retenue, par sens.
    pub evidence_capacity: NonZeroUsize,
    /// Temps monotone au bout duquel une preuve est oubliée.
    pub evidence_ttl: Millis,
}

impl Default for ClockGuardConfig {
    fn default() -> Self {
        Self {
            build_epoch: UnixMillis(0),
            jump_tolerance: DEFAULT_CLOCK_JUMP_TOLERANCE,
            holdover_exit_ticks: DEFAULT_HOLDOVER_EXIT_TICKS,
            late_threshold: None,
            late_concordance: DEFAULT_CLOCK_LATE_CONCORDANCE,
            early_threshold: DEFAULT_CLOCK_EARLY_THRESHOLD,
            early_concordance: DEFAULT_CLOCK_EARLY_CONCORDANCE,
            evidence_capacity: DEFAULT_EVIDENCE_CAPACITY,
            evidence_ttl: DEFAULT_CLOCK_EVIDENCE_TTL,
        }
    }
}

/// Instant de l'hôte : le temps Unix et le temps local monotone lus ensemble, au même moment.
///
/// L'hôte fournit un temps monotone qui ne recule jamais et qui **continue pendant la mise en
/// veille** (sous Linux `CLOCK_BOOTTIME`, pas `CLOCK_MONOTONIC`). Sinon une veille d'une heure
/// ressemble à un saut d'une heure du temps Unix, et le nœud reste en *holdover* avec une heure
/// de retard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostTime {
    pub unix: UnixMillis,
    pub monotonic: Millis,
}

impl HostTime {
    #[must_use]
    pub const fn new(unix: UnixMillis, monotonic: Millis) -> Self {
        Self { unix, monotonic }
    }
}

/// Diagnostic d'une horloge physique locale qui ne tient pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClockFault {
    /// Au premier événement daté, l'horloge murale est sous le plancher : le plus grand de la date
    /// de construction et de l'HLC de la dernière opération locale.
    BelowFloor { wall: UnixMillis, floor: UnixMillis },
    /// Entre deux événements datés, l'horloge murale n'a pas avancé comme le temps monotone ;
    /// `deviation_ms` est l'écart signé (positif : saut en avant).
    Jump { deviation_ms: i64 },
    /// Au moins deux auteurs autorisés datent des opérations au-delà de l'heure locale de plus du
    /// seuil : l'horloge locale retarde d'environ `offset_ms`.
    LocalLate { offset_ms: u64 },
    /// Au moins deux gardiens ont accusé des opérations de ce nœud à une date antérieure de plus
    /// du seuil à leur HLC : l'horloge locale avance d'environ `offset_ms`.
    LocalEarly { offset_ms: u64 },
}

#[derive(Debug, Clone, Copy)]
struct Reference {
    wall: UnixMillis,
    mono: Millis,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    offset_ms: u64,
    seen: Millis,
    order: u64,
}

/// Preuves causales d'un sens, une par auteur, en nombre borné.
#[derive(Debug)]
struct Evidence {
    entries: BTreeMap<PublicKey, Entry>,
    next_order: u64,
    reported: bool,
    concordance: u64,
}

impl Evidence {
    fn new(concordance: Millis) -> Self {
        Self {
            entries: BTreeMap::new(),
            next_order: 0,
            reported: false,
            concordance: concordance.0,
        }
    }

    fn record(
        &mut self,
        who: PublicKey,
        offset_ms: u64,
        seen: Millis,
        capacity: NonZeroUsize,
    ) -> Option<u64> {
        self.next_order = self.next_order.wrapping_add(1);
        self.entries.insert(
            who,
            Entry {
                offset_ms,
                seen,
                order: self.next_order,
            },
        );
        while self.entries.len() > capacity.get() {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.order)
                .map(|(key, _)| *key);
            match oldest {
                Some(key) => self.entries.remove(&key),
                None => break,
            };
        }
        self.settle()
    }

    fn expire(&mut self, now: Millis, ttl: Millis) {
        self.entries
            .retain(|_, entry| entry.seen.0.saturating_add(ttl.0) >= now.0);
        self.settle();
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.reported = false;
    }

    /// Le plus petit écart sur lequel deux auteurs s'accordent, une fois par défaut constaté.
    fn settle(&mut self) -> Option<u64> {
        let agreed = self.agreed();
        match (agreed, self.reported) {
            (Some(offset), false) => {
                self.reported = true;
                Some(offset)
            }
            (None, _) => {
                self.reported = false;
                None
            }
            (Some(_), true) => None,
        }
    }

    fn agreed(&self) -> Option<u64> {
        let mut offsets: alloc::vec::Vec<u64> =
            self.entries.values().map(|entry| entry.offset_ms).collect();
        mx_core::sort::sort(&mut offsets);
        offsets.windows(2).find_map(|pair| match pair {
            [low, high] if high.saturating_sub(*low) <= self.concordance => Some(*low),
            _ => None,
        })
    }
}

/// `at` déplacé de `shift`, borné à `0` et `u64::MAX`. Un instant `0`, immédiat, reste `0` : une
/// échéance échue ne repart jamais dans le futur.
pub(crate) fn shifted(at: UnixMillis, shift: i128) -> UnixMillis {
    if at.0 == 0 {
        return at;
    }
    let moved = i128::from(at.0).saturating_add(shift);
    UnixMillis(u64::try_from(moved.max(0)).unwrap_or(u64::MAX))
}

fn hlc_ms(hlc: Hlc) -> u64 {
    hlc.to_raw() >> MS_SHIFT
}

/// Garde-fou de l'horloge physique locale : plancher au démarrage, *holdover* contre les sauts
/// de l'horloge murale, preuves causales des pairs.
#[derive(Debug)]
pub(crate) struct ClockGuard {
    config: ClockGuardConfig,
    pull_ms: u64,
    late_threshold: u64,
    floor_ms: u64,
    reference: Option<Reference>,
    previous: Option<Reference>,
    last_mono: Millis,
    last_wall: UnixMillis,
    holdover: bool,
    after_jump: bool,
    steady: usize,
    shift: i128,
    late: Evidence,
    early: Evidence,
}

impl ClockGuard {
    pub(crate) fn new(config: ClockGuardConfig, pull_ms: u64, max_drift_ms: u64) -> Self {
        Self {
            config,
            pull_ms,
            late_threshold: config
                .late_threshold
                .map_or(max_drift_ms, |threshold| threshold.0),
            floor_ms: 0,
            reference: None,
            previous: None,
            last_mono: Millis(0),
            last_wall: UnixMillis(0),
            holdover: false,
            after_jump: false,
            steady: 0,
            shift: 0,
            late: Evidence::new(config.late_concordance),
            early: Evidence::new(config.early_concordance),
        }
    }

    pub(crate) fn set_floor(&mut self, floor: Hlc) {
        self.floor_ms = hlc_ms(floor);
    }

    /// Temps monotone du dernier événement daté ; il ne recule jamais.
    pub(crate) fn monotonic(&self) -> Millis {
        self.last_mono
    }

    /// Temps physique du dernier événement daté.
    pub(crate) fn last_physical(&self) -> UnixMillis {
        self.physical(self.last_wall)
    }

    pub(crate) fn in_holdover(&self) -> bool {
        self.holdover
    }

    pub(crate) fn evidence_len(&self) -> usize {
        self.late.len().saturating_add(self.early.len())
    }

    /// L'hôte confirme l'heure murale `now` : le *holdover* prend fin, quel que soit le sens de la
    /// correction, et les preuves retenues sont oubliées.
    pub(crate) fn confirm(&mut self, now: UnixMillis, mono: Millis) {
        let mono = Millis(mono.0.max(self.last_mono.0));
        self.shift = self.shift.saturating_add(self.gap_to(now, mono));
        let reference = Reference { wall: now, mono };
        self.reference = Some(reference);
        self.previous = Some(reference);
        self.last_mono = mono;
        self.last_wall = now;
        self.leave_holdover();
    }

    /// Écart du temps physique que la correction vient d'introduire, depuis le dernier appel : le
    /// nouveau temps physique moins l'ancien, lus au même temps monotone. Le moteur déplace de cet
    /// écart toute échéance armée avant. Nul tant que rien n'a été daté.
    pub(crate) fn take_shift(&mut self) -> i128 {
        core::mem::take(&mut self.shift)
    }

    /// `now` moins le temps physique que le moteur aurait lu au temps monotone `mono` sans
    /// correction : dérivé du monotone pendant un *holdover*, sinon la dernière heure murale
    /// avancée du temps monotone écoulé depuis.
    fn gap_to(&self, now: UnixMillis, mono: Millis) -> i128 {
        let Some(reference) = self.reference else {
            return 0;
        };
        let before = if self.holdover {
            reference
                .wall
                .0
                .saturating_add(mono.0.saturating_sub(reference.mono.0))
        } else {
            self.last_wall
                .0
                .saturating_add(mono.0.saturating_sub(self.last_mono.0))
        };
        i128::from(now.0).saturating_sub(i128::from(before))
    }

    fn leave_holdover(&mut self) {
        self.holdover = false;
        self.after_jump = false;
        self.steady = 0;
        self.late.clear();
        self.early.clear();
    }

    /// Temps physique que le moteur utilise à la place de `now`, une fois l'événement observé.
    pub(crate) fn physical(&self, now: UnixMillis) -> UnixMillis {
        match self.reference {
            Some(reference) if self.holdover => UnixMillis(
                reference
                    .wall
                    .0
                    .saturating_add(self.last_mono.0.saturating_sub(reference.mono.0)),
            ),
            _ => now,
        }
    }

    /// Lit `physical`, un instant du temps physique du moteur, dans l'horloge murale brute que
    /// l'hôte a lue au dernier événement daté : on lui ajoute l'écart entre cette lecture et le
    /// temps physique du même instant, nul hors *holdover*. Un instant échu (`physical` au plus
    /// égal au temps physique courant) reste au plus égal à la lecture, donc échu pour l'hôte ; le
    /// résultat est borné à `0` et `u64::MAX`.
    pub(crate) fn to_wall(&self, physical: UnixMillis) -> UnixMillis {
        let here = self.physical(self.last_wall);
        let shifted = i128::from(physical.0)
            .saturating_add(i128::from(self.last_wall.0))
            .saturating_sub(i128::from(here.0));
        UnixMillis(u64::try_from(shifted.max(0)).unwrap_or(u64::MAX))
    }

    fn allowed(&self, elapsed_ms: u64) -> u64 {
        self.config
            .jump_tolerance
            .0
            .saturating_add(elapsed_ms / 1_000)
    }

    fn deviation(now: UnixMillis, mono: Millis, since: Reference) -> i128 {
        let wall = i128::from(now.0).saturating_sub(i128::from(since.wall.0));
        let monotonic = i128::from(mono.0.saturating_sub(since.mono.0));
        wall.saturating_sub(monotonic)
    }

    /// Un `Tick` : contrôle le saut, fait avancer la sortie du *holdover* et rend le défaut
    /// constaté, une fois par entrée en *holdover*. `clock` est l'HLC local.
    pub(crate) fn tick(&mut self, now: UnixMillis, mono: Millis, clock: Hlc) -> Option<ClockFault> {
        let fault = self.observe(now, mono, Some(hlc_ms(clock)));
        self.late.expire(self.last_mono, self.config.evidence_ttl);
        self.early.expire(self.last_mono, self.config.evidence_ttl);
        fault
    }

    /// Un événement daté autre que `Tick` : contrôle le saut avant que le moteur ne date quoi que
    /// ce soit, sans faire avancer la sortie du *holdover*.
    pub(crate) fn event(&mut self, now: UnixMillis, mono: Millis) -> Option<ClockFault> {
        self.observe(now, mono, None)
    }

    fn observe(
        &mut self,
        now: UnixMillis,
        mono: Millis,
        exit_clock_ms: Option<u64>,
    ) -> Option<ClockFault> {
        let mono = Millis(mono.0.max(self.last_mono.0));
        let was_holdover = self.holdover;
        let fault = match self.reference {
            None => self.first_observation(now, mono),
            Some(reference) if !self.holdover => self.healthy_observation(now, mono, reference),
            Some(_) => {
                if let Some(clock_ms) = exit_clock_ms {
                    self.holdover_tick(now, mono, clock_ms);
                }
                None
            }
        };
        if exit_clock_ms.is_some() || !was_holdover {
            self.previous = Some(Reference { wall: now, mono });
        }
        self.last_mono = mono;
        self.last_wall = now;
        fault
    }

    fn first_observation(&mut self, now: UnixMillis, mono: Millis) -> Option<ClockFault> {
        let slack = self.pull_ms.saturating_add(self.config.jump_tolerance.0);
        if now.0.saturating_add(slack) < self.floor_ms {
            self.reference = Some(Reference {
                wall: UnixMillis(self.floor_ms),
                mono,
            });
            self.holdover = true;
            self.steady = 0;
            return Some(ClockFault::BelowFloor {
                wall: now,
                floor: UnixMillis(self.floor_ms),
            });
        }
        self.reference = Some(Reference { wall: now, mono });
        None
    }

    fn healthy_observation(
        &mut self,
        now: UnixMillis,
        mono: Millis,
        reference: Reference,
    ) -> Option<ClockFault> {
        let deviation = Self::deviation(now, mono, reference);
        let allowed = self.allowed(mono.0.saturating_sub(reference.mono.0));
        if deviation.unsigned_abs() > u128::from(allowed) {
            self.holdover = true;
            self.after_jump = true;
            self.steady = 0;
            return Some(ClockFault::Jump {
                deviation_ms: i64::try_from(
                    deviation.clamp(i128::from(i64::MIN), i128::from(i64::MAX)),
                )
                .unwrap_or_default(),
            });
        }
        self.reference = Some(Reference { wall: now, mono });
        None
    }

    fn holdover_tick(&mut self, now: UnixMillis, mono: Millis, clock_ms: u64) {
        let (Some(previous), Some(reference)) = (self.previous, self.reference) else {
            return;
        };
        let steady = if self.after_jump {
            let elapsed = mono.0.saturating_sub(reference.mono.0);
            Self::deviation(now, mono, reference).unsigned_abs()
                <= u128::from(self.allowed(elapsed))
        } else {
            let elapsed = mono.0.saturating_sub(previous.mono.0);
            let floor = self.floor_ms.max(clock_ms.saturating_sub(self.pull_ms));
            Self::deviation(now, mono, previous).unsigned_abs() <= u128::from(self.allowed(elapsed))
                && now.0 >= floor
        };
        self.steady = if steady {
            self.steady.saturating_add(1)
        } else {
            0
        };
        if self.steady >= self.config.holdover_exit_ticks.get() {
            self.shift = self.shift.saturating_add(self.gap_to(now, mono));
            self.leave_holdover();
            self.reference = Some(Reference { wall: now, mono });
        }
    }

    /// Une opération d'un auteur autorisé, datée de `hlc`, reçue à l'heure locale `physical`.
    pub(crate) fn observe_op(
        &mut self,
        author: PublicKey,
        hlc: Hlc,
        physical: UnixMillis,
    ) -> Option<ClockFault> {
        let ahead = hlc_ms(hlc).saturating_sub(physical.0);
        if ahead <= self.late_threshold {
            return None;
        }
        self.late
            .record(author, ahead, self.last_mono, self.config.evidence_capacity)
            .map(|offset_ms| ClockFault::LocalLate { offset_ms })
    }

    /// L'accusé, de HLC `ack`, d'une opération de ce nœud datée de `op` par le gardien `guardian`.
    pub(crate) fn observe_ack(
        &mut self,
        guardian: PublicKey,
        op: Hlc,
        ack: Hlc,
        physical: UnixMillis,
    ) -> Option<ClockFault> {
        if hlc_ms(op) > physical.0.saturating_add(self.pull_ms) {
            return None;
        }
        let gap = hlc_ms(op).saturating_sub(hlc_ms(ack));
        if gap <= self.config.early_threshold.0 {
            return None;
        }
        self.early
            .record(guardian, gap, self.last_mono, self.config.evidence_capacity)
            .map(|offset_ms| ClockFault::LocalEarly { offset_ms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PULL: u64 = 5_000;
    const DRIFT: u64 = 600_000;
    const SLACK: u64 = PULL + 1_000;

    fn guard() -> ClockGuard {
        ClockGuard::new(ClockGuardConfig::default(), PULL, DRIFT)
    }

    fn guard_with(configure: impl FnOnce(&mut ClockGuardConfig)) -> ClockGuard {
        let mut config = ClockGuardConfig::default();
        configure(&mut config);
        ClockGuard::new(config, PULL, DRIFT)
    }

    fn key(byte: u8) -> PublicKey {
        PublicKey([byte; 32])
    }

    fn at(ms: u64) -> Hlc {
        Hlc::from_raw(ms << MS_SHIFT)
    }

    fn started(wall: u64) -> ClockGuard {
        let mut guard = guard();
        assert_eq!(
            guard.tick(UnixMillis(wall), Millis(0), Hlc::default()),
            None
        );
        guard
    }

    #[test]
    fn the_first_dated_event_of_any_kind_is_checked_against_the_floor() {
        let floor = 1_000_000;
        let mut guard = guard();
        guard.set_floor(at(floor));
        assert_eq!(
            guard.event(UnixMillis(floor - SLACK - 1), Millis(0)),
            Some(ClockFault::BelowFloor {
                wall: UnixMillis(floor - SLACK - 1),
                floor: UnixMillis(floor)
            })
        );
        assert_eq!(guard.physical(UnixMillis(0)), UnixMillis(floor));
        let mut inside = self::guard();
        inside.set_floor(at(floor));
        assert_eq!(inside.event(UnixMillis(floor - SLACK), Millis(0)), None);
        assert!(!inside.in_holdover());
    }

    #[test]
    fn the_first_observation_is_a_fault_only_beyond_the_pull_cap_and_the_tolerance_below_the_floor()
    {
        let floor = 1_000_000;
        let mut inside = guard();
        inside.set_floor(at(floor));
        assert_eq!(
            inside.tick(UnixMillis(floor - SLACK), Millis(0), at(floor)),
            None
        );
        assert!(!inside.in_holdover());
        let mut outside = guard();
        outside.set_floor(at(floor));
        assert_eq!(
            outside.tick(UnixMillis(floor - SLACK - 1), Millis(0), at(floor)),
            Some(ClockFault::BelowFloor {
                wall: UnixMillis(floor - SLACK - 1),
                floor: UnixMillis(floor)
            })
        );
        assert!(outside.in_holdover());
        assert_eq!(outside.physical(UnixMillis(0)), UnixMillis(floor));
    }

    #[test]
    fn the_allowed_deviation_is_the_tolerance_plus_a_thousandth_of_the_elapsed_time() {
        for (elapsed, allowed) in [(0_u64, 1_000_u64), (1_000, 1_001), (2_000_000, 3_000)] {
            for (extra, faulty) in [(0, false), (1, true)] {
                let mut early = started(10_000_000);
                let wall = 10_000_000 + elapsed + allowed + extra;
                let verdict = early.tick(UnixMillis(wall), Millis(elapsed), Hlc::default());
                assert_eq!(verdict.is_some(), faulty, "{elapsed} {allowed} {extra}");
                let mut late = started(10_000_000);
                let wall = 10_000_000 + elapsed;
                let verdict = late.tick(
                    UnixMillis(wall - allowed - extra),
                    Millis(elapsed),
                    Hlc::default(),
                );
                assert_eq!(
                    verdict.is_some(),
                    faulty,
                    "recul {elapsed} {allowed} {extra}"
                );
            }
        }
    }

    #[test]
    fn the_deviation_is_signed_and_saturates() {
        let mut forward = started(0);
        assert_eq!(
            forward.tick(UnixMillis(5_000), Millis(1_000), Hlc::default()),
            Some(ClockFault::Jump {
                deviation_ms: 4_000
            })
        );
        let mut backward = started(1_000_000);
        assert_eq!(
            backward.tick(UnixMillis(0), Millis(1_000), Hlc::default()),
            Some(ClockFault::Jump {
                deviation_ms: -1_001_000
            })
        );
        let mut huge = started(0);
        assert_eq!(
            huge.tick(UnixMillis(u64::MAX), Millis(0), Hlc::default()),
            Some(ClockFault::Jump {
                deviation_ms: i64::MAX
            })
        );
        let mut tiny = started(u64::MAX);
        assert_eq!(
            tiny.tick(UnixMillis(0), Millis(u64::MAX), Hlc::default()),
            Some(ClockFault::Jump {
                deviation_ms: i64::MIN
            })
        );
    }

    #[test]
    fn a_monotonic_time_that_goes_back_is_held_at_its_last_value() {
        let mut guard = started(1_000_000);
        assert_eq!(
            guard.tick(UnixMillis(1_001_000), Millis(1_000), Hlc::default()),
            None
        );
        assert_eq!(
            guard.tick(UnixMillis(1_001_000), Millis(10), Hlc::default()),
            None
        );
        assert!(!guard.in_holdover());
    }

    #[test]
    fn during_holdover_the_physical_time_follows_the_monotonic_time_from_the_last_sane_reference() {
        let mut guard = started(1_000_000);
        guard.tick(UnixMillis(1_001_000), Millis(1_000), Hlc::default());
        let jump = guard.tick(UnixMillis(9_000_000), Millis(1_500), Hlc::default());
        assert!(jump.is_some());
        assert_eq!(guard.physical(UnixMillis(0)), UnixMillis(1_001_500));
        assert_eq!(
            guard.tick(UnixMillis(9_000_500), Millis(2_000), Hlc::default()),
            None
        );
        assert_eq!(guard.physical(UnixMillis(0)), UnixMillis(1_002_000));
    }

    fn after_a_jump(configure: impl FnOnce(&mut ClockGuardConfig)) -> ClockGuard {
        let mut guard = guard_with(configure);
        guard.tick(UnixMillis(1_000_000), Millis(0), Hlc::default());
        assert!(guard
            .tick(UnixMillis(9_000_000), Millis(1_000), Hlc::default())
            .is_some());
        guard
    }

    fn tick_back(guard: &mut ClockGuard, step: u64, extra: u64) {
        guard.tick(
            UnixMillis(1_000_000 + step * 1_000 + extra),
            Millis(step * 1_000),
            Hlc::default(),
        );
    }

    #[test]
    fn holdover_after_a_jump_ends_after_the_configured_number_of_ticks_back_on_the_derived_time() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
        });
        tick_back(&mut guard, 2, 0);
        assert!(guard.in_holdover());
        tick_back(&mut guard, 3, 0);
        assert!(!guard.in_holdover());
        assert_eq!(guard.physical(UnixMillis(7)), UnixMillis(7));
    }

    #[test]
    fn a_tick_off_the_derived_time_restarts_the_count() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
        });
        tick_back(&mut guard, 2, 0);
        tick_back(&mut guard, 3, 1_004);
        tick_back(&mut guard, 4, 0);
        assert!(guard.in_holdover());
        tick_back(&mut guard, 5, 0);
        assert!(!guard.in_holdover());
    }

    #[test]
    fn a_tick_exactly_as_far_from_the_derived_time_as_allowed_is_steady() {
        let config = |config: &mut ClockGuardConfig| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        };
        let mut at_the_limit = after_a_jump(config);
        tick_back(&mut at_the_limit, 2, 1_002);
        assert!(!at_the_limit.in_holdover());
        let mut beyond = after_a_jump(config);
        tick_back(&mut beyond, 2, 1_003);
        assert!(beyond.in_holdover());
        let mut behind = after_a_jump(config);
        behind.tick(
            UnixMillis(1_000_000 + 2_000 - 1_002),
            Millis(2_000),
            Hlc::default(),
        );
        assert!(!behind.in_holdover());
    }

    #[test]
    fn holdover_below_the_floor_does_not_end_while_the_wall_clock_is_below_the_floor_or_the_local_hlc(
    ) {
        let mut guard = guard_with(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        guard.set_floor(at(9_000_000));
        assert!(guard
            .tick(UnixMillis(1_000), Millis(0), at(30_000_000))
            .is_some());
        guard.tick(UnixMillis(2_000), Millis(1_000), at(30_000_000));
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(9_001_000), Millis(2_000), at(30_000_000));
        guard.tick(UnixMillis(9_002_000), Millis(3_000), at(30_000_000));
        assert!(guard.in_holdover());
        let needed = 30_000_000 - PULL;
        guard.tick(UnixMillis(needed - 1_000), Millis(4_000), at(30_000_000));
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(needed), Millis(5_000), at(30_000_000));
        assert!(!guard.in_holdover());
    }

    #[test]
    fn holdover_does_not_end_below_the_boot_floor_even_when_the_clock_is_low() {
        let mut guard = guard_with(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        guard.set_floor(at(5_000_000));
        guard.tick(UnixMillis(10), Millis(0), Hlc::default());
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(1_010), Millis(1_000), Hlc::default());
        assert!(guard.in_holdover());
    }

    #[test]
    fn exiting_holdover_forgets_the_evidence_and_rearms_the_report() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        let here = UnixMillis(guard.physical(UnixMillis(0)).0);
        let ahead = Hlc::from_raw((here.0 + 30_000_000) << MS_SHIFT);
        assert_eq!(guard.observe_op(key(1), ahead, here), None);
        assert!(guard.observe_op(key(2), ahead, here).is_some());
        assert_eq!(guard.evidence_len(), 2);
        tick_back(&mut guard, 2, 0);
        assert!(!guard.in_holdover());
        assert_eq!(guard.evidence_len(), 0);
    }

    #[test]
    fn an_author_counts_only_strictly_beyond_the_threshold() {
        let threshold = DRIFT;
        let mut guard = guard();
        let now = UnixMillis(1_000);
        assert_eq!(guard.observe_op(key(1), at(1_000 + threshold), now), None);
        assert_eq!(guard.observe_op(key(2), at(1_000 + threshold), now), None);
        assert_eq!(guard.evidence_len(), 0);
        assert_eq!(guard.observe_op(key(1), at(1_001 + threshold), now), None);
        assert_eq!(
            guard.observe_op(key(2), at(1_001 + threshold), now),
            Some(ClockFault::LocalLate {
                offset_ms: threshold + 1
            })
        );
    }

    #[test]
    fn a_guardian_counts_only_strictly_beyond_the_threshold() {
        let threshold = DEFAULT_CLOCK_EARLY_THRESHOLD.0;
        let mut guard = guard();
        let op = at(10_000_000_000);
        assert_eq!(
            guard.observe_ack(
                key(1),
                op,
                at(10_000_000_000 - threshold),
                UnixMillis(10_000_000_000)
            ),
            None
        );
        assert_eq!(
            guard.observe_ack(
                key(2),
                op,
                at(10_000_000_000 - threshold),
                UnixMillis(10_000_000_000)
            ),
            None
        );
        assert_eq!(guard.evidence_len(), 0);
        assert_eq!(
            guard.observe_ack(
                key(1),
                op,
                at(10_000_000_000 - threshold - 1),
                UnixMillis(10_000_000_000)
            ),
            None
        );
        assert_eq!(
            guard.observe_ack(
                key(2),
                op,
                at(10_000_000_000 - threshold - 1),
                UnixMillis(10_000_000_000)
            ),
            Some(ClockFault::LocalEarly {
                offset_ms: threshold + 1
            })
        );
        assert_eq!(
            guard.observe_ack(key(3), op, at(0), UnixMillis(10_000_000_000)),
            None
        );
    }

    #[test]
    fn two_authors_agree_up_to_the_concordance_and_not_beyond() {
        let concordance = DEFAULT_CLOCK_LATE_CONCORDANCE.0;
        let base = DRIFT + 1;
        let now = UnixMillis(0);
        let mut agreeing = guard();
        assert_eq!(agreeing.observe_op(key(1), at(base), now), None);
        assert_eq!(
            agreeing.observe_op(key(2), at(base + concordance), now),
            Some(ClockFault::LocalLate { offset_ms: base })
        );
        let mut apart = guard();
        apart.observe_op(key(1), at(base), now);
        assert_eq!(
            apart.observe_op(key(2), at(base + concordance + 1), now),
            None
        );
    }

    #[test]
    fn the_report_rearms_once_the_agreement_is_gone_and_returns_with_a_new_one() {
        let base = DRIFT + 1;
        let now = UnixMillis(0);
        let mut guard = guard_with(|config| {
            config.evidence_capacity = NonZeroUsize::new(2).expect("non nul");
        });
        guard.observe_op(key(1), at(base), now);
        assert!(guard.observe_op(key(2), at(base), now).is_some());
        assert_eq!(guard.observe_op(key(3), at(base), now), None);
        assert_eq!(guard.evidence_len(), 2);
        assert_eq!(guard.observe_op(key(2), at(base * 4), now), None);
        assert_eq!(guard.observe_op(key(3), at(base * 8), now), None);
        assert!(guard.observe_op(key(2), at(base * 8), now).is_some());
    }

    #[test]
    fn the_oldest_author_is_evicted_first_and_an_updated_one_becomes_the_newest() {
        let base = DRIFT + 1;
        let apart = base + 2 * DEFAULT_CLOCK_LATE_CONCORDANCE.0;
        let now = UnixMillis(0);
        let mut guard = guard_with(|config| {
            config.evidence_capacity = NonZeroUsize::new(2).expect("non nul");
        });
        guard.observe_op(key(1), at(base), now);
        guard.observe_op(key(2), at(apart), now);
        guard.observe_op(key(1), at(base), now);
        assert_eq!(
            guard.observe_op(key(3), at(base), now),
            Some(ClockFault::LocalLate { offset_ms: base })
        );
        assert_eq!(guard.evidence_len(), 2);
    }

    #[test]
    fn evidence_lives_for_the_ttl_of_monotonic_time_and_no_longer() {
        let base = DRIFT + 1;
        let ttl = 1_000;
        let mut guard = guard_with(|config| config.evidence_ttl = Millis(ttl));
        guard.tick(UnixMillis(5_000_000), Millis(100), Hlc::default());
        guard.observe_op(key(1), at(5_000_000 + base), UnixMillis(5_000_000));
        guard.tick(
            UnixMillis(5_000_000 + ttl),
            Millis(100 + ttl),
            Hlc::default(),
        );
        assert_eq!(guard.evidence_len(), 1);
        guard.tick(
            UnixMillis(5_000_000 + ttl + 1),
            Millis(100 + ttl + 1),
            Hlc::default(),
        );
        assert_eq!(guard.evidence_len(), 0);
    }

    #[test]
    fn an_ack_of_an_operation_beyond_the_pull_cap_ahead_of_the_physical_time_is_no_evidence() {
        let early = DEFAULT_CLOCK_EARLY_THRESHOLD.0 + 1;
        let mut guard = guard();
        let physical = UnixMillis(100 * early);
        let beyond = at(physical.0 + PULL + 1);
        let within = at(physical.0 + PULL);
        for author in [1, 2] {
            assert_eq!(
                guard.observe_ack(key(author), beyond, at(0), physical),
                None
            );
        }
        assert_eq!(guard.evidence_len(), 0);
        assert_eq!(guard.observe_ack(key(1), within, at(0), physical), None);
        assert!(guard.observe_ack(key(2), within, at(0), physical).is_some());
    }

    #[test]
    fn after_a_jump_only_the_return_of_the_wall_clock_ends_holdover() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
        });
        for step in 2..40 {
            guard.tick(
                UnixMillis(9_000_000 + step * 1_000),
                Millis(step * 1_000),
                Hlc::default(),
            );
        }
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(1_040_000), Millis(40_000), Hlc::default());
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(1_041_000), Millis(41_000), Hlc::default());
        assert!(!guard.in_holdover());
    }

    #[test]
    fn the_physical_time_is_read_in_the_host_wall_clock_shifted_by_the_holdover_gap() {
        let healthy = started(1_000_000);
        assert_eq!(healthy.to_wall(UnixMillis(1_234)), UnixMillis(1_234));
        let mut forward = started(1_000_000);
        forward.tick(UnixMillis(9_001_500), Millis(1_500), Hlc::default());
        assert_eq!(forward.physical(UnixMillis(0)), UnixMillis(1_001_500));
        assert_eq!(
            forward.to_wall(UnixMillis(1_006_500)),
            UnixMillis(9_006_500)
        );
        assert_eq!(
            forward.to_wall(UnixMillis(1_001_500)),
            UnixMillis(9_001_500)
        );
        let mut backward = started(9_000_000);
        backward.tick(UnixMillis(1_001_500), Millis(1_500), Hlc::default());
        assert_eq!(
            backward.to_wall(UnixMillis(9_006_500)),
            UnixMillis(1_006_500)
        );
        assert_eq!(
            backward.to_wall(UnixMillis(9_001_500)),
            UnixMillis(1_001_500)
        );
    }

    #[test]
    fn an_immediate_instant_stays_due_and_the_shift_saturates() {
        let mut forward = started(1_000_000);
        forward.tick(UnixMillis(9_001_500), Millis(1_500), Hlc::default());
        let immediate = forward.to_wall(UnixMillis(0));
        assert_eq!(immediate, UnixMillis(8_000_000));
        assert!(immediate <= UnixMillis(9_001_500));
        let mut backward = started(9_000_000);
        backward.tick(UnixMillis(1_001_500), Millis(1_500), Hlc::default());
        assert_eq!(backward.to_wall(UnixMillis(0)), UnixMillis(0));
        assert_eq!(backward.to_wall(UnixMillis(1_000)), UnixMillis(0));
        assert_eq!(forward.to_wall(UnixMillis(u64::MAX)), UnixMillis(u64::MAX));
    }

    #[test]
    fn a_dated_event_other_than_a_tick_moves_the_wall_reading_during_holdover() {
        let mut guard = started(1_000_000);
        guard.tick(UnixMillis(9_001_500), Millis(1_500), Hlc::default());
        guard.event(UnixMillis(9_002_000), Millis(2_000));
        assert_eq!(guard.to_wall(UnixMillis(1_002_000)), UnixMillis(9_002_000));
        guard.confirm(UnixMillis(5_000), Millis(3_000));
        assert_eq!(guard.to_wall(UnixMillis(1_002_000)), UnixMillis(1_002_000));
    }

    #[test]
    fn a_confirmation_ends_holdover_and_clears_the_evidence() {
        let mut guard = after_a_jump(|_| {});
        let here = guard.physical(UnixMillis(0));
        let ahead = at(here.0 + 30_000_000);
        guard.observe_op(key(1), ahead, here);
        assert_eq!(guard.evidence_len(), 1);
        guard.confirm(UnixMillis(5), Millis(2_000));
        assert!(!guard.in_holdover());
        assert_eq!(guard.evidence_len(), 0);
        assert_eq!(guard.physical(UnixMillis(7)), UnixMillis(7));
    }

    #[test]
    fn both_directions_are_kept_apart_and_have_their_own_thresholds() {
        let late = DRIFT + 1;
        let early = DEFAULT_CLOCK_EARLY_THRESHOLD.0 + 1;
        let mut guard = guard();
        guard.observe_op(key(1), at(late), UnixMillis(0));
        guard.observe_ack(key(2), at(early), at(0), UnixMillis(10_000_000_000));
        assert_eq!(guard.evidence_len(), 2);
        assert!(matches!(
            guard.observe_op(key(3), at(late), UnixMillis(0)),
            Some(ClockFault::LocalLate { .. })
        ));
        assert!(matches!(
            guard.observe_ack(key(4), at(early), at(0), UnixMillis(10_000_000_000)),
            Some(ClockFault::LocalEarly { .. })
        ));
        assert_eq!(
            guard.observe_ack(key(5), at(late), at(0), UnixMillis(10_000_000_000)),
            None
        );
    }

    #[test]
    fn an_explicit_late_threshold_replaces_the_obs_window() {
        let mut explicit = guard_with(|config| config.late_threshold = Some(Millis(1_000)));
        let now = UnixMillis(0);
        assert_eq!(explicit.observe_op(key(1), at(1_001), now), None);
        assert!(explicit.observe_op(key(2), at(1_001), now).is_some());
        let mut default = guard();
        assert_eq!(default.observe_op(key(1), at(1_001), now), None);
        assert_eq!(default.observe_op(key(2), at(1_001), now), None);
    }

    #[test]
    fn a_confirmation_reports_the_gap_between_the_new_and_the_old_physical_time_at_the_same_monotonic_time(
    ) {
        let mut holdover = after_a_jump(|_| {});
        assert_eq!(holdover.physical(UnixMillis(0)), UnixMillis(1_001_000));
        holdover.confirm(UnixMillis(5_000_000), Millis(2_000));
        assert_eq!(holdover.take_shift(), 3_998_000);
        assert_eq!(holdover.take_shift(), 0);
        let mut back = after_a_jump(|_| {});
        back.confirm(UnixMillis(500), Millis(2_000));
        assert_eq!(back.take_shift(), -1_001_500);

        let mut healthy = started(1_000_000);
        healthy.confirm(UnixMillis(7_000_000), Millis(1_000));
        assert_eq!(healthy.take_shift(), 5_999_000);
        let mut slow = started(1_000_000);
        slow.confirm(UnixMillis(1_000_900), Millis(1_000));
        assert_eq!(slow.take_shift(), -100);

        let mut unstarted = guard();
        unstarted.confirm(UnixMillis(7_000_000), Millis(1_000));
        assert_eq!(unstarted.take_shift(), 0);
    }

    #[test]
    fn leaving_holdover_by_itself_reports_the_gap_to_the_derived_time_only_at_the_exit() {
        for gap in [300_i64, -300] {
            let mut guard = after_a_jump(|config| {
                config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
            });
            let tick = |guard: &mut ClockGuard, step: u64| {
                let wall = (1_000_000 + step * 1_000).saturating_add_signed(gap);
                guard.tick(UnixMillis(wall), Millis(step * 1_000), Hlc::default());
            };
            tick(&mut guard, 2);
            assert!(guard.in_holdover());
            assert_eq!(guard.take_shift(), 0);
            tick(&mut guard, 3);
            assert!(!guard.in_holdover());
            assert_eq!(guard.take_shift(), i128::from(gap));
        }
    }

    #[test]
    fn shifting_an_instant_is_signed_bounded_and_leaves_the_immediate_instant_alone() {
        assert_eq!(shifted(UnixMillis(10), 5), UnixMillis(15));
        assert_eq!(shifted(UnixMillis(10), -3), UnixMillis(7));
        assert_eq!(shifted(UnixMillis(10), -10), UnixMillis(0));
        assert_eq!(shifted(UnixMillis(10), -11), UnixMillis(0));
        assert_eq!(shifted(UnixMillis(0), 5), UnixMillis(0));
        assert_eq!(shifted(UnixMillis(u64::MAX - 1), 1), UnixMillis(u64::MAX));
        assert_eq!(shifted(UnixMillis(u64::MAX - 1), 2), UnixMillis(u64::MAX));
        assert_eq!(shifted(UnixMillis(100), i128::MIN), UnixMillis(0));
        assert_eq!(shifted(UnixMillis(100), i128::MAX), UnixMillis(u64::MAX));
    }
}
