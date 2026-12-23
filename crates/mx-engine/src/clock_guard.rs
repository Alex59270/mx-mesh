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
    /// Écart toléré entre l'horloge murale et le temps monotone entre deux `Tick`, auquel
    /// s'ajoute un millième du temps écoulé.
    pub jump_tolerance: Millis,
    /// `Tick` consécutifs où l'horloge murale suit le temps monotone avant de sortir du *holdover*.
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

/// Diagnostic d'une horloge physique locale qui ne tient pas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ClockFault {
    /// Au premier `Tick`, l'horloge murale est sous le plancher : le plus grand de la date de
    /// construction et de l'HLC de la dernière opération locale.
    BelowFloor { wall: UnixMillis, floor: UnixMillis },
    /// Entre deux `Tick`, l'horloge murale n'a pas avancé comme le temps monotone ; `deviation_ms`
    /// est l'écart signé (positif : saut en avant).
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
        offsets.sort_unstable();
        offsets.windows(2).find_map(|pair| match pair {
            [low, high] if high.saturating_sub(*low) <= self.concordance => Some(*low),
            _ => None,
        })
    }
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
    holdover: bool,
    steady: usize,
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
            holdover: false,
            steady: 0,
            late: Evidence::new(config.late_concordance),
            early: Evidence::new(config.early_concordance),
        }
    }

    pub(crate) fn set_floor(&mut self, floor: Hlc) {
        self.floor_ms = hlc_ms(floor);
    }

    pub(crate) fn in_holdover(&self) -> bool {
        self.holdover
    }

    pub(crate) fn evidence_len(&self) -> usize {
        self.late
            .entries
            .len()
            .saturating_add(self.early.entries.len())
    }

    /// Temps physique que le moteur utilise à la place de `now`.
    pub(crate) fn physical(&self, now: UnixMillis) -> UnixMillis {
        match self.reference {
            Some(reference) if self.holdover => UnixMillis(
                reference
                    .wall
                    .0
                    .saturating_add(self.last_mono.0.saturating_sub(reference.mono.0)),
            ),
            Some(_) => now,
            None => UnixMillis(now.0.max(self.floor_ms)),
        }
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

    /// Un `Tick` : met à jour la référence ou le *holdover* et rend le défaut constaté, une fois
    /// par entrée en *holdover*. `clock_ms` est la partie en millisecondes de l'HLC local.
    pub(crate) fn tick(
        &mut self,
        now: UnixMillis,
        mono: Millis,
        clock_ms: u64,
    ) -> Option<ClockFault> {
        let mono = Millis(mono.0.max(self.last_mono.0));
        let fault = match self.reference {
            None => self.first_tick(now, mono),
            Some(reference) if !self.holdover => self.healthy_tick(now, mono, reference),
            Some(_) => {
                self.holdover_tick(now, mono, clock_ms);
                None
            }
        };
        self.previous = Some(Reference { wall: now, mono });
        self.last_mono = mono;
        self.late.expire(mono, self.config.evidence_ttl);
        self.early.expire(mono, self.config.evidence_ttl);
        fault
    }

    fn first_tick(&mut self, now: UnixMillis, mono: Millis) -> Option<ClockFault> {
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

    fn healthy_tick(
        &mut self,
        now: UnixMillis,
        mono: Millis,
        reference: Reference,
    ) -> Option<ClockFault> {
        let deviation = Self::deviation(now, mono, reference);
        let allowed = self.allowed(mono.0.saturating_sub(reference.mono.0));
        if deviation.unsigned_abs() > u128::from(allowed) {
            self.holdover = true;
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
        let Some(previous) = self.previous else {
            return;
        };
        let deviation = Self::deviation(now, mono, previous);
        let allowed = self.allowed(mono.0.saturating_sub(previous.mono.0));
        let steady = deviation.unsigned_abs() <= u128::from(allowed);
        let floor = self.floor_ms.max(clock_ms.saturating_sub(self.pull_ms));
        if steady && now.0 >= floor {
            self.steady = self.steady.saturating_add(1);
        } else {
            self.steady = 0;
        }
        if self.steady >= self.config.holdover_exit_ticks.get() {
            self.holdover = false;
            self.steady = 0;
            self.reference = Some(Reference { wall: now, mono });
            self.late.clear();
            self.early.clear();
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
    ) -> Option<ClockFault> {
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
        assert_eq!(guard.tick(UnixMillis(wall), Millis(0), 0), None);
        guard
    }

    #[test]
    fn before_the_first_tick_the_physical_time_is_never_below_the_floor() {
        let mut guard = guard();
        guard.set_floor(at(1_000));
        assert_eq!(guard.physical(UnixMillis(10)), UnixMillis(1_000));
        assert_eq!(guard.physical(UnixMillis(1_000)), UnixMillis(1_000));
        assert_eq!(guard.physical(UnixMillis(2_000)), UnixMillis(2_000));
    }

    #[test]
    fn the_first_tick_is_a_fault_only_beyond_the_pull_cap_and_the_tolerance_below_the_floor() {
        let floor = 1_000_000;
        let mut inside = guard();
        inside.set_floor(at(floor));
        assert_eq!(
            inside.tick(UnixMillis(floor - SLACK), Millis(0), floor),
            None
        );
        assert!(!inside.in_holdover());
        let mut outside = guard();
        outside.set_floor(at(floor));
        assert_eq!(
            outside.tick(UnixMillis(floor - SLACK - 1), Millis(0), floor),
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
                let verdict = early.tick(UnixMillis(wall), Millis(elapsed), 0);
                assert_eq!(verdict.is_some(), faulty, "{elapsed} {allowed} {extra}");
                let mut late = started(10_000_000);
                let wall = 10_000_000 + elapsed;
                let verdict = late.tick(UnixMillis(wall - allowed - extra), Millis(elapsed), 0);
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
            forward.tick(UnixMillis(5_000), Millis(1_000), 0),
            Some(ClockFault::Jump {
                deviation_ms: 4_000
            })
        );
        let mut backward = started(1_000_000);
        assert_eq!(
            backward.tick(UnixMillis(0), Millis(1_000), 0),
            Some(ClockFault::Jump {
                deviation_ms: -1_001_000
            })
        );
        let mut huge = started(0);
        assert_eq!(
            huge.tick(UnixMillis(u64::MAX), Millis(0), 0),
            Some(ClockFault::Jump {
                deviation_ms: i64::MAX
            })
        );
        let mut tiny = started(u64::MAX);
        assert_eq!(
            tiny.tick(UnixMillis(0), Millis(u64::MAX), 0),
            Some(ClockFault::Jump {
                deviation_ms: i64::MIN
            })
        );
    }

    #[test]
    fn a_monotonic_time_that_goes_back_is_held_at_its_last_value() {
        let mut guard = started(1_000_000);
        assert_eq!(guard.tick(UnixMillis(1_001_000), Millis(1_000), 0), None);
        assert_eq!(guard.tick(UnixMillis(1_001_000), Millis(10), 0), None);
        assert!(!guard.in_holdover());
    }

    #[test]
    fn during_holdover_the_physical_time_follows_the_monotonic_time_from_the_last_sane_reference() {
        let mut guard = started(1_000_000);
        guard.tick(UnixMillis(1_001_000), Millis(1_000), 0);
        let jump = guard.tick(UnixMillis(9_000_000), Millis(1_500), 0);
        assert!(jump.is_some());
        assert_eq!(guard.physical(UnixMillis(0)), UnixMillis(1_001_500));
        assert_eq!(guard.tick(UnixMillis(9_000_500), Millis(2_000), 0), None);
        assert_eq!(guard.physical(UnixMillis(0)), UnixMillis(1_002_000));
    }

    fn after_a_jump(configure: impl FnOnce(&mut ClockGuardConfig)) -> ClockGuard {
        let mut guard = guard_with(configure);
        guard.tick(UnixMillis(1_000_000), Millis(0), 0);
        assert!(guard
            .tick(UnixMillis(9_000_000), Millis(1_000), 0)
            .is_some());
        guard
    }

    #[test]
    fn holdover_ends_after_the_configured_number_of_steady_ticks() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
        });
        assert_eq!(guard.tick(UnixMillis(9_001_000), Millis(2_000), 0), None);
        assert!(guard.in_holdover());
        assert_eq!(guard.tick(UnixMillis(9_002_000), Millis(3_000), 0), None);
        assert!(!guard.in_holdover());
        assert_eq!(guard.physical(UnixMillis(7)), UnixMillis(7));
    }

    #[test]
    fn a_tick_that_is_not_steady_restarts_the_count() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(2).expect("non nul");
        });
        guard.tick(UnixMillis(9_001_000), Millis(2_000), 0);
        guard.tick(UnixMillis(9_001_000 + 1_000 + 1_002), Millis(3_000), 0);
        guard.tick(UnixMillis(9_004_002), Millis(4_000), 0);
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(9_005_002), Millis(5_000), 0);
        assert!(!guard.in_holdover());
    }

    #[test]
    fn a_tick_exactly_as_far_from_the_previous_one_as_allowed_is_steady() {
        let mut guard = after_a_jump(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        let steady = 9_000_000 + 1_000 + 1_000 + 1;
        guard.tick(UnixMillis(steady), Millis(2_000), 0);
        assert!(!guard.in_holdover());
    }

    #[test]
    fn holdover_does_not_end_while_the_wall_clock_is_below_the_floor_or_the_local_hlc() {
        let mut guard = guard_with(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        guard.set_floor(at(9_000_000));
        guard.tick(UnixMillis(9_000_000), Millis(0), 0);
        guard.tick(UnixMillis(20_000_000), Millis(1_000), 0);
        assert!(guard.in_holdover());
        assert_eq!(
            guard.tick(UnixMillis(20_001_000), Millis(2_000), 30_000_000),
            None
        );
        assert!(guard.in_holdover());
        let needed = 30_000_000 - PULL;
        guard.tick(UnixMillis(needed - 1_000), Millis(3_000), 30_000_000);
        guard.tick(UnixMillis(needed), Millis(4_000), 30_000_000);
        assert!(!guard.in_holdover());
    }

    #[test]
    fn holdover_does_not_end_below_the_boot_floor_even_when_the_clock_is_low() {
        let mut guard = guard_with(|config| {
            config.holdover_exit_ticks = NonZeroUsize::new(1).expect("non nul");
        });
        guard.set_floor(at(5_000_000));
        guard.tick(UnixMillis(10), Millis(0), 0);
        assert!(guard.in_holdover());
        guard.tick(UnixMillis(1_010), Millis(1_000), 0);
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
        guard.tick(UnixMillis(9_001_000), Millis(2_000), 0);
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
            guard.observe_ack(key(1), op, at(10_000_000_000 - threshold)),
            None
        );
        assert_eq!(
            guard.observe_ack(key(2), op, at(10_000_000_000 - threshold)),
            None
        );
        assert_eq!(guard.evidence_len(), 0);
        assert_eq!(
            guard.observe_ack(key(1), op, at(10_000_000_000 - threshold - 1)),
            None
        );
        assert_eq!(
            guard.observe_ack(key(2), op, at(10_000_000_000 - threshold - 1)),
            Some(ClockFault::LocalEarly {
                offset_ms: threshold + 1
            })
        );
        assert_eq!(guard.observe_ack(key(3), op, at(0)), None);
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
        guard.tick(UnixMillis(5_000_000), Millis(100), 0);
        guard.observe_op(key(1), at(5_000_000 + base), UnixMillis(5_000_000));
        guard.tick(UnixMillis(5_000_000 + ttl), Millis(100 + ttl), 0);
        assert_eq!(guard.evidence_len(), 1);
        guard.tick(UnixMillis(5_000_000 + ttl + 1), Millis(100 + ttl + 1), 0);
        assert_eq!(guard.evidence_len(), 0);
    }

    #[test]
    fn both_directions_are_kept_apart_and_have_their_own_thresholds() {
        let late = DRIFT + 1;
        let early = DEFAULT_CLOCK_EARLY_THRESHOLD.0 + 1;
        let mut guard = guard();
        guard.observe_op(key(1), at(late), UnixMillis(0));
        guard.observe_ack(key(2), at(early), at(0));
        assert_eq!(guard.evidence_len(), 2);
        assert!(matches!(
            guard.observe_op(key(3), at(late), UnixMillis(0)),
            Some(ClockFault::LocalLate { .. })
        ));
        assert!(matches!(
            guard.observe_ack(key(4), at(early), at(0)),
            Some(ClockFault::LocalEarly { .. })
        ));
        assert_eq!(guard.observe_ack(key(5), at(late), at(0)), None);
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
}
