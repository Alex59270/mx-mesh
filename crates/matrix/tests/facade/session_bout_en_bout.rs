//! Remplacement, renouvellement, voisin absent ou à la mauvaise clé : la façade sur des liens
//! `noise`, d'un bout à l'autre.

use core::num::NonZeroUsize;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::mx_core::{Millis, NodeId, Priority};
use matrix::ports::{
    Destination, Frame, LinkChange, ReleasedBytes, SessionTransport, Store, Transport,
    TransportError,
};
use matrix::{FrameBudget, Node, NodeBuilder, Notice};
use mx_crypto_link::{
    DelayMillis, HandshakeError, HandshakeTiming, LinkBudget, LinkKey, NoiseIdentity, NoiseLink,
};
use mx_engine::DEFAULT_SYNC_PERIOD;
use mx_metrics::LinkKey as MeteredLink;
use mx_store_redb::RedbStore;

use crate::common::{at, config_for, key, neighbor, registry, signer, write, Host, Wire, START};
use crate::session::{data_frames, noise, Draws, Link, Metered, Side, A, B, INNER_BUDGET};

const C: u8 = 3;

fn state(side_host: &Host, name: &str) {
    let entity = format!("/t1/c42/state/status/{name}");
    side_host.push(write(
        &entity,
        Priority::Immediate,
        &[0x82, 0x00, 0x41, 0x33],
    ));
}

fn published<T: Transport, S: Store>(side: &Side<T, S>, name: &str) -> bool {
    let entity = format!("/t1/c42/state/status/{name}");
    side.host.published().iter().any(|(e, _)| *e == entity)
}

fn missing<T: Transport, S: Store>(side: &Side<T, S>, names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|name| !published(side, name))
        .cloned()
        .collect()
}

/// Dossier d'un journal sur disque, supprimé à la fin.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static DIRS: AtomicUsize = AtomicUsize::new(0);
        let number = DIRS.fetch_add(1, Ordering::Relaxed);
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("session-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).expect("dossier");
        Self(path)
    }

    fn journal(&self, me: u8) -> RedbStore {
        RedbStore::open(self.0.join("journal.redb"), "t1", key(me)).expect("journal")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Un lien `noise` dont l'essai compte les renouvellements rendus à la façade.
struct Observed {
    link: NoiseLink<Metered, Draws>,
    renewed: Rc<Cell<usize>>,
}

impl Transport for Observed {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.link.send(to, frame)
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.link.poll_recv()
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.link.poll_released(now)
    }
}

impl SessionTransport for Observed {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        SessionTransport::is_up(&self.link, peer)
    }

    fn poll(&mut self, now: Millis) -> Result<(), Self::Error> {
        self.link.poll(now)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        let event = SessionTransport::poll_event(&mut self.link);
        if matches!(event, Some((_, LinkChange::Renewed))) {
            self.renewed.set(self.renewed.get() + 1);
        }
        event
    }

    fn more_to_read(&self) -> bool {
        self.link.more_to_read()
    }

    fn close(&mut self, peer: &NodeId) {
        self.link.close(peer);
    }

    fn reopen(&mut self, peer: &NodeId) {
        self.link.reopen(peer);
    }
}

/// Ce que l'essai relève et règle sur le lien d'un nœud.
#[derive(Clone, Default)]
struct Probe {
    /// Renouvellements rendus à la façade.
    renewed: Rc<Cell<usize>>,
}

/// Un nœud dont le fil annonce ses octets écoulés, et dont le crédit vers son voisin est de deux
/// petites trames : un octet jamais rendu bloque le lien.
fn credited<S: Store>(
    me: u8,
    peer: u8,
    wire: Wire,
    entropy: Draws,
    timing: HandshakeTiming,
    store: S,
    probe: &Probe,
) -> Side<Observed, S> {
    let host = Host::default();
    let inbox = wire.inbox.clone();
    let wire = Metered {
        wire,
        peer,
        drained: 0,
    };
    let identity =
        NoiseIdentity::new(LinkKey::new([0x40 + me; 32]), &signer(me)).expect("identité");
    let link = NoiseLink::open(
        wire,
        identity,
        neighbor(peer),
        timing,
        entropy,
        LinkBudget(INNER_BUDGET),
    )
    .expect("lien");
    let link = Observed {
        link,
        renewed: Rc::clone(&probe.renewed),
    };
    let node = NodeBuilder::new(config_for(me, ""))
        .adapter(host.clone())
        .registry(registry(&[A, B]))
        .neighbor(neighbor(peer))
        .frame_budget(neighbor(peer), FrameBudget(300))
        .link_credit(neighbor(peer), NonZeroUsize::new(2).expect("non nul"))
        .store(store)
        .session_transport(link)
        .build()
        .expect("nœud");
    Side {
        node,
        host,
        inbox,
        notices: Vec::new(),
    }
}

