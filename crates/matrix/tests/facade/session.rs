//! Deux nœuds sur un lien `noise`, par [`NodeBuilder::session_transport`].

use core::num::NonZeroUsize;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::net::{SocketAddr, UdpSocket};
use std::rc::Rc;
use std::time::{Duration, Instant};

use matrix::mx_core::{Millis, NodeId, Priority};
use matrix::ports::{
    Destination, Frame, LinkChange, ReleasedBytes, SessionTransport, Store, Transport,
    TransportError,
};
use matrix::{FrameBudget, Node, NodeBuilder, Notice};
use mx_crypto_link::{
    Entropy, EntropyError, HandshakeTiming, LinkBudget, LinkKey, NoiseIdentity, NoiseLink,
};
use mx_store_mem::MemStore;
use mx_transport_udp::UdpTransport;

use crate::common::{at, config_for, neighbor, registry, signer, write, Host, Queue, Wire, START};

pub(crate) const A: u8 = 1;
pub(crate) const B: u8 = 2;
/// Charge utile d'un datagramme UDP qui passe sans fragmentation.
pub(crate) const INNER_BUDGET: usize = 1_232;
/// Lectures d'un pas qui ne rendent pas de trame, sur un lien à session.
const IDLE_READS: usize = 4;

/// Aléa qui ne se répète pas, et que l'essai peut mettre en panne.
#[derive(Clone)]
pub(crate) struct Draws {
    next: u64,
    broken: Rc<Cell<bool>>,
}

impl Draws {
    pub(crate) fn of(seed: u8) -> Self {
        Self {
            next: u64::from(seed) << 32,
            broken: Rc::default(),
        }
    }
}

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        if self.broken.get() {
            return Err(EntropyError);
        }
        for (slot, byte) in dest
            .iter_mut()
            .zip(self.next.to_le_bytes().into_iter().cycle())
        {
            *slot = byte;
        }
        self.next += 1;
        Ok(())
    }
}

pub(crate) fn noise<T: Transport>(
    inner: T,
    inner_budget: usize,
    me: u8,
    peer: u8,
    entropy: Draws,
) -> NoiseLink<T, Draws> {
    let key = LinkKey::new([0x40 + me; 32]);
    let identity = NoiseIdentity::new(key, &signer(me)).expect("identité");
    NoiseLink::open(
        inner,
        identity,
        neighbor(peer),
        HandshakeTiming::default(),
        entropy,
        LinkBudget(inner_budget),
    )
    .expect("lien")
}

fn builder(me: u8, peer: u8, host: &Host) -> NodeBuilder<Host> {
    NodeBuilder::new(config_for(me, ""))
        .adapter(host.clone())
        .registry(registry(&[A, B]))
        .neighbor(neighbor(peer))
}

type Link = NoiseLink<Wire, Draws>;

pub(crate) struct Side<T: Transport = Wire, S: Store = MemStore> {
    pub(crate) node: Node<Host, NoiseLink<T, Draws>, S>,
    pub(crate) host: Host,
    /// Ce que le fil apporte à ce nœud.
    pub(crate) inbox: Queue,
    pub(crate) notices: Vec<Notice>,
}

impl Side {
    pub(crate) fn new(me: u8, peer: u8, wire: Wire, entropy: Draws) -> Self {
        let host = Host::default();
        let inbox = wire.inbox.clone();
        let link = noise(wire, INNER_BUDGET, me, peer, entropy);
        let node = builder(me, peer, &host)
            .session_transport(link)
            .build()
            .expect("nœud");
        Self {
            node,
            host,
            inbox,
            notices: Vec::new(),
        }
    }
}

impl<T: Transport, S: Store> Side<T, S> {
    pub(crate) fn step(&mut self, ms: u64) {
        let notices = self.node.step(at(ms)).expect("pas");
        self.notices.extend(notices);
    }

    pub(crate) fn put(&self, name: &str) {
        let entity = format!("/t1/c42/obs/track/{name}");
        self.host
            .push(write(&entity, Priority::Flash, name.as_bytes()));
    }

    fn has(&self, name: &str) -> bool {
        self.host
            .published()
            .iter()
            .any(|(_, value)| value == name.as_bytes())
    }
}

fn pair() -> [Side; 2] {
    let (a, b) = Wire::pair(A, B);
    [
        Side::new(A, B, a, Draws::of(A)),
        Side::new(B, A, b, Draws::of(B)),
    ]
}

