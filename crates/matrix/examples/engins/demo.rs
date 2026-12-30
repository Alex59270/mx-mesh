//! La démonstration : la flotte sur de vraies sockets UDP en boucle locale, quelques secondes,
//! avec une coupure, un engin redémarré pendant elle, puis le retour du lien.

use std::cell::Cell;
use std::fmt;
use std::net::{SocketAddr, UdpSocket};
use std::path::Path;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::HostTime;
use mx_crypto_link::XChaChaPskLink;
use mx_transport_udp::UdpTransport;

use crate::fleet_node::{FleetNode, Position, Trace};
use crate::network::{AppResult, Cuttable, Fleet, Identity, Links};

/// Segments d'une seconde, au lieu des cinq d'un usage réel, pour qu'il en passe quelques-uns.
const TRACE: Trace = Trace {
    positions_per_segment: 10,
    ring: 240,
};

/// Instants de la démonstration, en millisecondes depuis son départ.
const CUT_AT: u64 = 1_500;
const ALERTS_AT: u64 = 2_000;
const CRASH_AT: u64 = 2_500;
const RESTART_AT: u64 = 3_000;
const RESTORE_AT: u64 = 4_000;
const END_AT: u64 = 6_000;

type UdpNode = FleetNode<Links<Cuttable<XChaChaPskLink<UdpTransport>>>>;

/// Ce que le poste a à la fin.
#[derive(Debug, Default)]
pub(crate) struct Report {
    /// Alertes au poste, et alertes émises pendant la coupure.
    pub(crate) alerts: [usize; 2],
    /// Positions de la coupure rendues par la trace, et positions mesurées pendant elle.
    pub(crate) trace: [usize; 2],
    /// Âge de la position courante de chaque engin au poste, en millisecondes.
    pub(crate) age_ms: [u64; 2],
    pub(crate) rejected: usize,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [[alerts, emitted], [returned, measured]] = [self.alerts, self.trace];
        let [a, b] = self.age_ms;
        writeln!(f, "alertes de la coupure au poste : {alerts} sur {emitted}")?;
        writeln!(
            f,
            "âge de la position courante au poste : a {a} ms, b {b} ms"
        )?;
        writeln!(
            f,
            "trace de la coupure au poste : {returned} positions sur {measured}"
        )?;
        write!(f, "écritures refusées : {}", self.rejected)
    }
}

/// Une paire de sockets par lien : côté engin, côté poste.
struct Sockets {
    vehicle: SocketAddr,
    station: SocketAddr,
}

fn udp_link(
    fleet: &Fleet,
    vehicle: usize,
    (local, socket): (NodeId, UdpSocket),
    (neighbor, remote): (NodeId, SocketAddr),
    cut: &Rc<Cell<bool>>,
) -> AppResult<Cuttable<XChaChaPskLink<UdpTransport>>> {
    let udp = UdpTransport::from_socket(socket, remote, neighbor)?;
    Ok(Cuttable {
        link: fleet.encrypt(vehicle, local, neighbor, udp)?,
        cut: cut.clone(),
    })
}

fn fleet_node(
    fleet: &Fleet,
    me: &Identity,
    links: Links<Cuttable<XChaChaPskLink<UdpTransport>>>,
) -> AppResult<UdpNode> {
    let neighbors = links.neighbors();
    FleetNode::assemble(fleet, me, links, &neighbors, TRACE)
}

fn unix_ms() -> AppResult<u64> {
    let since = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(u64::try_from(since.as_millis())?)
}