fn run<T: Transport, S: Store, R: Store>(
    a: &mut Side<T, S>,
    b: &mut Side<T, R>,
    from: u64,
    ms: u64,
) {
    for now in (from..from + ms).step_by(10) {
        a.step(now);
        b.step(now);
    }
}

fn write_states<T: Transport, S: Store>(side: &Side<T, S>, prefix: &str) -> Vec<String> {
    (0..12)
        .map(|n| {
            let name = format!("{prefix}{n}");
            state(&side.host, &name);
            name
        })
        .collect()
}

#[test]
fn a_restarted_neighbor_gets_every_waiting_state_and_so_does_the_node_it_left() {
    let scratch = Scratch::new();
    let (wa, wb) = Wire::pair(A, B);
    let timing = HandshakeTiming::default();
    let mut a = credited(
        A,
        B,
        wa,
        Draws::of(A),
        timing,
        mx_store_mem::MemStore::default(),
        &Probe::default(),
    );
    let probe = Probe::default();
    let journal = scratch.journal(B);
    let mut b = credited(B, A, wb.clone(), Draws::of(B), timing, journal, &probe);
    run(&mut a, &mut b, 0, 2_000);

    // Écrit des deux côtés, parti sur le fil, jamais arrivé : le voisin s'arrête.
    let from_a = write_states(&a, "de-a-");
    let from_b = write_states(&b, "de-b-");
    a.step(2_000);
    b.step(2_000);
    a.inbox.borrow_mut().clear();
    b.inbox.borrow_mut().clear();
    drop(b);
    a.step(2_010);
    a.inbox.borrow_mut().clear();
    let journal = scratch.journal(B);
    let mut b = credited(B, A, wb, Draws::of(0x20), timing, journal, &probe);
    let (mut sent, mut restarted_the_link) = (sent_frames(&a), false);
    for now in (2_020..7_020).step_by(10) {
        a.step(now);
        b.step(now);
        restarted_the_link |= sent_frames(&a) < sent;
        sent = sent_frames(&a);
    }
    // Les compteurs d'un lien repartent de zéro quand le moteur le ferme puis l'ouvre.
    assert!(restarted_the_link, "ni fermeture ni ouverture");
    assert_eq!(missing(&a, &from_b), Vec::<String>::new());
    assert_eq!(missing(&b, &from_a), Vec::<String>::new());

    let after_a = write_states(&a, "apres-a-");
    let after_b = write_states(&b, "apres-b-");
    run(&mut a, &mut b, 7_020, 2_000);
    assert_eq!(missing(&a, &after_b), Vec::<String>::new());
    assert_eq!(missing(&b, &after_a), Vec::<String>::new());
}

const HOUR: u64 = 3_600_000;

fn asks_for_a_session<T: Transport, S: Store>(side: &Side<T, S>) -> bool {
    let inbox = side.inbox.borrow();
    inbox.iter().any(|(_, f)| f.bytes.first() == Some(&1))
}

/// L'instant du pas suivant d'un hôte qui suit l'échéance et se réveille sur une trame arrivée.
fn next_step<T: Transport, S: Store>(sides: &[&mut Side<T, S>; 2], now: u64) -> u64 {
    if sides.iter().any(|s| !s.inbox.borrow().is_empty()) {
        return now + 1;
    }
    sides
        .iter()
        .filter_map(|s| s.node.next_deadline())
        .map(|deadline| deadline.0.saturating_sub(START))
        .min()
        .expect("échéance")
        .max(now + 1)
}