/// L'indice du nœud au plus petit `NodeId`.
fn smaller() -> usize {
    usize::from(neighbor(B).0 < neighbor(A).0)
}

/// Fait tourner les deux nœuds, un pas toutes les 10 ms.
fn run(sides: &mut [Side; 2], from: u64, ms: u64) {
    for now in (from..from + ms).step_by(10) {
        for side in sides.iter_mut() {
            side.step(now);
        }
    }
}

fn send_failures(notices: &[Notice]) -> usize {
    notices
        .iter()
        .filter(|n| matches!(n, Notice::SendFailed { .. }))
        .count()
}

/// Les trames d'un fil qui portent des données, et non un message de poignée de main.
pub(crate) fn data_frames(queue: &Queue) -> usize {
    queue
        .borrow()
        .iter()
        .filter(|(_, frame)| frame.bytes.first() == Some(&4))
        .count()
}

#[test]
fn nothing_is_given_to_the_link_before_it_opens() {
    let [mut a, b] = pair();
    a.put("seul");
    // Le voisin ne tourne pas : le lien reste fermé.
    for ms in (0..40_000).step_by(500) {
        a.step(ms);
    }
    assert_eq!(a.notices, [], "aucun envoi refusé");
    assert!(b.inbox.borrow().len() > 1, "la poignée de main est menée");
    assert_eq!(data_frames(&b.inbox), 0);
}

#[test]
fn a_write_on_either_side_is_published_on_the_other_once_the_link_is_open() {
    let mut sides = pair();
    run(&mut sides, 0, 2_000);
    sides[0].put("de-a");
    sides[1].put("de-b");
    run(&mut sides, 2_000, 2_000);
    assert!(sides[1].has("de-a"));
    assert!(sides[0].has("de-b"));
    for side in &sides {
        assert_eq!(side.notices, []);
    }
}

#[test]
fn a_write_made_before_the_link_opens_arrives_afterwards() {
    let mut sides = pair();
    sides[0].put("avant");
    sides[0].step(0);
    assert_eq!(data_frames(&sides[1].inbox), 0);
    run(&mut sides, 10, 40_000);
    assert!(sides[1].has("avant"));
    assert_eq!(sides[0].notices, []);
}

#[test]
fn a_link_already_open_when_handed_over_carries_writes() {
    let hosts = [Host::default(), Host::default()];
    let [la, lb] = open_links();
    let mut a = builder(A, B, &hosts[0])
        .session_transport(la)
        .build()
        .expect("nœud");
    let mut b = builder(B, A, &hosts[1])
        .session_transport(lb)
        .build()
        .expect("nœud");
    hosts[0].push(write("/t1/c42/obs/track/a", Priority::Flash, b"deja"));
    for ms in (200..2_000).step_by(10) {
        a.step(at(ms)).expect("pas");
        b.step(at(ms)).expect("pas");
    }
    assert_eq!(hosts[1].published().len(), 1);
}

#[test]
fn a_host_sleeping_until_the_deadline_still_opens_a_link_whose_requests_were_lost() {
    let mut sides = pair();
    sides[0].put("reveil");
    let start = Instant::now();
    let elapsed = || u64::try_from(start.elapsed().as_millis()).expect("durée");
    for side in &mut sides {
        side.step(elapsed());
    }
    // Les deux premières demandes se perdent : seul un renvoi, par `poll`, peut ouvrir.
    for side in &sides {
        side.inbox.borrow_mut().clear();
    }
    while !sides[1].has("reveil") {
        assert!(elapsed() < 10_000, "toujours fermé");
        let arrived = sides.iter().any(|side| !side.inbox.borrow().is_empty());
        if !arrived {
            let wake = sides
                .iter()
                .filter_map(|side| side.node.next_deadline())
                .map(|deadline| deadline.0.saturating_sub(START))
                .min()
                .expect("échéance");
            std::thread::sleep(Duration::from_millis(wake.saturating_sub(elapsed())));
        }
        for side in &mut sides {
            side.step(elapsed());
        }
    }
}

#[test]
fn a_closed_link_wakes_the_host_every_half_second_and_an_open_one_does_not() {
    let mut sides = pair();
    sides[0].step(0);
    assert_eq!(sides[0].node.next_deadline(), Some(at(500).unix));
    run(&mut sides, 10, 2_000);
    let deadline = sides[0].node.next_deadline().expect("échéance");
    assert!(deadline.0 > at(2_500).unix.0, "{deadline:?}");
}

