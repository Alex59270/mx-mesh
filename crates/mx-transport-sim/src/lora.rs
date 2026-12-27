//! Radio LoRa de Meshtastic : préréglages, temps d'antenne et canal partagé sous quota.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use mx_core::Millis;
use mx_ports::Frame;

use crate::channel::{radio_ready, turn};
use crate::repetition::{repeaters, Hearing};
use crate::{ChannelError, Random, Sent, SimLink, Slot, Station};

/// Durée en microsecondes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Micros(pub u64);

/// Préréglage radio de Meshtastic : 250 kHz et codage 4/5 pour les deux.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum LoraPreset {
    /// Facteur d'étalement 7.
    ShortFast,
    /// Facteur d'étalement 11.
    LongFast,
}

/// Ce que Meshtastic ajoute à une trame : 16 o d'en-tête, et 6 o d'encodage de la charge (écart
/// entre les 239 o de données d'un paquet et les 233 o de charge utile), comptés à chaque paquet.
const PACKET_OVERHEAD: usize = 22;
const PREAMBLE_SYMBOLS: u64 = 16;
const BANDWIDTH_HZ: u64 = 250_000;

/// Charge utile la plus grande d'un paquet : un paquet qui la dépasserait n'est pas émis.
pub const MAX_PAYLOAD: usize = 233;

/// Temps d'antenne permis à un nœud sur une heure glissante : 10 %, la limite `EU_868`.
pub const QUOTA_PER_HOUR: Micros = Micros(360_000_000);

const HOUR_US: u128 = 3_600_000_000;
const MAX_HOPS: u8 = 7;

/// Nombre de rediffusions permis à un paquet, de 0 à 7 ; 3 par défaut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HopLimit(u8);

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} sauts, au plus {MAX_HOPS} permis")]
pub struct HopLimitError(pub u8);

impl TryFrom<u8> for HopLimit {
    type Error = HopLimitError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        if value > MAX_HOPS {
            return Err(HopLimitError(value));
        }
        Ok(Self(value))
    }
}

impl Default for HopLimit {
    fn default() -> Self {
        Self(3)
    }
}

impl HopLimit {
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

/// Réglage radio d'un lien.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lora {
    preset: LoraPreset,
    sealing: usize,
}

/// Surcoût de chiffrement plus grand que la charge d'un paquet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{0} o de chiffrement, au plus {MAX_PAYLOAD} tiennent dans un paquet")]
pub struct SealingError(pub usize);

impl Lora {
    #[must_use]
    pub const fn new(preset: LoraPreset) -> Self {
        Self { preset, sealing: 0 }
    }

    /// Le même réglage sous un chiffrement qui ajoute `overhead` octets à chaque trame.
    ///
    /// # Errors
    ///
    /// [`SealingError`] au-delà de [`MAX_PAYLOAD`].
    pub const fn sealed(self, overhead: usize) -> Result<Self, SealingError> {
        if overhead > MAX_PAYLOAD {
            return Err(SealingError(overhead));
        }
        Ok(Self {
            sealing: overhead,
            ..self
        })
    }

    /// Plus grande trame qu'un paquet porte : [`MAX_PAYLOAD`] moins le surcoût de chiffrement.
    #[must_use]
    pub const fn frame_budget(&self) -> usize {
        MAX_PAYLOAD - self.sealing
    }

    /// Temps d'antenne du paquet qui porte une trame de `frame_len` octets et son surcoût de
    /// chiffrement (formule LoRa de Semtech : préambule de 16 symboles, en-tête explicite, CRC).
    #[must_use]
    pub fn airtime(&self, frame_len: usize) -> Micros {
        let spreading: u64 = match self.preset {
            LoraPreset::ShortFast => 7,
            LoraPreset::LongFast => 11,
        };
        let symbol_us = (1 << spreading) * 1_000_000 / BANDWIDTH_HZ;
        // Optimisation bas débit, obligatoire au-delà de 16 ms par symbole.
        let low_rate = u64::from(symbol_us > 16_000);
        let packet = frame_len
            .saturating_add(self.sealing)
            .saturating_add(PACKET_OVERHEAD);
        let packet = u64::try_from(packet).unwrap_or(u64::MAX);
        // 8·PL − 4·SF + 28 + 16 (CRC), sans le terme d'en-tête implicite.
        let bits = packet.saturating_mul(8).saturating_add(44) - 4 * spreading;
        let coded = bits
            .div_ceil(4 * (spreading - 2 * low_rate))
            .saturating_mul(5);
        // Préambule + 4,25 symboles, puis 8 symboles et la charge codée : en quarts de symbole.
        let quarters = (PREAMBLE_SYMBOLS * 4 + 17 + 8 * 4).saturating_add(coded.saturating_mul(4));
        Micros(quarters.saturating_mul(symbol_us) / 4)
    }
}