/// Mène les deux nœuds à l'échéance jusqu'à `until`, `after` voyant chaque pas.
fn follow<T: Transport, S: Store>(
    a: &mut Side<T, S>,
    b: &mut Side<T, S>,
    from: u64,
    until: u64,
    mut after: impl FnMut(&mut Side<T, S>, &mut Side<T, S>, u64),
) -> u64 {
    let mut now = from;
    // Bien plus de pas qu'il n'en faut : un fil jamais vidé ne retient pas l'essai.
    for _ in 0..100_000 {
        if now >= until {
            return now;
        }
        a.step(now);
        b.step(now);
        after(a, b, now);
        now = next_step(&[&mut *a, &mut *b], now);
    }
    panic!("toujours avant {until} ms, à {now} ms");
}

fn sent_frames<T: Transport, S: Store>(side: &Side<T, S>) -> u64 {
    let snapshot = side.node.metrics();
    snapshot
        .link(MeteredLink(0))
        .map_or(0, |traffic| traffic.frames())
}

#[test]
fn a_renewed_session_loses_nothing_and_the_engine_sees_no_link_closed_or_opened() {
    let (wa, wb) = Wire::pair(A, B);
    let mut timing = HandshakeTiming::default();
    timing.renew_after = DelayMillis(HOUR);
    let (pa, pb) = (Probe::default(), Probe::default());
    let memory = mx_store_mem::MemStore::default;
    let mut a = credited(A, B, wa, Draws::of(A), timing, memory(), &pa);
    let mut b = credited(B, A, wb, Draws::of(B), timing, memory(), &pb);
    run(&mut a, &mut b, 0, 2_000);
    let mut names = [write_states(&a, "avant-a-"), write_states(&b, "avant-b-")];
    let mut during = 0;
    let mut counted = [0, 0];
    // Bien au-delà des 30 min d'attente de plus du nœud au plus grand `NodeId`.
    let now = follow(&mut a, &mut b, 2_000, 2 * HOUR - 60_000, |a, b, now| {
        for (side, before) in [&*a, &*b].into_iter().zip(&mut counted) {
            let sent = sent_frames(side);
            assert!(sent >= *before, "lien fermé dans le moteur à {now} ms");
            *before = sent;
        }
        let renewing = asks_for_a_session(a) || asks_for_a_session(b);
        if now > HOUR - 60_000 && renewing && during < 6 {
            let name = [format!("pendant-a-{during}"), format!("pendant-b-{during}")];
            state(&a.host, &name[0]);
            state(&b.host, &name[1]);
            names[0].push(name[0].clone());
            names[1].push(name[1].clone());
            during += 1;
        }
    });
    assert!(pa.renewed.get() > 0, "aucun renouvellement chez a");
    assert!(pb.renewed.get() > 0, "aucun renouvellement chez b");
    assert!(during > 0, "aucune écriture pendant le renouvellement");
    let after = [write_states(&a, "apres-a-"), write_states(&b, "apres-b-")];
    // Un renvoi perdu attend la réconciliation, 30 s.
    run(&mut a, &mut b, now, 40_000);
    let [from_a, from_b] = names;
    assert_eq!(missing(&b, &from_a), Vec::<String>::new());
    assert_eq!(missing(&a, &from_b), Vec::<String>::new());
    assert_eq!(missing(&b, &after[0]), Vec::<String>::new());
    assert_eq!(missing(&a, &after[1]), Vec::<String>::new());
    assert_eq!(a.notices, []);
    assert_eq!(b.notices, []);
}

/// Des liens `noise` vers des voisins différents derrière un seul transport, dont l'essai garde
/// une poignée.
#[derive(Clone)]
struct Several {
    links: Rc<RefCell<Vec<(NodeId, Link)>>>,
    next: usize,
}

impl Several {
    fn new(links: Vec<(NodeId, Link)>) -> Self {
        Self {
            links: Rc::new(RefCell::new(links)),
            next: 0,
        }
    }
}

impl Transport for Several {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let mut links = self.links.borrow_mut();
        let link = links
            .iter_mut()
            .find(|(peer, _)| *to == Destination::Peer(*peer));
        match link {
            Some((_, link)) => link.send(to, frame),
            None => Err(TransportError::Unreachable),
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let mut links = self.links.borrow_mut();
        let count = links.len();
        for _ in 0..count {
            let at = self.next % count;
            self.next = at + 1;
            let received = links.get_mut(at).and_then(|(_, link)| link.poll_recv());
            if received.is_some() {
                return received;
            }
        }
        None
    }
}

