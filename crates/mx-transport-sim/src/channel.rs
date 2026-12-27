use std::cmp::Ordering;

use mx_core::Millis;
use mx_ports::Frame;

use crate::{LinkProfile, Random, Sent, SimLink, Waiting};

/// Nœud qui émet sur un canal : l'unité du tourniquet, quel que soit le nombre de ses liens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Station(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ChannelError {
    #[error("un canal partagé demande un débit")]
    NoRate,
    #[error("la charge concurrente n'est pas simulée sur un canal partagé")]
    CrossTraffic,
    #[error("le débit d'un lien radio est celui de son préréglage")]
    RateOnRadio,
    #[error("le lien n'a pas le réglage radio du canal")]
    OtherRadio,
}

/// Début d'une émission sur le canal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Emission {
    /// Rang, dans la tranche passée à [`Channel::start`], du lien qui émet.
    pub position: usize,
    pub len: usize,
    /// [`Sent::Queued`] ou [`Sent::Lost`].
    pub sent: Sent,
}

/// Instant exact, en `scaled / scale` millisecondes.
#[derive(Debug, Clone, Copy)]
struct Instant {
    scaled: u128,
    scale: u128,
}

impl Instant {
    fn at(ms: u64) -> Self {
        Self {
            scaled: u128::from(ms),
            scale: 1,
        }
    }

    fn compare(self, other: Self) -> Ordering {
        self.scaled
            .saturating_mul(other.scale)
            .cmp(&other.scaled.saturating_mul(self.scale))
    }

    fn later(self, other: Self) -> Self {
        if self.compare(other) == Ordering::Less {
            other
        } else {
            self
        }
    }

    /// Première milliseconde entière à partir de cet instant.
    fn ceil_ms(self) -> Millis {
        Millis(u64::try_from(self.scaled.div_ceil(self.scale)).unwrap_or(u64::MAX))
    }
}

/// Canal radio partagé à l'alternat : une seule émission à la fois, entre tous ses liens.
///
/// Les trames attendent dans leur lien. Quand le canal se libère, les nœuds ([`Station`]) qui
/// ont une trame en attente émettent chacun leur tour, une trame à la fois : le suivant est le
/// plus petit au-dessus du dernier à avoir émis, sinon le plus petit ; au départ, le plus petit.
/// Un nœud à plusieurs liens émet la trame soumise en premier. Aucun aléa. Une trame attendue
/// plus tôt passe avant une trame arrivée après la libération, même dans la même milliseconde.
///
/// Tous les liens d'un canal lui confient leurs trames par [`Channel::submit`] ; l'appelant le
/// réveille à [`Channel::next_start`]. Deux trames ne sont départagées par le tourniquet que si
/// elles sont soumises avant l'appel à [`Channel::start`].
#[derive(Debug)]
pub struct Channel {
    free: Instant,
    last: Option<Station>,
    submitted: u64,
}

impl Default for Channel {
    fn default() -> Self {
        Self {
            free: Instant::at(0),
            last: None,
            submitted: 0,
        }
    }
}

impl LinkProfile {
    /// Vérifie qu'un lien de ce profil peut rejoindre un canal partagé.
    ///
    /// # Errors
    ///
    /// [`ChannelError::NoRate`] sans débit, [`ChannelError::CrossTraffic`] avec une charge
    /// concurrente.
    pub fn check_shared(&self) -> Result<(), ChannelError> {
        shareable(self.rate_bps.is_some(), self.cross.is_some())
    }

    /// Vérifie qu'un lien de ce profil peut rejoindre un canal radio LoRa, qui lui donnera son
    /// réglage.
    ///
    /// # Errors
    ///
    /// [`ChannelError::RateOnRadio`] avec un débit, [`ChannelError::CrossTraffic`] avec une
    /// charge concurrente.
    pub fn check_radio(&self) -> Result<(), ChannelError> {
        radio_ready(self.rate_bps.is_some(), self.cross.is_some())
    }
}

/// Rang d'un nœud au tourniquet après que `last` a émis : le plus petit est servi d'abord.
pub(crate) fn turn(last: Option<Station>, station: Station) -> (bool, Station) {
    (last.is_some_and(|last| station <= last), station)
}

fn shareable(rated: bool, cross: bool) -> Result<(), ChannelError> {
    if !rated {
        return Err(ChannelError::NoRate);
    }
    if cross {
        return Err(ChannelError::CrossTraffic);
    }
    Ok(())
}

pub(crate) fn radio_ready(rated: bool, cross: bool) -> Result<(), ChannelError> {
    if rated {
        return Err(ChannelError::RateOnRadio);
    }
    if cross {
        return Err(ChannelError::CrossTraffic);
    }
    Ok(())
}