#[test]
fn a_host_announced_return_does_not_open_a_closed_link() {
    let [mut a, _b] = pair();
    a.step(0);
    a.node.link_restored(neighbor(B)).expect("voisin");
    a.put("ferme");
    a.step(10);
    assert_eq!(a.notices, []);
}

#[test]
fn shutting_down_with_a_link_never_opened_returns_at_once() {
    let [mut a, b] = pair();
    a.put("perdu");
    a.step(0);
    assert_eq!(a.node.shutdown(at(10)), Ok(vec![]));
    assert_eq!(data_frames(&b.inbox), 0);
}

#[test]
fn a_dry_entropy_source_is_told_once_per_outage_and_the_link_opens_once_it_returns() {
    let (wa, wb) = Wire::pair(A, B);
    let entropy = Draws::of(A);
    let broken = Rc::clone(&entropy.broken);
    let mut a = Side::new(A, B, wa, entropy);
    let mut b = Side::new(B, A, wb, Draws::of(B));
    let told = |side: &Side| {
        side.notices
            .iter()
            .filter(|n| matches!(n, Notice::SessionPollFailed { .. }))
            .count()
    };
    broken.set(true);
    a.put("panne");
    for ms in 0..5 {
        a.step(ms * 20);
    }
    assert_eq!(a.host.pending(), 0, "le nœud continue");
    assert_eq!(told(&a), 1, "{:?}", a.notices);
    broken.set(false);
    a.step(100);
    // La demande partie, une nouvelle panne ne se voit qu'à son abandon, faute d'aléa pour la
    // suivante.
    broken.set(true);
    for ms in (1..=600).map(|n| 100 + n * 500) {
        a.step(ms);
    }
    assert_eq!(told(&a), 2, "{:?}", a.notices);
    broken.set(false);
    let mut sides = [a, b];
    run(&mut sides, 400_000, 40_000);
    assert!(sides[1].has("panne"));
    [a, b] = sides;
    assert_eq!(told(&a) + told(&b), 2);
}

#[test]
fn a_session_closed_by_the_link_takes_the_engine_link_down() {
    let mut sides = pair();
    let (low, high) = (smaller(), 1 - smaller());
    let lose = |sides: &[Side; 2], at: usize| sides[at].inbox.borrow_mut().clear();
    // Le plus petit ouvre en répondant au voisin, sa propre demande restant sans confirmation.
    sides[low].step(0);
    sides[high].step(0);
    sides[high].step(1);
    sides[low].step(1);
    lose(&sides, high);
    sides[high].step(600);
    sides[low].step(600);
    // Le renvoi de la preuve du plus petit se perd aussi : le voisin ne doit jamais l'avoir.
    sides[high]
        .inbox
        .borrow_mut()
        .retain(|(_, frame)| frame.bytes.first() != Some(&3));
    sides[high].step(601);
    sides[low].step(601);
    assert!(data_frames(&sides[high].inbox) > 0, "lien ouvert");
    lose(&sides, high);
    // Plus rien du voisin : la demande est abandonnée et la session de lien jamais prouvée fermée.
    // Une écriture à chaque pas : au pas qui ferme le lien, sa trame ne doit pas partir.
    let mut immediate = 0;
    for ms in (1_000..130_000).step_by(500) {
        sides[low].put(&format!("w{ms}"));
        sides[low].step(ms);
        immediate += usize::from(sides[low].node.next_deadline().map(|t| t.0) == Some(0));
        lose(&sides, high);
    }
    assert_eq!(immediate, 1, "le pas de la fermeture en demande un autre");
    assert_eq!(
        send_failures(&sides[low].notices),
        0,
        "au pas de la fermeture"
    );
    sides[low].put("ferme");
    sides[low].step(130_000);
    assert_eq!(
        send_failures(&sides[low].notices),
        0,
        "{:?}",
        sides[low].notices
    );
    assert_eq!(data_frames(&sides[high].inbox), 0);
    assert_eq!(
        sides[low].node.next_deadline(),
        Some(at(130_500).unix),
        "lien fermé"
    );
}

/// Deux liens dont les sessions sont ouvertes, menés sans nœud.
fn open_links() -> [Link; 2] {
    let (wa, wb) = Wire::pair(A, B);
    let mut links = [
        noise(wa, INNER_BUDGET, A, B, Draws::of(A)),
        noise(wb, INNER_BUDGET, B, A, Draws::of(B)),
    ];
    for turn in 0..20 {
        for link in &mut links {
            while link.poll_recv().is_some() || link.poll_event().is_some() {}
            link.poll(Millis(turn * 10)).expect("poignée");
            while link.poll_event().is_some() {}
        }
    }
    assert!(links.iter().all(|link| link.session().is_some()));
    links
}