impl SessionTransport for Several {
    type Error = HandshakeError;

    fn is_up(&self, peer: &NodeId) -> bool {
        self.links
            .borrow()
            .iter()
            .any(|(_, link)| SessionTransport::is_up(link, peer))
    }

    fn poll(&mut self, now: Millis) -> Result<(), Self::Error> {
        let mut result = Ok(());
        for (_, link) in self.links.borrow_mut().iter_mut() {
            let polled = link.poll(now);
            result = result.and(polled);
        }
        result
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        let mut links = self.links.borrow_mut();
        links
            .iter_mut()
            .find_map(|(_, link)| SessionTransport::poll_event(link))
    }

    fn more_to_read(&self) -> bool {
        self.links
            .borrow()
            .iter()
            .any(|(_, link)| link.more_to_read())
    }

    fn close(&mut self, peer: &NodeId) {
        for (_, link) in self.links.borrow_mut().iter_mut() {
            link.close(peer);
        }
    }

    fn reopen(&mut self, peer: &NodeId) {
        for (_, link) in self.links.borrow_mut().iter_mut() {
            link.reopen(peer);
        }
    }
}

/// Le troisième voisin, à côté du voisin sain.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Third {
    None,
    /// Rien n'est jamais reçu de lui.
    Absent,
    /// La session s'ouvre, puis il ne répond plus.
    Mute,
    /// Il a une autre identité que celle déclarée : la poignée de main le refuse dès son
    /// prologue, qui porte les deux identités.
    WrongKey,
}

struct Hub {
    node: Node<Host, Several>,
    host: Host,
    links: Several,
    /// Ce qu'a reçu le troisième voisin, et ce qu'il émet.
    third: Wire,
    other: Option<Link>,
    /// Trames de données arrivées au troisième voisin.
    mx_to_third: usize,
    notices: Vec<Notice>,
}

fn hub(third: Third) -> (Hub, Side) {
    let (ab, ba) = Wire::pair(A, B);
    let (ac, ca) = Wire::pair(A, C);
    let mut links = vec![(neighbor(B), noise(ab, INNER_BUDGET, A, B, Draws::of(A)))];
    let mut other = None;
    if third != Third::None {
        links.push((neighbor(C), noise(ac, INNER_BUDGET, A, C, Draws::of(0x30))));
        let identity = if third == Third::WrongKey { 0x99 } else { C };
        if third != Third::Absent {
            let identity = NoiseIdentity::new(LinkKey::new([0x40 + C; 32]), &signer(identity))
                .expect("identité");
            other = Some(
                NoiseLink::open(
                    ca.clone(),
                    identity,
                    neighbor(A),
                    HandshakeTiming::default(),
                    Draws::of(C),
                    LinkBudget(INNER_BUDGET),
                )
                .expect("lien"),
            );
        }
    }
    let links = Several::new(links);
    let host = Host::default();
    let mut builder = NodeBuilder::new(config_for(A, ""))
        .adapter(host.clone())
        .registry(registry(&[A, B, C]))
        .neighbor(neighbor(B));
    if third != Third::None {
        builder = builder.neighbor(neighbor(C));
    }
    let node = builder
        .session_transport(links.clone())
        .build()
        .expect("nœud");
    let b_host = Host::default();
    let b_inbox = ba.inbox.clone();
    let b = Side {
        node: NodeBuilder::new(config_for(B, ""))
            .adapter(b_host.clone())
            .registry(registry(&[A, B, C]))
            .neighbor(neighbor(A))
            .session_transport(noise(ba, INNER_BUDGET, B, A, Draws::of(B)))
            .build()
            .expect("nœud"),
        host: b_host,
        inbox: b_inbox,
        notices: Vec::new(),
    };
    let hub = Hub {
        node,
        host,
        links,
        third: ca,
        other,
        mx_to_third: 0,
        notices: Vec::new(),
    };
    (hub, b)
}

impl Hub {
    fn step(&mut self, ms: u64) {
        self.notices
            .extend(self.node.step(at(ms)).expect("pas du nœud"));
    }

