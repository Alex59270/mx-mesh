//! La flotte en temps simulé : les mêmes nœuds et les mêmes liens chiffrés, sur un fil à débit
//! et latence fixés.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use matrix::HostTime;
use mx_crypto_link::XChaChaPskLink;

use crate::fleet_node::{FleetNode, Position, Trace};
use crate::network::{AppResult, Cuttable, Fleet, Links};

pub(crate) const START: u64 = 1_800_000_000_000;
const STEP_MS: u64 = 20;
/// Positions à 10 Hz.
pub(crate) const PERIOD_MS: u64 = 100;
/// En-têtes IPv4 et UDP comptés sur le fil.
const HEADER_BYTES: u64 = 28;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Wire {
    pub(crate) bits_per_second: u64,
    pub(crate) latency_ms: u64,
}

pub(crate) const UNLIMITED: Wire = Wire {
    bits_per_second: u64::MAX,
    latency_ms: 0,
};

/// Un sens d'un lien : les trames y font la queue et sortent au débit du fil.
#[derive(Debug, Default)]
struct Direction {
    free_at_us: u64,
    in_flight: VecDeque<(u64, Vec<u8>)>,
    /// Octets mis sur le fil, en-têtes comptés.
    bytes: u64,
}

#[derive(Debug)]
pub(crate) struct WireEnd {
    wire: Wire,
    clock_us: Rc<Cell<u64>>,
    neighbor: NodeId,
    outgoing: Rc<RefCell<Direction>>,
    incoming: Rc<RefCell<Direction>>,
}

impl Transport for WireEnd {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let bits = (frame.bytes.len() as u64 + HEADER_BYTES) * 8;
        let mut direction = self.outgoing.borrow_mut();
        let begin = direction.free_at_us.max(self.clock_us.get());
        direction.free_at_us = begin + bits.saturating_mul(1_000_000) / self.wire.bits_per_second;
        let arrival = direction.free_at_us + self.wire.latency_ms * 1_000;
        direction.bytes += bits / 8;
        direction.in_flight.push_back((arrival, frame.bytes));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let mut direction = self.incoming.borrow_mut();
        if direction.in_flight.front()?.0 > self.clock_us.get() {
            return None;
        }
        let (_, bytes) = direction.in_flight.pop_front()?;
        Some((self.neighbor, Frame { bytes }))
    }
}

pub(crate) type Link = Cuttable<XChaChaPskLink<WireEnd>>;
pub(crate) type SimulatedNode = FleetNode<Links<Link>>;

