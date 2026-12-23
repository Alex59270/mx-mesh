//! Liaison simulée à sens unique : latence fixe et perte paramétrables.
//!
//! Déterministe : ne tire pas son propre aléa ; le temps (`now`) et le générateur viennent de
//! l'appelant.
#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;

/// Proportion en pour mille, de 0 à 1000.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Permille(u16);

const ALL: u16 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} pour mille, au plus {ALL} permis")]
pub struct PermilleError(pub u16);

impl TryFrom<u16> for Permille {
    type Error = PermilleError;

    fn try_from(value: u16) -> Result<Self, Self::Error> {
        if value > ALL {
            return Err(PermilleError(value));
        }
        Ok(Self(value))
    }
}

impl Permille {
    #[must_use]
    pub const fn get(self) -> u16 {
        self.0
    }
}

/// Source d'aléa fournie par l'appelant.
pub trait Random {
    fn next_u64(&mut self) -> u64;
}

/// SplitMix64 : générateur déterministe d'état 64 bits, tout entier déterminé par sa graine.
#[derive(Debug, Clone)]
pub struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    #[must_use]
    pub const fn new(seed: u64) -> Self {
        Self { state: seed }
    }
}

impl Random for SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinkParams {
    pub latency: Millis,
    pub loss: Permille,
}

/// Sort d'une trame confiée à la liaison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Sent {
    /// Livrable à partir de cet instant.
    Queued(Millis),
    Lost,
    /// Refusée : la file de service était pleine.
    Dropped,
}

/// Canal à deux états de Gilbert-Elliott, piloté par le temps : à chaque milliseconde écoulée,
/// l'état change avec la probabilité `1 / durée moyenne` (une durée nulle vaut 1 ms), donc la
/// durée des rafales ne dépend ni du débit ni du nombre de trames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GilbertElliott {
    pub mean_good: Millis,
    pub mean_bad: Millis,
    pub loss_good: Permille,
    pub loss_bad: Permille,
}

#[derive(Debug, Clone)]
struct Burst {
    config: GilbertElliott,
    bad: bool,
    cursor: u64,
    transitions: SplitMix64,
    losses: SplitMix64,
}

impl Burst {
    fn lost_at(&mut self, at: u64) -> bool {
        while self.cursor < at {
            self.cursor = self.cursor.saturating_add(1);
            let mean = if self.bad {
                self.config.mean_bad.0
            } else {
                self.config.mean_good.0
            };
            if self.transitions.next_u64().checked_rem(mean.max(1)) == Some(0) {
                self.bad = !self.bad;
            }
        }
        let loss = if self.bad {
            self.config.loss_bad
        } else {
            self.config.loss_good
        };
        let draw = self
            .losses
            .next_u64()
            .checked_rem(u64::from(ALL))
            .unwrap_or(0);
        draw < u64::from(loss.get())
    }
}

/// Réglages d'un lien dégradé ; le défaut reproduit le lien de [`SimLink::new`].
#[derive(Debug, Clone, Default)]
pub struct LinkProfile {
    rate_bps: Option<NonZeroU64>,
    queue_bytes: Option<usize>,
    burst: Option<(GilbertElliott, u64)>,
}

impl LinkProfile {
    /// Débit en bits par seconde ; sans lui, la sérialisation est instantanée.
    #[must_use]
    pub fn rate_bps(mut self, rate: NonZeroU64) -> Self {
        self.rate_bps = Some(rate);
        self
    }

    /// Remplace la perte de Bernoulli par `channel`, avec son propre aléa tiré de `seed` : le
    /// générateur de l'appelant n'est plus consulté.
    #[must_use]
    pub fn burst_loss(mut self, channel: GilbertElliott, seed: u64) -> Self {
        self.burst = Some((channel, seed));
        self
    }

    /// Borne de la file de service, en octets : trames acceptées dont la sérialisation n'est pas
    /// terminée, celle en cours comprise. Une trame plus grande que la borne est toujours refusée.
    #[must_use]
    pub fn queue_bytes(mut self, limit: usize) -> Self {
        self.queue_bytes = Some(limit);
        self
    }
}