/// Désigne un lien d'un canal radio d'un appel à l'autre.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PathId(pub usize);

/// Un sens de lien posé sur un canal radio.
#[derive(Debug)]
pub struct Path<'a> {
    pub id: PathId,
    pub from: Station,
    pub to: Station,
    /// `false` : `to` n'entend rien à rediffuser (en veille).
    pub listening: bool,
    pub link: &'a mut SimLink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TransmissionKind {
    /// Première émission, par le nœud qui a soumis la trame.
    Original,
    /// Répétition par un voisin.
    Repetition,
}

/// Une émission sur un canal radio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Transmission {
    /// Nœud qui émet.
    pub by: Station,
    /// Lien auquel la trame est adressée.
    pub path: PathId,
    pub len: usize,
    pub kind: TransmissionKind,
    /// Instant où cette émission livre la trame à son destinataire ; `None` si elle ne la lui
    /// livre pas, ou s'il l'a déjà reçue.
    pub arrives: Option<Millis>,
    /// Le destinataire ne recevra plus la trame.
    pub lost: bool,
}

/// Temps d'antenne d'un nœud sur un canal, répétitions comprises.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RadioUsage {
    pub total: Micros,
    /// Sur l'heure qui s'achève à l'instant demandé.
    pub last_hour: Micros,
    /// Plus grand temps d'antenne sur une heure glissante, au plus [`QUOTA_PER_HOUR`].
    pub peak_hour: Micros,
    /// Paquets émis, répétitions comprises.
    pub packets: u64,
    pub repetitions: u64,
}

#[derive(Debug, Default)]
struct Ledger {
    /// (début, temps d'antenne) des émissions qui comptent encore, dans l'ordre.
    recent: VecDeque<(u128, u64)>,
    total: u64,
    peak: u64,
    packets: u64,
    repetitions: u64,
}

impl Ledger {
    fn used_at(&self, at: u128) -> u64 {
        self.recent
            .iter()
            .filter(|(start, _)| start.saturating_add(HOUR_US) > at)
            .fold(0, |sum, (_, airtime)| sum.saturating_add(*airtime))
    }

    /// Premier instant à partir de `from` où `airtime` de plus tient dans le quota.
    fn release(&self, from: u128, airtime: u64) -> u128 {
        let mut used = self.used_at(from);
        let mut at = from;
        for (start, spent) in &self.recent {
            if used.saturating_add(airtime) <= QUOTA_PER_HOUR.0 {
                break;
            }
            let expiry = start.saturating_add(HOUR_US);
            if expiry > from {
                used = used.saturating_sub(*spent);
                at = expiry;
            }
        }
        at
    }

    fn charge(&mut self, start: u128, airtime: u64) {
        while self
            .recent
            .front()
            .is_some_and(|(old, _)| old.saturating_add(HOUR_US) <= start)
        {
            self.recent.pop_front();
        }
        self.recent.push_back((start, airtime));
        self.total = self.total.saturating_add(airtime);
        self.peak = self.peak.max(self.used_at(start));
        self.packets = self.packets.saturating_add(1);
    }
}

/// Trame que des voisins ont encore à répéter.
#[derive(Debug)]
struct Flood {
    path: PathId,
    to: Station,
    frame: Frame,
    /// Nœuds qui l'ont émise ou entendue, destinataire compris.
    heard: BTreeSet<Station>,
    delivered: bool,
    /// Répétitions en attente.
    pending: usize,
}

#[derive(Debug, Clone, Copy)]
struct Relay {
    order: u64,
    /// Fin de l'émission entendue, en µs.
    ready: u128,
    flood: u64,
    hops_left: u8,
}

#[derive(Debug, Clone, Copy)]
enum Source {
    /// Rang, dans la tranche passée, du lien dont la trame attend.
    Link(usize),
    Relay,
}

/// Ce qu'un nœud a de plus ancien à émettre.
#[derive(Debug, Clone, Copy)]
struct Head {
    /// Instant permis par le canal, les fenêtres du lien et le quota, en µs.
    at: u128,
    source: Source,
}