    /// Le troisième voisin lit et mène son lien, sans moteur.
    fn step_third(&mut self, ms: u64) {
        self.mx_to_third += data_frames(&self.third.inbox);
        let Some(link) = &mut self.other else {
            return;
        };
        while link.poll_recv().is_some() || link.poll_event().is_some() {}
        link.poll(Millis(ms)).expect("poignée");
        while link.poll_event().is_some() {}
    }
}

/// Instant de publication, des deux côtés, d'écritures faites à heures fixes.
fn cadence(third: Third) -> (Vec<u64>, Vec<u64>, Hub) {
    let (mut a, mut b) = hub(third);
    let (mut at_a, mut at_b) = (Vec::new(), Vec::new());
    let (mut seen_a, mut seen_b) = (0, 0);
    for ms in (0..60_000).step_by(10) {
        if (2_000..50_000).contains(&ms) && ms % 500 == 0 {
            state(&a.host, &format!("de-a-{ms}"));
            state(&b.host, &format!("de-b-{ms}"));
        }
        if third == Third::Mute && ms == 1_000 {
            let session = a.other.as_ref().and_then(NoiseLink::session);
            assert!(session.is_some(), "jamais ouverte chez le voisin muet");
            assert!(a.links.is_up(&neighbor(C)), "jamais ouverte ici");
        }
        a.step(ms);
        b.step(ms);
        if third != Third::Mute || ms < 1_000 {
            a.step_third(ms);
        }
        for _ in seen_a..a.host.published().len() {
            at_a.push(ms);
        }
        seen_a = a.host.published().len();
        for _ in seen_b..b.host.published().len() {
            at_b.push(ms);
        }
        seen_b = b.host.published().len();
    }
    (at_a, at_b, a)
}

#[test]
fn a_neighbor_that_never_opens_or_stops_answering_costs_the_healthy_one_nothing() {
    let (alone_a, alone_b, _) = cadence(Third::None);
    // Les écritures d'un nœud sont publiées chez lui aussi.
    assert_eq!(alone_a.len(), 2 * 96);
    assert_eq!(alone_b.len(), 2 * 96);
    for third in [Third::Absent, Third::Mute, Third::WrongKey] {
        let (a, b, _) = cadence(third);
        assert_eq!(a, alone_a, "{third:?}");
        assert_eq!(b, alone_b, "{third:?}");
    }
}

#[test]
fn a_neighbor_with_a_wrong_key_is_never_open_and_is_sent_nothing_of_mx() {
    let (_, _, hub) = cadence(Third::WrongKey);
    assert!(!hub.links.is_up(&neighbor(C)));
    assert!(hub.links.is_up(&neighbor(B)));
    assert_eq!(hub.mx_to_third, 0);
    assert_eq!(hub.notices, []);
}

/// Place des messages de poignée de main illisibles entre les trames du fil.
fn interleave(inbox: &crate::common::Queue, peer: NodeId) {
    let waiting: Vec<_> = inbox.borrow_mut().drain(..).collect();
    for (n, frame) in (0_u64..).zip(waiting) {
        for m in 0..3 {
            let mut bytes = vec![1; 33];
            bytes[1..9].copy_from_slice(&(n * 3 + m).to_le_bytes());
            inbox.borrow_mut().push_back((peer, Frame { bytes }));
        }
        inbox.borrow_mut().push_back(frame);
    }
}

#[test]
fn a_host_that_follows_the_deadline_reads_everything_that_waits() {
    let (wa, wb) = Wire::pair(A, B);
    let mut a = Side::new(A, B, wa, Draws::of(A));
    let mut b = Side::new(B, A, wb, Draws::of(B));
    run(&mut a, &mut b, 0, 2_000);
    let names: Vec<_> = (0..40).map(|n| format!("melee{n}")).collect();
    for (n, name) in names.iter().enumerate() {
        state(&b.host, name);
        b.step(2_000 + u64::try_from(n).expect("indice"));
    }
    interleave(&a.inbox, neighbor(B));
    // Le même instant : seule l'échéance rappelle l'hôte, dans la limite de ce qui attendait.
    let waiting = a.inbox.borrow().len();
    for _ in 0..=waiting {
        a.step(2_100);
        if a.node.next_deadline().map(|t| t.0) != Some(0) {
            break;
        }
    }
    assert_eq!(a.inbox.borrow().len(), 0);
    assert_eq!(missing(&a, &names), Vec::<String>::new());
}