/// Liaison à sens unique ; la latence est fixe, donc l'ordre d'envoi est l'ordre de livraison.
///
/// Le temps de service est tenu en `ms × débit` (1 si le débit est libre) : l'occupation de
/// l'antenne s'additionne sans arrondi et seule la livraison est arrondie, par excès.
#[derive(Debug, Clone)]
pub struct SimLink {
    params: LinkParams,
    scale: u128,
    service_per_byte: u128,
    burst: Option<Burst>,
    queue_bytes: Option<usize>,
    backlog: VecDeque<(u128, usize)>,
    busy_until: u128,
    in_flight: VecDeque<(Millis, Frame)>,
}

impl SimLink {
    #[must_use]
    pub fn new(params: LinkParams) -> Self {
        Self::with_profile(params, LinkProfile::default())
    }

    #[must_use]
    pub fn with_profile(params: LinkParams, profile: LinkProfile) -> Self {
        Self {
            params,
            scale: profile.rate_bps.map_or(1, |rate| u128::from(rate.get())),
            service_per_byte: if profile.rate_bps.is_some() { 8_000 } else { 0 },
            burst: profile.burst.map(|(config, seed)| Burst {
                config,
                bad: false,
                cursor: 0,
                transitions: SplitMix64::new(seed),
                losses: SplitMix64::new(!seed),
            }),
            queue_bytes: profile.queue_bytes,
            backlog: VecDeque::new(),
            busy_until: 0,
            in_flight: VecDeque::new(),
        }
    }

    /// Confie `frame` à la liaison à l'instant `now`. Tire exactement un nombre de `rng` ; la
    /// trame est perdue si `tirage % 1000` est inférieur à la perte en pour mille.
    pub fn send(&mut self, now: Millis, frame: Frame, rng: &mut impl Random) -> Sent {
        let draw = match self.burst {
            Some(_) => 0,
            None => rng.next_u64().checked_rem(u64::from(ALL)).unwrap_or(0),
        };
        let now_scaled = u128::from(now.0).saturating_mul(self.scale);
        while self
            .backlog
            .front()
            .is_some_and(|(end, _)| *end <= now_scaled)
        {
            self.backlog.pop_front();
        }
        let len = frame.bytes.len();
        let queued: usize = self.backlog.iter().map(|(_, bytes)| bytes).sum();
        if self
            .queue_bytes
            .is_some_and(|limit| queued.saturating_add(len) > limit)
        {
            return Sent::Dropped;
        }
        let start = self.busy_until.max(now_scaled);
        let service = u128::try_from(len)
            .unwrap_or(u128::MAX)
            .saturating_mul(self.service_per_byte);
        let end = start.saturating_add(service);
        self.busy_until = end;
        self.backlog.push_back((end, len));
        let lost = match &mut self.burst {
            Some(burst) => {
                burst.lost_at(u64::try_from(start.div_euclid(self.scale)).unwrap_or(u64::MAX))
            }
            None => draw < u64::from(self.params.loss.get()),
        };
        if lost {
            return Sent::Lost;
        }
        let served = u64::try_from(end.div_ceil(self.scale)).unwrap_or(u64::MAX);
        let at = Millis(served.saturating_add(self.params.latency.0));
        self.in_flight.push_back((at, frame));
        Sent::Queued(at)
    }

    /// Instant de la prochaine livraison.
    #[must_use]
    pub fn next_delivery(&self) -> Option<Millis> {
        self.in_flight.front().map(|(at, _)| *at)
    }

    /// Retire et rend, dans l'ordre d'envoi, les trames livrables à `now`.
    pub fn deliver_due(&mut self, now: Millis) -> Vec<Frame> {
        let mut due = Vec::new();
        while self.in_flight.front().is_some_and(|(at, _)| *at <= now) {
            if let Some((_, frame)) = self.in_flight.pop_front() {
                due.push(frame);
            }
        }
        due
    }
}