/// Canal radio LoRa partagé à l'alternat : une seule émission à la fois, au tourniquet par nœud
/// de [`crate::Channel`], chaque émission durant le temps d'antenne de son paquet.
///
/// Un nœud dont le temps d'antenne de l'heure passée, ajouté à celui de son paquet le plus
/// ancien, dépasserait [`QUOTA_PER_HOUR`] attend ; les autres continuent. Une émission compte
/// entière à l'instant où elle commence.
///
/// Il n'y a pas de diffusion : une trame est adressée à un lien. Les nœuds qui ont un lien depuis
/// l'émetteur l'entendent aussi, avec la perte et les fenêtres de ce lien. Parmi ceux qui
/// l'entendent pour la première fois, hors destinataire, le premier à son tour la répète, et les
/// autres s'abstiennent, dans la limite du [`HopLimit`]. La répétition suit que le destinataire
/// ait reçu la trame ou non ; il ne la reçoit qu'une fois. Elle compte au quota du répéteur.
///
/// Comme pour [`crate::Channel`], l'appelant réveille le canal à [`LoraChannel::next_start`].
#[derive(Debug)]
pub struct LoraChannel {
    radio: Lora,
    hops: HopLimit,
    free: u128,
    last: Option<Station>,
    submitted: u64,
    ledgers: BTreeMap<Station, Ledger>,
    floods: BTreeMap<u64, Flood>,
    relays: BTreeMap<Station, VecDeque<Relay>>,
}

impl LoraChannel {
    #[must_use]
    pub fn new(radio: Lora, hops: HopLimit) -> Self {
        Self {
            radio,
            hops,
            free: 0,
            last: None,
            submitted: 0,
            ledgers: BTreeMap::new(),
            floods: BTreeMap::new(),
            relays: BTreeMap::new(),
        }
    }

    #[must_use]
    pub fn radio(&self) -> Lora {
        self.radio
    }

    fn check(&self, link: &SimLink) -> Result<(), ChannelError> {
        if link.lora != Some(self.radio) {
            return Err(ChannelError::OtherRadio);
        }
        radio_ready(link.service_per_byte != 0, link.cross.is_some())
    }

    /// Confie `frame` au canal par `link` à l'instant `now`, qui ne décroît pas d'un appel à
    /// l'autre. Tire l'aléa comme [`SimLink::send`]. Rend [`Sent::Waiting`], qui ne dit pas que
    /// la trame sera livrée, [`Sent::Dropped`] si la file du lien est pleine ou la trame plus
    /// grande que [`Lora::frame_budget`], ou [`Sent::Lost`] si aucune fenêtre ne s'ouvrira plus.
    ///
    /// # Errors
    ///
    /// [`ChannelError::OtherRadio`] si le lien n'a pas le réglage du canal,
    /// [`ChannelError::RateOnRadio`] ou [`ChannelError::CrossTraffic`] comme
    /// [`crate::LinkProfile::check_radio`] ; la trame n'est alors pas acceptée.
    pub fn submit(
        &mut self,
        link: &mut SimLink,
        now: Millis,
        frame: Frame,
        rng: &mut impl Random,
    ) -> Result<Sent, ChannelError> {
        self.check(link)?;
        if frame.bytes.len() > self.radio.frame_budget() {
            link.note_ready(now, frame.bytes.len());
            return Ok(Sent::Dropped);
        }
        let order = self.submitted;
        self.submitted = self.submitted.saturating_add(1);
        Ok(link.wait(now, order, frame, rng))
    }

    /// Instant à partir duquel [`LoraChannel::start`] a une trame à traiter ; `None` si aucune
    /// n'attend. `links` sont tous les liens du canal, chacun avec son nœud émetteur.
    pub fn next_start<'a>(
        &self,
        links: impl IntoIterator<Item = (Station, &'a SimLink)>,
    ) -> Option<Millis> {
        self.heads(links.into_iter())
            .values()
            .map(|head| head.at)
            .min()
            .map(ceil_ms)
    }

