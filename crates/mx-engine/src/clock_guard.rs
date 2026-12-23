use alloc::collections::BTreeMap;
use core::num::NonZeroUsize;

use mx_core::{Hlc, Millis, PublicKey, UnixMillis};

const MS_SHIFT: u32 = 16;

/// Écart par défaut, face aux pairs, à partir duquel l'horloge locale est jugée fautive : 6 h.
pub const DEFAULT_CLOCK_PEER_THRESHOLD: Millis = Millis(21_600_000);

/// Écart maximal entre deux pairs pour que leurs preuves soient concordantes : 1 h.
pub const DEFAULT_CLOCK_PEER_CONCORDANCE: Millis = Millis(3_600_000);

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
    /// Écart face aux pairs au-delà duquel une preuve compte.
    pub peer_threshold: Millis,
    /// Écart maximal entre deux preuves de pairs différents pour qu'elles s'accordent.
    pub peer_concordance: Millis,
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
            peer_threshold: DEFAULT_CLOCK_PEER_THRESHOLD,
            peer_concordance: DEFAULT_CLOCK_PEER_CONCORDANCE,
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
#[derive(Debug, Default)]
struct Evidence {
    entries: BTreeMap<PublicKey, Entry>,
    next_order: u64,
    reported: bool,
}

impl Evidence {
    fn record(
        &mut self,
        who: PublicKey,
        offset_ms: u64,
        seen: Millis,
        capacity: NonZeroUsize,
        concordance: u64,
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
        self.settle(concordance)
    }

    fn expire(&mut self, now: Millis, ttl: Millis, concordance: u64) {
        self.entries
            .retain(|_, entry| entry.seen.0.saturating_add(ttl.0) >= now.0);
        self.settle(concordance);
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.reported = false;
    }

    /// Le plus petit écart sur lequel deux auteurs s'accordent, une fois par défaut constaté.
    fn settle(&mut self, concordance: u64) -> Option<u64> {
        let agreed = self.agreed(concordance);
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

    fn agreed(&self, concordance: u64) -> Option<u64> {
        let mut offsets: alloc::vec::Vec<u64> =
            self.entries.values().map(|entry| entry.offset_ms).collect();
        offsets.sort_unstable();
        offsets.windows(2).find_map(|pair| match pair {
            [low, high] if high.saturating_sub(*low) <= concordance => Some(*low),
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
    pub(crate) fn new(config: ClockGuardConfig, pull_ms: u64) -> Self {
        Self {
            config,
            pull_ms,
            floor_ms: 0,
            reference: None,
            previous: None,
            last_mono: Millis(0),
            holdover: false,
            steady: 0,
            late: Evidence::default(),
            early: Evidence::default(),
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
        let concordance = self.config.peer_concordance.0;
        self.late
            .expire(mono, self.config.evidence_ttl, concordance);
        self.early
            .expire(mono, self.config.evidence_ttl, concordance);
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
                deviation_ms: i64::try_from(deviation).unwrap_or(if deviation < 0 {
                    i64::MIN
                } else {
                    i64::MAX
                }),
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
        if ahead <= self.config.peer_threshold.0 {
            return None;
        }
        self.late
            .record(
                author,
                ahead,
                self.last_mono,
                self.config.evidence_capacity,
                self.config.peer_concordance.0,
            )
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
        if gap <= self.config.peer_threshold.0 {
            return None;
        }
        self.early
            .record(
                guardian,
                gap,
                self.last_mono,
                self.config.evidence_capacity,
                self.config.peer_concordance.0,
            )
            .map(|offset_ms| ClockFault::LocalEarly { offset_ms })
    }
}