#[test]
fn one_step_reads_as_many_data_frames_on_an_open_link_as_on_an_ordinary_one() {
    for (waiting, left) in [(256, 0), (1_025_u16, 1)] {
        let [la, mut lb] = open_links();
        let inbox = la.inner().inbox.clone();
        inbox.borrow_mut().clear();
        for n in 0..waiting {
            let bytes = n.to_le_bytes().to_vec();
            lb.send(&Destination::Peer(neighbor(A)), Frame { bytes })
                .expect("envoi");
        }
        let host = Host::default();
        let mut a = builder(A, B, &host)
            .session_transport(la)
            .build()
            .expect("nœud");
        a.step(at(200)).expect("pas");
        assert_eq!(inbox.borrow().len(), left, "{waiting} trames");
    }
}

/// Un fil qui apporte `left` demandes de session différentes, et compte les lectures.
struct Flood {
    left: Rc<Cell<usize>>,
    reads: Rc<Cell<usize>>,
}

impl Transport for Flood {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.reads.set(self.reads.get() + 1);
        let left = self.left.get().checked_sub(1)?;
        self.left.set(left);
        let mut bytes = vec![1; 33];
        bytes[1..9].copy_from_slice(&left.to_le_bytes());
        Some((neighbor(B), Frame { bytes }))
    }
}

#[test]
fn a_flood_of_handshake_messages_is_read_a_bounded_number_of_times_per_step() {
    let left = Rc::new(Cell::new(2 * IDLE_READS + 2));
    let reads = Rc::new(Cell::new(0));
    let flood = Flood {
        left: Rc::clone(&left),
        reads: Rc::clone(&reads),
    };
    let host = Host::default();
    let mut node = builder(A, B, &host)
        .session_transport(noise(flood, INNER_BUDGET, A, B, Draws::of(A)))
        .build()
        .expect("nœud");
    for (step, remaining) in [(0, IDLE_READS + 2), (1, 2)] {
        reads.set(0);
        node.step(at(step)).expect("pas");
        assert_eq!(reads.get(), IDLE_READS, "pas {step}");
        assert_eq!(left.get(), remaining);
        assert_eq!(
            node.next_deadline().map(|t| t.0),
            Some(0),
            "il reste à lire"
        );
    }
    node.step(at(2)).expect("pas");
    assert_eq!(left.get(), 0);
    assert_eq!(node.next_deadline(), Some(at(502).unix));
}

/// Un fil qui annonce écoulé tout ce qu'on lui remet.
pub(crate) struct Metered {
    pub(crate) wire: Wire,
    pub(crate) peer: u8,
    pub(crate) drained: usize,
}

impl Transport for Metered {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.drained += frame.bytes.len();
        self.wire.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.wire.poll_recv()
    }

    fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let bytes = std::mem::take(&mut self.drained);
        (bytes > 0).then_some((neighbor(self.peer), ReleasedBytes(bytes)))
    }
}

#[test]
fn the_credit_of_a_frame_the_link_refused_comes_back_at_the_next_step() {
    let (wa, wb) = Wire::pair(A, B);
    let host = Host::default();
    let mut a = builder(A, B, &host)
        .frame_budget(neighbor(B), FrameBudget(2_000))
        .link_credit(neighbor(B), NonZeroUsize::MIN)
        .session_transport(noise(
            Metered {
                wire: wa,
                peer: B,
                drained: 0,
            },
            INNER_BUDGET,
            A,
            B,
            Draws::of(A),
        ))
        .build()
        .expect("nœud");
    let mut b = Side::new(B, A, wb, Draws::of(B));
    for ms in (0..2_000).step_by(10) {
        a.step(at(ms)).expect("pas");
        b.step(ms);
    }
    let mut refused = 0;
    for (n, ms) in [(0, 2_000), (1, 2_100), (2, 2_200)] {
        let entity = format!("/t1/c42/obs/track/gros{n}");
        host.push(write(&entity, Priority::Flash, &[7; 1_500]));
        for ms in [ms, ms + 10] {
            let notices = a.step(at(ms)).expect("pas");
            refused += send_failures(&notices);
        }
    }
    assert_eq!(refused, 3, "un crédit perdu retiendrait les suivantes");
}