    /// Pour chaque nœud, ce qu'il a soumis ou entendu en premier parmi ce que les fenêtres
    /// laissent partir le plus tôt, au premier instant que son quota permet.
    fn heads<'a>(
        &self,
        links: impl Iterator<Item = (Station, &'a SimLink)>,
    ) -> BTreeMap<Station, Head> {
        // (instant hors quota, rang de soumission, longueur, origine, lien)
        type Oldest<'a> = (u128, u64, usize, Source, Option<&'a SimLink>);
        let mut oldest: BTreeMap<Station, Oldest<'a>> = BTreeMap::new();
        let mut keep = |station: Station, found: Oldest<'a>| {
            let entry = oldest.entry(station).or_insert(found);
            if (found.0, found.1) < (entry.0, entry.1) {
                *entry = found;
            }
        };
        for (position, (station, link)) in links.enumerate() {
            if let Some(held) = link.waiting.front() {
                let arrival = u128::from(held.arrival).saturating_mul(link.scale);
                let open = link.opening(self.free.max(arrival));
                let len = held.frame.bytes.len();
                keep(
                    station,
                    (open, held.order, len, Source::Link(position), Some(link)),
                );
            }
        }
        for (station, queue) in &self.relays {
            let Some(relay) = queue.front() else { continue };
            let Some(flood) = self.floods.get(&relay.flood) else {
                continue;
            };
            let open = self.free.max(relay.ready);
            let len = flood.frame.bytes.len();
            keep(*station, (open, relay.order, len, Source::Relay, None));
        }
        oldest
            .into_iter()
            .map(|(station, (open, _, len, source, link))| {
                let airtime = self.radio.airtime(len).0;
                let at = self
                    .ledgers
                    .get(&station)
                    .map_or(open, |ledger| ledger.release(open, airtime));
                let at = link.map_or(at, |link| link.opening(at));
                (station, Head { at, source })
            })
            .collect()
    }

    /// Traite la trame dont c'est le tour, si son instant est atteint à `now`. `paths` sont tous
    /// les liens actifs du canal. Une trame dont le lien ne rouvrira plus est perdue sans temps
    /// d'antenne ni tour consommé. Sans perte en rafales, chaque réception d'un voisin évaluée
    /// tire un nombre de `rng`.
    pub fn start(
        &mut self,
        now: Millis,
        paths: &mut [Path<'_>],
        rng: &mut impl Random,
    ) -> Option<Transmission> {
        let last = self.last;
        let (station, head) = self
            .heads(paths.iter().map(|path| (path.from, &*path.link)))
            .into_iter()
            .min_by_key(|(station, head)| (head.at, turn(last, *station)))?;
        if ceil_ms(head.at) > now {
            return None;
        }
        match head.source {
            Source::Link(position) => self.original(now, station, head.at, position, paths, rng),
            Source::Relay => self.repetition(station, head.at, paths, rng),
        }
    }

    fn original(
        &mut self,
        now: Millis,
        station: Station,
        at: u128,
        position: usize,
        paths: &mut [Path<'_>],
        rng: &mut impl Random,
    ) -> Option<Transmission> {
        let path = paths.get_mut(position)?;
        let (id, to) = (path.id, path.to);
        let held = path.link.waiting.pop_front()?;
        let len = held.frame.bytes.len();
        let mut sent = Transmission {
            by: station,
            path: id,
            len,
            kind: TransmissionKind::Original,
            arrives: None,
            lost: true,
        };
        let Some(slot) = path.link.place(at, len) else {
            path.link.forget(len);
            path.link.note_ready(now, len);
            return Some(sent);
        };
        path.link.occupy(&slot, len);
        self.occupy(station, &slot, len);
        let frame = held.frame.clone();
        sent.arrives = match path.link.serve(slot, held.draw, held.frame) {
            Sent::Queued(at) => Some(at),
            _ => None,
        };
        let flood = Flood {
            path: id,
            to,
            frame,
            heard: BTreeSet::from([station, to]),
            delivered: sent.arrives.is_some(),
            pending: 0,
        };
        let number = held.order;
        sent.lost = self.spread(number, flood, station, &slot, self.hops.0, paths, rng);
        Some(sent)
    }

    fn repetition(
        &mut self,
        station: Station,
        at: u128,
        paths: &mut [Path<'_>],
        rng: &mut impl Random,
    ) -> Option<Transmission> {
        let relay = self.relays.get_mut(&station)?.pop_front()?;
        let mut flood = self.floods.remove(&relay.flood)?;
        flood.pending = flood.pending.saturating_sub(1);
        let len = flood.frame.bytes.len();
        let slot = Slot {
            start: at,
            end: at.saturating_add(u128::from(self.radio.airtime(len).0)),
            cut: false,
        };
        self.occupy(station, &slot, len);
        if let Some(ledger) = self.ledgers.get_mut(&station) {
            ledger.repetitions = ledger.repetitions.saturating_add(1);
        }
        let mut sent = Transmission {
            by: station,
            path: flood.path,
            len,
            kind: TransmissionKind::Repetition,
            arrives: None,
            lost: false,
        };
        if !flood.delivered {
            sent.arrives = first_path(paths, station, flood.to)
                .and_then(|path| overhear(path.link, &slot, rng));
            if let Some(arrival) = sent.arrives {
                flood.delivered = true;
                if let Some(path) = paths.iter_mut().find(|path| path.id == flood.path) {
                    path.link.arrive(arrival, flood.frame.clone());
                }
            }
        }
        sent.lost = self.spread(
            relay.flood,
            flood,
            station,
            &slot,
            relay.hops_left,
            paths,
            rng,
        );
        Some(sent)
    }

    /// Fait entendre l'émission de `emitter` à ses voisins et retient les répétitions qui en
    /// découlent ; `true` si le destinataire ne recevra plus la trame.
    #[expect(
        clippy::too_many_arguments,
        reason = "l'émission entendue et le canal qui l'entend"
    )]
    fn spread(
        &mut self,
        number: u64,
        mut flood: Flood,
        emitter: Station,
        slot: &Slot,
        hops_left: u8,
        paths: &mut [Path<'_>],
        rng: &mut impl Random,
    ) -> bool {
        if let Some(hops_left) = hops_left.checked_sub(1) {
            let neighbours: BTreeSet<Station> = paths
                .iter()
                .filter(|path| path.from == emitter && path.listening)
                .map(|path| path.to)
                .filter(|to| !flood.heard.contains(to))
                .collect();
            let fresh: Vec<Station> = neighbours
                .into_iter()
                .filter(|&to| {
                    first_path(paths, emitter, to)
                        .is_some_and(|path| overhear(path.link, slot, rng).is_some())
                })
                .collect();
            flood.heard.extend(fresh.iter().copied());
            for station in repeaters(&Hearing {
                emitter,
                fresh: &fresh,
            }) {
                let order = self.submitted;
                self.submitted = self.submitted.saturating_add(1);
                flood.pending = flood.pending.saturating_add(1);
                self.relays.entry(station).or_default().push_back(Relay {
                    order,
                    ready: slot.end,
                    flood: number,
                    hops_left,
                });
            }
        }
        if flood.pending > 0 {
            self.floods.insert(number, flood);
            return false;
        }
        !flood.delivered
    }

    /// Abandonne ce que le lien coupé doit encore : ses trames à répéter. Rend celles que le
    /// destinataire n'a pas reçues ; les trames encore dans le lien restent à
    /// [`SimLink::into_undelivered`].
    #[must_use]
    pub fn cut(&mut self, path: PathId) -> Vec<Frame> {
        let gone: BTreeSet<u64> = self
            .floods
            .iter()
            .filter(|(_, flood)| flood.path == path)
            .map(|(number, _)| *number)
            .collect();
        for queue in self.relays.values_mut() {
            queue.retain(|relay| !gone.contains(&relay.flood));
        }
        gone.iter()
            .filter_map(|number| self.floods.remove(number))
            .filter(|flood| !flood.delivered)
            .map(|flood| flood.frame)
            .collect()
    }

    fn occupy(&mut self, station: Station, slot: &Slot, len: usize) {
        self.free = slot.end;
        self.last = Some(station);
        let airtime = self.radio.airtime(len).0;
        self.ledgers
            .entry(station)
            .or_default()
            .charge(slot.start, airtime);
    }

    /// Temps d'antenne de `station`, à l'instant `now` ; nul pour un nœud qui n'a rien émis.
    #[must_use]
    pub fn usage(&self, station: Station, now: Millis) -> RadioUsage {
        let at = u128::from(now.0).saturating_mul(1_000);
        self.ledgers
            .get(&station)
            .map_or_else(RadioUsage::default, |ledger| RadioUsage {
                total: Micros(ledger.total),
                last_hour: Micros(ledger.used_at(at)),
                peak_hour: Micros(ledger.peak),
                packets: ledger.packets,
                repetitions: ledger.repetitions,
            })
    }
}

fn ceil_ms(at_us: u128) -> Millis {
    Millis(u64::try_from(at_us.div_ceil(1_000)).unwrap_or(u64::MAX))
}

fn first_path<'a, 'b>(
    paths: &'a mut [Path<'b>],
    from: Station,
    to: Station,
) -> Option<&'a mut Path<'b>> {
    paths
        .iter_mut()
        .find(|path| path.from == from && path.to == to)
}

/// Instant où le bout de `link` entendrait ce que son émetteur met à l'antenne pendant `slot`,
/// avec la perte et les fenêtres du lien.
fn overhear(link: &mut SimLink, slot: &Slot, rng: &mut impl Random) -> Option<Millis> {
    let draw = link.loss_draw(rng);
    if !link.covers(slot) {
        return None;
    }
    link.reception(slot, draw)
}