/// Joue la démonstration dans `dir`, qui reçoit les clés et les journaux.
pub(crate) fn run(dir: &Path) -> AppResult<Report> {
    std::fs::create_dir_all(dir)?;
    let fleet = Fleet::provision(dir, unix_ms()?)?;
    let cut: Rc<Cell<bool>> = Rc::default();
    let station_id = fleet.station.id;

    let mut addresses = Vec::new();
    let mut vehicle_nodes = Vec::new();
    let mut station_links = Vec::new();
    for (i, me) in fleet.vehicles.iter().enumerate() {
        let vehicle_socket = UdpSocket::bind("127.0.0.1:0")?;
        let station_socket = UdpSocket::bind("127.0.0.1:0")?;
        let sockets = Sockets {
            vehicle: vehicle_socket.local_addr()?,
            station: station_socket.local_addr()?,
        };
        let vehicle = udp_link(
            &fleet,
            i,
            (me.id, vehicle_socket),
            (station_id, sockets.station),
            &cut,
        )?;
        let station = udp_link(
            &fleet,
            i,
            (station_id, station_socket),
            (me.id, sockets.vehicle),
            &cut,
        )?;
        vehicle_nodes.push(fleet_node(
            &fleet,
            me,
            Links::new(vec![(station_id, vehicle)]),
        )?);
        station_links.push((me.id, station));
        addresses.push(sockets);
    }
    let mut vehicles: Vec<Option<UdpNode>> = vehicle_nodes.into_iter().map(Some).collect();
    let mut station = fleet_node(&fleet, &fleet.station, Links::new(station_links))?;

    let start = Instant::now();
    let (mut next_measure, mut cut_dates) = (0, Vec::new());
    let (mut alerts, mut crashed, mut restarted, mut restored) = (Vec::new(), false, false, false);
    loop {
        let ms = u64::try_from(start.elapsed().as_millis())?;
        if ms >= END_AT {
            break;
        }
        let now = HostTime::new(UnixMillis(unix_ms()?), Millis(ms));
        cut.set((CUT_AT..RESTORE_AT).contains(&ms));
        if ms >= ALERTS_AT && alerts.is_empty() {
            for (vehicle, text) in vehicles.iter_mut().flatten().zip(["obstacle", "batterie"]) {
                vehicle.alert(now.unix.0, text)?;
                alerts.push(now.unix.0);
            }
        }
        if ms >= CRASH_AT && !crashed {
            // Sans arrêt propre, comme une coupure de courant : le segment en cours est perdu.
            vehicles[1] = None;
            crashed = true;
        }
        if ms >= RESTART_AT && !restarted {
            let me = &fleet.vehicles[1];
            let socket = UdpSocket::bind(addresses[1].vehicle)?;
            let link = udp_link(
                &fleet,
                1,
                (me.id, socket),
                (station_id, addresses[1].station),
                &cut,
            )?;
            vehicles[1] = Some(fleet_node(
                &fleet,
                me,
                Links::new(vec![(station_id, link)]),
            )?);
            restarted = true;
        }
        if ms >= RESTORE_AT && !restored {
            // mx ne détecte pas le retour d'un lien : c'est à l'hôte de le dire.
            for (vehicle, me) in vehicles.iter_mut().zip(&fleet.vehicles) {
                if let Some(vehicle) = vehicle {
                    vehicle.link_restored(station_id)?;
                }
                station.link_restored(me.id)?;
            }
            restored = true;
        }
        if ms >= next_measure {
            next_measure += 100;
            for vehicle in vehicles.iter_mut().flatten() {
                vehicle.position(Position {
                    t: now.unix.0,
                    lat: 488_566_000,
                    lon: 23_522_000,
                })?;
                if cut.get() {
                    cut_dates.push((vehicle.name(), now.unix.0));
                }
            }
        }
        for n in vehicles.iter_mut().flatten().chain([&mut station]) {
            n.step(now)?;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let now = unix_ms()?;
    // Arrêt propre : chaque engin écrit son segment en cours et valide son journal.
    let end = HostTime::new(UnixMillis(now), Millis(END_AT));
    for vehicle in vehicles.iter_mut().flatten() {
        vehicle.stop(end)?;
    }
    let view = station.view();
    let received = alerts
        .iter()
        .zip(&fleet.vehicles)
        .filter(|(t, me)| view.alerts.contains(&format!("{}-{t}", me.name)))
        .count();
    let returned = cut_dates
        .iter()
        .filter(|(name, t)| view.trace.contains(&((*name).to_owned(), *t)))
        .count();
    let age = |name| {
        view.positions
            .get(name)
            .map_or(u64::MAX, |p| now.saturating_sub(p.t))
    };
    Ok(Report {
        alerts: [received, alerts.len()],
        trace: [returned, cut_dates.len()],
        age_ms: [age("a"), age("b")],
        rejected: station.rejected + vehicles.iter().flatten().map(|n| n.rejected).sum::<usize>(),
    })
}