/// Un fil en clair dont l'essai ouvre et ferme le lien à session.
struct Switch {
    wire: Wire,
    events: Rc<RefCell<VecDeque<LinkChange>>>,
    up: bool,
}

impl Transport for Switch {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.wire.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.wire.poll_recv()
    }
}

impl SessionTransport for Switch {
    type Error = EntropyError;

    fn is_up(&self, _peer: &NodeId) -> bool {
        self.up
    }

    fn poll(&mut self, _now: Millis) -> Result<(), Self::Error> {
        Ok(())
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        let change = self.events.borrow_mut().pop_front()?;
        self.up = change != LinkChange::Closed;
        Some((neighbor(B), change))
    }

    fn more_to_read(&self) -> bool {
        false
    }

    fn close(&mut self, _peer: &NodeId) {
        unreachable!("la façade ne ferme aucun lien à session (#473)");
    }

    fn reopen(&mut self, _peer: &NodeId) {
        unreachable!("la façade ne rouvre aucun lien à session (#473)");
    }
}

#[test]
fn a_link_closed_then_reopened_gets_no_resend_of_an_earlier_alert() {
    const ALERT: &[u8] = b"alerte-avant-coupure";
    // Sans coupure, les deux renvois partent : l'essai les verrait.
    for (cut, sent) in [(false, 3), (true, 1)] {
        let (host, wire) = (Host::default(), Wire::alone(A));
        let outbox = wire.outbox.clone();
        let alerts = || {
            let carries = |frame: &Frame| frame.bytes.windows(ALERT.len()).any(|w| w == ALERT);
            outbox.borrow().iter().filter(|(_, f)| carries(f)).count()
        };
        let events = Rc::new(RefCell::new(VecDeque::from([LinkChange::Opened])));
        let mut node = builder(A, B, &host)
            .session_transport(Switch {
                wire,
                events: Rc::clone(&events),
                up: false,
            })
            .build()
            .expect("nœud");
        let mut step = |ms| {
            assert_eq!(node.step(at(ms)).expect("pas"), []);
            node.next_deadline().expect("échéance")
        };
        step(0);
        host.push(write("/t1/c42/obs/track/a", Priority::Flash, ALERT));
        // Le voisin muet n'amorce pas le lien : l'alerte ne part qu'au bout de quelques secondes.
        for ms in (10..=9_010).step_by(1_000) {
            step(ms);
        }
        assert_eq!(alerts(), 1);
        assert_eq!(step(9_020), at(12_010).unix, "le renvoi dû réveille l'hôte");
        if cut {
            events.borrow_mut().push_back(LinkChange::Closed);
            step(9_030);
            // Lien fermé : ni renvoi ni échéance de renvoi, le seul réveil de l'ouverture.
            assert_eq!(step(12_010), at(12_510).unix);
            assert_eq!(alerts(), 1);
            events.borrow_mut().push_back(LinkChange::Opened);
        }
        for ms in (12_010..=30_010).step_by(1_000) {
            step(ms);
        }
        assert_eq!(alerts(), sent, "coupure : {cut}");
    }
}

fn socket() -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
    let address = socket.local_addr().expect("adresse");
    (socket, address)
}

#[test]
fn two_nodes_over_loopback_udp_publish_each_others_writes() {
    let sockets = [socket(), socket()];
    let addresses = [sockets[0].1, sockets[1].1];
    let hosts = [Host::default(), Host::default()];
    let mut nodes: Vec<_> = sockets
        .into_iter()
        .enumerate()
        .map(|(side, (socket, _))| {
            let (me, peer) = [(A, B), (B, A)][side];
            let udp = UdpTransport::from_socket(socket, addresses[1 - side], neighbor(peer))
                .expect("transport");
            let budget = udp.budget().0;
            builder(me, peer, &hosts[side])
                .session_transport(noise(udp, budget, me, peer, Draws::of(me)))
                .build()
                .expect("nœud")
        })
        .collect();
    for (side, value) in [b"de a", b"de b"].iter().enumerate() {
        let entity = format!("/t1/c42/obs/track/u{side}");
        hosts[side].push(write(&entity, Priority::Flash, *value));
    }
    let heard = |host: &Host, value: &[u8]| host.published().iter().any(|(_, v)| v == value);
    let start = Instant::now();
    while !(heard(&hosts[0], b"de b") && heard(&hosts[1], b"de a")) {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "pas synchronisés"
        );
        for node in &mut nodes {
            let ms = u64::try_from(start.elapsed().as_millis()).expect("durée");
            node.step(at(ms)).expect("pas");
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