pub(crate) struct Bench {
    pub(crate) fleet: Fleet,
    dir: PathBuf,
    clock_us: Rc<Cell<u64>>,
    pub(crate) cut: Rc<Cell<bool>>,
    /// Sens engin vers poste et poste vers engin, par engin.
    wires: [[Rc<RefCell<Direction>>; 2]; 2],
    wire: Wire,
    trace: Trace,
    pub(crate) vehicles: [Option<SimulatedNode>; 2],
    pub(crate) station: Option<SimulatedNode>,
    /// Millisecondes écoulées depuis [`START`].
    pub(crate) ms: u64,
    /// Recul de l'horloge murale de chaque engin, en millisecondes.
    pub(crate) clock_back_ms: [u64; 2],
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.vehicles = [None, None];
        self.station = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Bench {
    pub(crate) fn new(name: &str, wire: Wire, trace: Trace) -> AppResult<Self> {
        let dir = std::env::temp_dir().join(format!("mx-engins-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir)?;
        let fleet = Fleet::provision(&dir, START)?;
        let mut bench = Self {
            fleet,
            dir,
            clock_us: Rc::default(),
            cut: Rc::default(),
            wires: Default::default(),
            wire,
            trace,
            vehicles: [None, None],
            station: None,
            ms: 0,
            clock_back_ms: [0; 2],
        };
        bench.vehicles = [Some(bench.vehicle(0)?), Some(bench.vehicle(1)?)];
        let links = (0..2)
            .map(|i| {
                let vehicle = bench.fleet.vehicles[i].id;
                let link = bench.link(i, bench.fleet.station.id, vehicle, 1)?;
                Ok((vehicle, link))
            })
            .collect::<AppResult<Vec<_>>>()?;
        bench.station = Some(bench.fleet_node(&bench.fleet.station, Links::new(links))?);
        Ok(bench)
    }

    fn link(
        &self,
        vehicle: usize,
        local: NodeId,
        neighbor: NodeId,
        side: usize,
    ) -> AppResult<Link> {
        let wire_end = WireEnd {
            wire: self.wire,
            clock_us: self.clock_us.clone(),
            neighbor,
            outgoing: self.wires[vehicle][side].clone(),
            incoming: self.wires[vehicle][1 - side].clone(),
        };
        Ok(Cuttable {
            link: self.fleet.encrypt(vehicle, local, neighbor, wire_end)?,
            cut: self.cut.clone(),
        })
    }

    fn fleet_node(
        &self,
        me: &crate::network::Identity,
        links: Links<Link>,
    ) -> AppResult<SimulatedNode> {
        let neighbors = links.neighbors();
        FleetNode::assemble(&self.fleet, me, links, &neighbors, self.trace)
    }

    /// Assemble l'engin `i`, sur son journal s'il en a déjà un.
    pub(crate) fn vehicle(&self, i: usize) -> AppResult<SimulatedNode> {
        let (me, station) = (&self.fleet.vehicles[i], self.fleet.station.id);
        let link = self.link(i, me.id, station, 0)?;
        self.fleet_node(me, Links::new(vec![(station, link)]))
    }

    pub(crate) fn wall_ms(&self) -> u64 {
        START + self.ms
    }

    pub(crate) fn advance(&mut self, duration_ms: u64) -> AppResult<()> {
        for _ in 0..duration_ms / STEP_MS {
            self.ms += STEP_MS;
            self.clock_us.set(self.ms * 1_000);
            let now = self.now();
            for (vehicle, back) in self.vehicles.iter_mut().zip(self.clock_back_ms) {
                let Some(vehicle) = vehicle else { continue };
                let now = HostTime::new(UnixMillis(now.unix.0 - back), now.monotonic);
                if self.ms.is_multiple_of(PERIOD_MS) {
                    let t = now.unix.0;
                    vehicle.position(Position { t, lat: 1, lon: 2 })?;
                }
                vehicle.step(now)?;
            }
            if let Some(station) = &mut self.station {
                station.step(now)?;
            }
        }
        Ok(())
    }

    /// Ce que l'hôte fait quand il constate le retour : le dire à chaque nœud.
    pub(crate) fn restore(&mut self) -> AppResult<()> {
        self.cut.set(false);
        let station = self.fleet.station.id;
        for (i, vehicle) in self.vehicles.iter_mut().enumerate() {
            if let Some(vehicle) = vehicle {
                vehicle.link_restored(station)?;
            }
            if let Some(p) = &mut self.station {
                p.link_restored(self.fleet.vehicles[i].id)?;
            }
        }
        Ok(())
    }

    fn now(&self) -> HostTime {
        HostTime::new(UnixMillis(self.wall_ms()), Millis(self.ms))
    }

    /// Arrêt propre de l'engin `i`.
    pub(crate) fn power_off(&mut self, i: usize) -> AppResult<()> {
        let now = self.now();
        if let Some(mut vehicle) = self.vehicles[i].take() {
            vehicle.stop(now)?;
        }
        Ok(())
    }

    /// Octets mis sur les fils depuis le départ : vers le poste, puis depuis le poste.
    pub(crate) fn bytes(&self) -> [u64; 2] {
        [0, 1].map(|direction| {
            self.wires
                .iter()
                .map(|link| link[direction].borrow().bytes)
                .sum()
        })
    }

    pub(crate) fn station(&self) -> &SimulatedNode {
        self.station.as_ref().expect("poste")
    }

    pub(crate) fn vehicle_mut(&mut self, i: usize) -> &mut SimulatedNode {
        self.vehicles[i].as_mut().expect("engin")
    }
}