impl Channel {
    /// Confie `frame` au canal par `link` à l'instant `now`, qui ne décroît pas d'un appel à
    /// l'autre. Tire l'aléa comme [`SimLink::send`]. Rend [`Sent::Waiting`], [`Sent::Dropped`]
    /// si la file du lien est pleine, ou [`Sent::Lost`] si aucune fenêtre ne s'ouvrira plus :
    /// `Waiting` ne dit pas que la trame sera livrée.
    ///
    /// # Errors
    ///
    /// Comme [`LinkProfile::check_shared`] ; la trame n'est alors pas acceptée.
    pub fn submit(
        &mut self,
        link: &mut SimLink,
        now: Millis,
        frame: Frame,
        rng: &mut impl Random,
    ) -> Result<Sent, ChannelError> {
        shareable(link.service_per_byte != 0, link.cross.is_some())?;
        let order = self.submitted;
        self.submitted = self.submitted.saturating_add(1);
        Ok(link.wait(now, order, frame, rng))
    }

    /// Instant à partir duquel [`Channel::start`] a une trame à traiter ; `None` si aucune
    /// n'attend. `links` sont tous les liens du canal.
    pub fn next_start<'a>(&self, links: impl IntoIterator<Item = &'a SimLink>) -> Option<Millis> {
        links
            .into_iter()
            .filter_map(|link| link.head_start(self.free))
            .min_by(|a, b| a.compare(*b))
            .map(Instant::ceil_ms)
    }

    /// Traite la trame dont c'est le tour, si son instant est atteint à `now`. `links` sont tous
    /// les liens du canal, chacun avec son nœud émetteur. Une trame dont le lien ne rouvrira
    /// plus est perdue sans temps d'antenne ni tour consommé.
    pub fn start(
        &mut self,
        now: Millis,
        links: &mut [(Station, &mut SimLink)],
    ) -> Option<Emission> {
        let free = self.free;
        let first = links
            .iter()
            .filter_map(|(_, link)| link.head_start(free))
            .min_by(|a, b| a.compare(*b))?;
        if first.ceil_ms() > now {
            return None;
        }
        let last = self.last;
        let (position, (station, link)) = links
            .iter_mut()
            .enumerate()
            .filter(|(_, (_, link))| {
                link.head_start(free)
                    .is_some_and(|start| start.compare(first) == Ordering::Equal)
            })
            .min_by_key(|(_, (station, link))| {
                (
                    turn(last, *station),
                    link.waiting.front().map(|held| held.order),
                )
            })?;
        let start = first
            .scaled
            .saturating_mul(link.scale)
            .div_ceil(first.scale);
        let (len, sent, end) = link.emit(now, start)?;
        if let Some(end) = end {
            self.free = Instant {
                scaled: end,
                scale: link.scale,
            };
            self.last = Some(*station);
        }
        Some(Emission {
            position,
            len,
            sent,
        })
    }
}

impl SimLink {
    pub(crate) fn wait(
        &mut self,
        now: Millis,
        order: u64,
        frame: Frame,
        rng: &mut impl Random,
    ) -> Sent {
        let draw = self.loss_draw(rng);
        let len = frame.bytes.len();
        let arrival = u128::from(now.0).saturating_mul(self.scale);
        self.forget_served(arrival);
        let Some(wanted) = self.room_for(len) else {
            self.note_ready(now, len);
            return Sent::Dropped;
        };
        if self.place(arrival, len).is_none() {
            self.note_ready(now, len);
            return Sent::Lost;
        }
        self.queued = wanted;
        self.waiting.push_back(Waiting {
            arrival: now.0,
            order,
            draw,
            frame,
        });
        Sent::Waiting
    }

    /// Instant où la plus ancienne trame en attente pourrait partir sur un canal libre à `free`.
    /// Sans fenêtre à venir, l'instant où la perdre.
    fn head_start(&self, free: Instant) -> Option<Instant> {
        let held = self.waiting.front()?;
        let start = free.later(Instant::at(held.arrival));
        let open = self
            .windows
            .iter()
            .find(|window| Instant::at(window.end.0).compare(start) == Ordering::Greater);
        Some(open.map_or(start, |window| start.later(Instant::at(window.start.0))))
    }

    /// Émet la plus ancienne trame en attente à partir de `start` : sa taille, son sort et la
    /// fin de son temps d'antenne, `None` si elle n'en a pas eu.
    fn emit(&mut self, now: Millis, start: u128) -> Option<(usize, Sent, Option<u128>)> {
        let held = self.waiting.pop_front()?;
        let len = held.frame.bytes.len();
        let Some(slot) = self.place(start, len) else {
            self.forget(len);
            self.note_ready(now, len);
            return Some((len, Sent::Lost, None));
        };
        self.occupy(&slot, len);
        let end = slot.end;
        Some((len, self.serve(slot, held.draw, held.frame), Some(end)))
    }

    /// Retire le lien : rend les trames acceptées et jamais livrées, en vol puis en attente.
    /// Celle qui est à l'antenne sur un canal l'occupe jusqu'à sa fin.
    #[must_use]
    pub fn into_undelivered(mut self) -> Vec<Frame> {
        let mut frames = self.deliver_due(Millis(u64::MAX));
        frames.extend(self.waiting.into_iter().map(|held| held.frame));
        frames
    }
}