fn drop_data(inbox: &crate::common::Queue) {
    inbox
        .borrow_mut()
        .retain(|(_, frame)| frame.bytes.first() != Some(&4));
}

#[test]
fn a_renewal_restarts_the_exchange_of_what_was_lost_without_waiting_for_the_period() {
    let (wa, wb) = Wire::pair(A, B);
    let mut timing = HandshakeTiming::default();
    // Au milieu d'une période de réconciliation, pour que seul le renouvellement rattrape.
    let due = HOUR + DEFAULT_SYNC_PERIOD.0 / 2;
    timing.renew_after = DelayMillis(due);
    let (pa, pb) = (Probe::default(), Probe::default());
    let memory = mx_store_mem::MemStore::default;
    let mut a = credited(A, B, wa, Draws::of(A), timing, memory(), &pa);
    let mut b = credited(B, A, wb, Draws::of(B), timing, memory(), &pb);
    run(&mut a, &mut b, 0, 2_000);
    // Les liens s'ouvrent dans la première seconde : le renouvellement est dû peu après `due`.
    run(&mut a, &mut b, due - 5_000, 4_000);
    let lost = [write_states(&a, "perdu-a-"), write_states(&b, "perdu-b-")];
    // Toutes les données se perdent jusqu'à ce qu'un nœud apprenne le renouvellement ; ce
    // qu'il émet à ce pas-là passe.
    let unaware = || (pa.renewed.get(), pb.renewed.get()) == (0, 0);
    let mut now = due - 1_000;
    while unaware() && now < due + 5_000 {
        a.step(now);
        if unaware() {
            drop_data(&b.inbox);
        }
        b.step(now);
        if unaware() {
            drop_data(&a.inbox);
        }
        now += 10;
    }
    // Rien n'a encore été rattrapé quand le premier nœud apprend le renouvellement.
    assert_eq!(missing(&b, &lost[0]), lost[0]);
    assert_eq!(missing(&a, &lost[1]), lost[1]);
    run(&mut a, &mut b, now, 1_000);
    assert_eq!((pa.renewed.get(), pb.renewed.get()), (1, 1));
    assert_eq!(missing(&b, &lost[0]), Vec::<String>::new());
    assert_eq!(missing(&a, &lost[1]), Vec::<String>::new());
}

#[test]
fn announced_credit_leaves_no_link_blocked_after_a_replacement_then_a_renewal() {
    let (wa, wb) = Wire::pair(A, B);
    let mut timing = HandshakeTiming::default();
    timing.renew_after = DelayMillis(HOUR);
    let memory = mx_store_mem::MemStore::default;
    let (pa, pb) = (Probe::default(), Probe::default());
    let mut a = credited(A, B, wa, Draws::of(A), timing, memory(), &pa);
    let mut b = credited(B, A, wb.clone(), Draws::of(B), timing, memory(), &pb);
    run(&mut a, &mut b, 0, 2_000);
    // Du crédit reste dépensé quand le voisin s'arrête.
    write_states(&a, "en-vol-");
    a.step(2_000);
    b.inbox.borrow_mut().clear();
    drop(b);
    let mut b = credited(B, A, wb, Draws::of(0x20), timing, memory(), &pb);
    run(&mut a, &mut b, 2_010, 5_000);
    let replaced = write_states(&a, "remplace-");
    run(&mut a, &mut b, 7_010, 2_000);
    assert_eq!(missing(&b, &replaced), Vec::<String>::new());

    let now = follow(&mut a, &mut b, 9_010, 2 * HOUR - 60_000, |_, _, _| {});
    assert!(pa.renewed.get() > 0, "aucun renouvellement chez a");
    assert!(pb.renewed.get() > 0, "aucun renouvellement chez b");
    let from_a = write_states(&a, "renouvele-a-");
    let from_b = write_states(&b, "renouvele-b-");
    run(&mut a, &mut b, now, 2_000);
    assert_eq!(missing(&b, &from_a), Vec::<String>::new());
    assert_eq!(missing(&a, &from_b), Vec::<String>::new());
    assert_eq!(a.notices, []);
}
