//! Liaison simulée à sens unique : latence fixe et perte paramétrables, plus un profil de lien
//! dégradé (débit, file bornée, rafales, fenêtres, charge concurrente). Des liaisons peuvent
//! partager un canal radio à l'alternat, à débit fixe ([`Channel`]) ou LoRa ([`LoraChannel`]).
//!
//! Déterministe : le temps (`now`) vient de l'appelant, ainsi que le générateur de la perte de
//! Bernoulli ; en mode rafales, la liaison tient ses propres générateurs, fixés par la graine du
//! profil.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, VecDeque};
use std::num::NonZeroU64;

use mx_core::Millis;
use mx_ports::Frame;

mod channel;
mod lora;
mod repetition;

pub use channel::{Channel, ChannelError, Emission, Station};
pub use lora::{
    HopLimit, HopLimitError, Lora, LoraChannel, LoraPreset, Micros, Path, PathId, RadioUsage,
    SealingError, Transmission, TransmissionKind, MAX_PAYLOAD, QUOTA_PER_HOUR,
};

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
    /// Acceptée par un canal partagé, en attente de son tour : son sort est rendu par
    /// [`Channel::start`].
    Waiting,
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
    fn advance_to(&mut self, at: u64) {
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
    }

    /// Tire la perte d'une trame émise sur les millisecondes `start..=last` : elle subit
    /// `loss_bad` si le canal a été mauvais à l'une d'elles. Le canal ne recule jamais : une
    /// milliseconde déjà parcourue n'est pas relue.
    fn lost_over(&mut self, start: u64, last: u64) -> bool {
        self.advance_to(start);
        let mut bad_any = self.bad;
        while self.cursor < last {
            self.advance_to(self.cursor.saturating_add(1));
            bad_any |= self.bad;
        }
        let loss = if bad_any {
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

/// Intervalle `[start, end)` pendant lequel le lien fonctionne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    start: Millis,
    end: Millis,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ProfileError {
    #[error("fenêtre vide ou inversée : de {start:?} à {end:?}")]
    EmptyWindow { start: Millis, end: Millis },
    #[error("la fenêtre ouverte en {start:?} chevauche la précédente ou la précède")]
    Overlap { start: Millis },
    #[error("la période de la charge concurrente est nulle")]
    ZeroPeriod,
}

impl Window {
    /// # Errors
    /// [`ProfileError::EmptyWindow`] si `end` n'est pas strictement après `start`.
    pub fn new(start: Millis, end: Millis) -> Result<Self, ProfileError> {
        if end.0 <= start.0 {
            return Err(ProfileError::EmptyWindow { start, end });
        }
        Ok(Self { start, end })
    }

    fn contains(self, at: u64) -> bool {
        self.start.0 <= at && at < self.end.0
    }
}

/// Charge concurrente : toutes les `period`, à partir de `period`, une trame étrangère de
/// `bytes` octets prend place dans la file du lien, bornée comme les trames de l'appelant. Sans
/// débit, elle est sans effet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrossTraffic {
    pub bytes: usize,
    pub period: Millis,
}

#[derive(Clone, Copy)]
struct Slot {
    start: u128,
    end: u128,
    cut: bool,
}

/// Trame confiée à un canal partagé, dont l'émission n'a pas commencé.
#[derive(Debug, Clone)]
struct Waiting {
    arrival: u64,
    /// Rang de soumission sur le canal.
    order: u64,
    draw: u64,
    frame: Frame,
}

enum Admission {
    Full,
    Closed,
    Slot(Slot),
}

/// Réglages d'un lien dégradé ; le défaut reproduit le lien de [`SimLink::new`].
#[derive(Debug, Clone, Default)]
pub struct LinkProfile {
    rate_bps: Option<NonZeroU64>,
    queue_bytes: Option<usize>,
    burst: Option<(GilbertElliott, u64)>,
    windows: Vec<Window>,
    cross: Option<CrossTraffic>,
    lora: Option<Lora>,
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

    /// Le lien ne fonctionne que dans ces fenêtres, triées et disjointes. Une trame dont la
    /// sérialisation n'a pas commencé attend l'ouverture suivante ; celle que la fermeture coupe,
    /// ou dont la livraison tombe hors fenêtre, est perdue.
    ///
    /// # Errors
    /// [`ProfileError::Overlap`] si une fenêtre commence avant la fin de la précédente.
    pub fn windows(mut self, windows: Vec<Window>) -> Result<Self, ProfileError> {
        if let Some(pair) = windows
            .windows(2)
            .find(|pair| pair[1].start.0 < pair[0].end.0)
        {
            return Err(ProfileError::Overlap {
                start: pair[1].start,
            });
        }
        self.windows = windows;
        Ok(self)
    }

    /// Ajoute une charge concurrente qui partage la file du lien.
    ///
    /// # Errors
    /// [`ProfileError::ZeroPeriod`] si la période est nulle.
    pub fn cross_traffic(mut self, cross: CrossTraffic) -> Result<Self, ProfileError> {
        if cross.period.0 == 0 {
            return Err(ProfileError::ZeroPeriod);
        }
        self.cross = Some(cross);
        Ok(self)
    }

    /// Lien radio : le temps de service d'une trame est le temps d'antenne de son paquet LoRa.
    /// Le quota et la rediffusion sont ceux d'un [`LoraChannel`] ; [`SimLink::send`] n'en
    /// applique aucun.
    #[must_use]
    pub fn lora(mut self, radio: Lora) -> Self {
        self.lora = Some(radio);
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

/// Liaison à sens unique ; la latence est fixe, donc l'ordre d'envoi est l'ordre de livraison,
/// sauf sur un [`LoraChannel`], où une répétition arrive à son propre instant.
///
/// Le temps de service est tenu en `ms × débit` (1 si le débit est libre, 1 000 en radio) : l'occupation de
/// l'antenne s'additionne sans arrondi et seule la livraison est arrondie, par excès.
#[derive(Debug, Clone)]
pub struct SimLink {
    params: LinkParams,
    scale: u128,
    service_per_byte: u128,
    lora: Option<Lora>,
    burst: Option<Burst>,
    windows: Vec<Window>,
    cross: Option<CrossTraffic>,
    next_cross: Option<u64>,
    queue_bytes: Option<usize>,
    backlog: VecDeque<(u128, usize)>,
    queued: u128,
    busy_until: u128,
    in_flight: VecDeque<(Millis, Frame)>,
    waiting: VecDeque<Waiting>,
    ready: BTreeMap<Millis, usize>,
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
            scale: match (profile.lora, profile.rate_bps) {
                (Some(_), _) => 1_000,
                (None, rate) => rate.map_or(1, |rate| u128::from(rate.get())),
            },
            lora: profile.lora,
            service_per_byte: if profile.rate_bps.is_some() { 8_000 } else { 0 },
            burst: profile.burst.map(|(config, seed)| Burst {
                config,
                bad: false,
                cursor: 0,
                transitions: SplitMix64::new(seed),
                losses: SplitMix64::new(!seed),
            }),
            next_cross: profile.cross.map(|cross| cross.period.0),
            cross: profile.cross,
            windows: profile.windows,
            queue_bytes: profile.queue_bytes,
            backlog: VecDeque::new(),
            queued: 0,
            busy_until: 0,
            in_flight: VecDeque::new(),
            waiting: VecDeque::new(),
            ready: BTreeMap::new(),
        }
    }

    /// Confie `frame` à la liaison à l'instant `now`, qui ne décroît pas d'un appel à l'autre.
    /// Sans perte en rafales, tire exactement un nombre de `rng` par trame, même refusée ; la
    /// trame est perdue si `tirage % 1000` est inférieur à la perte en pour mille.
    pub fn send(&mut self, now: Millis, frame: Frame, rng: &mut impl Random) -> Sent {
        let draw = self.loss_draw(rng);
        self.inject_cross(now.0);
        let len = frame.bytes.len();
        let slot = match self.admit(now.0, len) {
            Admission::Full => {
                self.note_ready(now, len);
                return Sent::Dropped;
            }
            Admission::Closed => {
                self.note_ready(now, len);
                return Sent::Lost;
            }
            Admission::Slot(slot) => slot,
        };
        self.serve(slot, draw, frame)
    }

    fn loss_draw(&self, rng: &mut impl Random) -> u64 {
        match self.burst {
            Some(_) => 0,
            None => rng.next_u64().checked_rem(u64::from(ALL)).unwrap_or(0),
        }
    }

    /// Sort d'une trame dont l'antenne est réservée par `slot`.
    fn serve(&mut self, slot: Slot, draw: u64, frame: Frame) -> Sent {
        let len = frame.bytes.len();
        let served = u64::try_from(slot.end.div_ceil(self.scale)).unwrap_or(u64::MAX);
        self.note_ready(Millis(served), len);
        let Some(at) = self.reception(&slot, draw) else {
            return Sent::Lost;
        };
        self.in_flight.push_back((at, frame));
        Sent::Queued(at)
    }

    /// Instant où le bout du lien reçoit ce qui occupe l'antenne pendant `slot`, `None` si la
    /// fenêtre ou le canal le lui fait perdre.
    fn reception(&mut self, slot: &Slot, draw: u64) -> Option<Millis> {
        let served = u64::try_from(slot.end.div_ceil(self.scale)).unwrap_or(u64::MAX);
        let at = Millis(served.saturating_add(self.params.latency.0));
        let open_at_delivery =
            self.windows.is_empty() || self.windows.iter().any(|w| w.contains(at.0));
        if slot.cut || !open_at_delivery {
            return None;
        }
        let lost = match &mut self.burst {
            Some(burst) => {
                let to_ms = |scaled: u128, up: bool| {
                    let ms = if up {
                        scaled.div_ceil(self.scale)
                    } else {
                        scaled.div_euclid(self.scale)
                    };
                    u64::try_from(ms).unwrap_or(u64::MAX)
                };
                let start = to_ms(slot.start, false);
                burst.lost_over(start, to_ms(slot.end, true).saturating_sub(1).max(start))
            }
            None => draw < u64::from(self.params.loss.get()),
        };
        (!lost).then_some(at)
    }

    fn admit(&mut self, arrival: u64, len: usize) -> Admission {
        let arrival_scaled = u128::from(arrival).saturating_mul(self.scale);
        self.forget_served(arrival_scaled);
        let Some(wanted) = self.room_for(len) else {
            return Admission::Full;
        };
        let Some(slot) = self.place(self.busy_until.max(arrival_scaled), len) else {
            return Admission::Closed;
        };
        self.queued = wanted;
        self.occupy(&slot, len);
        Admission::Slot(slot)
    }

    fn forget_served(&mut self, until: u128) {
        while self.backlog.front().is_some_and(|(end, _)| *end <= until) {
            if let Some((_, bytes)) = self.backlog.pop_front() {
                self.forget(bytes);
            }
        }
    }

    fn forget(&mut self, bytes: usize) {
        self.queued = self
            .queued
            .saturating_sub(u128::try_from(bytes).unwrap_or(u128::MAX));
    }

    /// Occupation de la file avec `len` octets de plus, `None` si la borne la refuse.
    fn room_for(&self, len: usize) -> Option<u128> {
        let wanted = self
            .queued
            .saturating_add(u128::try_from(len).unwrap_or(u128::MAX));
        let full = self
            .queue_bytes
            .is_some_and(|limit| wanted > u128::try_from(limit).unwrap_or(u128::MAX));
        (!full).then_some(wanted)
    }

    /// L'antenne occupée pendant `slot` tient dans une fenêtre.
    fn covers(&self, slot: &Slot) -> bool {
        self.windows.is_empty()
            || self.windows.iter().any(|w| {
                u128::from(w.start.0).saturating_mul(self.scale) <= slot.start
                    && slot.end <= u128::from(w.end.0).saturating_mul(self.scale)
            })
    }

    /// Range parmi les livraisons à venir, à son instant, une trame arrivée par un voisin.
    fn arrive(&mut self, at: Millis, frame: Frame) {
        let place = self.in_flight.partition_point(|(due, _)| *due <= at);
        self.in_flight.insert(place, (at, frame));
    }

    /// Premier instant à partir de `start` où une fenêtre est ouverte ; `start` sans fenêtre à
    /// venir, l'instant où perdre la trame.
    fn opening(&self, start: u128) -> u128 {
        self.windows
            .iter()
            .find(|w| u128::from(w.end.0).saturating_mul(self.scale) > start)
            .map_or(start, |w| {
                start.max(u128::from(w.start.0).saturating_mul(self.scale))
            })
    }

    /// Temps d'antenne de `len` octets à partir de `start` au plus tôt, `None` si plus aucune
    /// fenêtre ne s'ouvre.
    fn place(&self, mut start: u128, len: usize) -> Option<Slot> {
        let mut closing = u128::MAX;
        if !self.windows.is_empty() {
            let scale = self.scale;
            let open = self
                .windows
                .iter()
                .find(|w| u128::from(w.end.0).saturating_mul(scale) > start)?;
            start = start.max(u128::from(open.start.0).saturating_mul(scale));
            closing = u128::from(open.end.0).saturating_mul(scale);
        }
        let service = match self.lora {
            Some(radio) => u128::from(radio.airtime(len).0),
            None => u128::try_from(len)
                .unwrap_or(u128::MAX)
                .saturating_mul(self.service_per_byte),
        };
        let cut = start.saturating_add(service) > closing;
        let end = start.saturating_add(service).min(closing);
        Some(Slot { start, end, cut })
    }

    fn occupy(&mut self, slot: &Slot, len: usize) {
        self.busy_until = slot.end;
        self.backlog.push_back((slot.end, len));
    }

    fn inject_cross(&mut self, now: u64) {
        let Some(cross) = self.cross else { return };
        // une trame étrangère refusée (file pleine) ou coupée n'est signalée à personne
        if self.service_per_byte == 0 {
            return;
        }
        while let Some(arrival) = self.next_cross.filter(|arrival| *arrival <= now) {
            self.next_cross = arrival.checked_add(cross.period.0);
            self.admit(arrival, cross.bytes);
        }
    }

    fn note_ready(&mut self, at: Millis, bytes: usize) {
        if bytes == 0 {
            return;
        }
        let entry = self.ready.entry(at).or_insert(0);
        *entry = entry.saturating_add(bytes);
    }

    /// Instant de fin de sérialisation de la prochaine trame confiée à la liaison.
    #[must_use]
    pub fn next_ready(&self) -> Option<Millis> {
        self.ready.keys().next().copied()
    }

    /// Retire et rend le nombre d'octets dont la sérialisation est achevée à `now`.
    pub fn drain_ready(&mut self, now: Millis) -> usize {
        let mut total = 0_usize;
        while let Some((&at, _)) = self.ready.first_key_value() {
            if at > now {
                break;
            }
            if let Some(bytes) = self.ready.remove(&at) {
                total = total.saturating_add(bytes);
            }
        }
        total
    }

    /// Nombre de trames acceptées, pas encore livrées, celles qui attendent leur tour sur un
    /// canal comprises.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.in_flight.len().saturating_add(self.waiting.len())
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
