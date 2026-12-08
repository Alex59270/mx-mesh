//! Liaison simulée à sens unique : latence fixe et perte paramétrables.
//!
//! Déterministe : ne tire pas son propre aléa ; le temps (`now`) et le générateur viennent de
//! l'appelant.
#![forbid(unsafe_code)]

use std::collections::VecDeque;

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
}

/// Liaison à sens unique ; la latence est fixe, donc l'ordre d'envoi est l'ordre de livraison.
#[derive(Debug, Clone)]
pub struct SimLink {
    params: LinkParams,
    in_flight: VecDeque<(Millis, Frame)>,
}

impl SimLink {
    #[must_use]
    pub fn new(params: LinkParams) -> Self {
        Self {
            params,
            in_flight: VecDeque::new(),
        }
    }

    /// Confie `frame` à la liaison à l'instant `now`. Tire exactement un nombre de `rng` ; la
    /// trame est perdue si `tirage % 1000` est inférieur à la perte en pour mille.
    pub fn send(&mut self, now: Millis, frame: Frame, rng: &mut impl Random) -> Sent {
        let draw = rng.next_u64().checked_rem(u64::from(ALL)).unwrap_or(0);
        if draw < u64::from(self.params.loss.get()) {
            return Sent::Lost;
        }
        let at = Millis(now.0.saturating_add(self.params.latency.0));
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
