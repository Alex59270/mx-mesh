//! Les lignes d'état : une par voisin, puis le serveur TAK.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::io::Write;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId};
use matrix::ports::{
    Destination, Frame, LinkChange, ReleasedBytes, SessionTransport, Transport, TransportError,
};
use mx_adapter_cot::{ClientStatus, ConnectionState, CotLimits, Refusals};

use crate::run::say;
use crate::{hex, Link, LinkCounters};

/// Intervalle entre deux lignes d'état sans changement.
const PERIOD: Millis = Millis(10_000);
/// Intervalle le plus court entre deux lignes quand l'état change.
const FLOOR: Millis = Millis(1_000);
/// Silence du voisin à partir duquel il est dit.
const SILENT: Millis = Millis(90_000);

/// Transport dont les compteurs de lien se lisent.
pub trait Counted: Transport {
    /// Les compteurs de chaque lien, avec son voisin ; jamais additionnés.
    fn each_counters(&self) -> impl Iterator<Item = (NodeId, LinkCounters)> + '_;
}

impl Counted for Link {
    fn each_counters(&self) -> impl Iterator<Item = (NodeId, LinkCounters)> + '_ {
        Link::each_counters(self)
    }
}

/// Ce qu'un [`Watched`] a rendu et compté, que l'hôte lit alors que le nœud tient le transport.
#[derive(Debug, Clone, Default)]
pub struct Sight(Rc<RefCell<HashMap<NodeId, Seen>>>);

#[derive(Debug, Clone, Copy, Default)]
struct Seen {
    frames: u64,
    counters: LinkCounters,
}

impl Sight {
    /// Ce qui a été vu de `neighbor`, rien s'il n'a jamais été noté.
    fn of(&self, neighbor: NodeId) -> Seen {
        self.0.borrow().get(&neighbor).copied().unwrap_or_default()
    }
}

/// Transport qui note dans une [`Sight`], par voisin, les trames qu'il rend et les compteurs.
#[derive(Debug)]
pub struct Watched<T> {
    inner: T,
    sight: Sight,
}

impl<T: Counted> Watched<T> {
    #[must_use]
    pub fn new(inner: T) -> (Self, Sight) {
        let sight = Sight::default();
        let watched = Self {
            inner,
            sight: sight.clone(),
        };
        (watched, sight)
    }
}

impl<T: Counted> Transport for Watched<T> {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let sent = self.inner.send(to, frame);
        self.note(None);
        sent
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let received = self.inner.poll_recv();
        self.note(received.as_ref().map(|(from, _)| *from));
        received
    }

    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        self.inner.poll_released(now)
    }
}

impl<T: Counted + SessionTransport> SessionTransport for Watched<T> {
    type Error = T::Error;

    fn is_up(&self, peer: &NodeId) -> bool {
        self.inner.is_up(peer)
    }

    fn poll(&mut self, now: Millis) -> Result<(), T::Error> {
        self.inner.poll(now)
    }

    fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
        self.inner.poll_event()
    }

    fn more_to_read(&self) -> bool {
        self.inner.more_to_read()
    }

    fn close(&mut self, peer: &NodeId) {
        self.inner.close(peer);
    }

    fn reopen(&mut self, peer: &NodeId) {
        self.inner.reopen(peer);
    }
}

impl<T: Counted> Watched<T> {
    fn note(&mut self, from: Option<NodeId>) {
        let mut seen = self.sight.0.borrow_mut();
        for (neighbor, counters) in self.inner.each_counters() {
            seen.entry(neighbor).or_default().counters = counters;
        }
        if let Some(from) = from {
            let noted = seen.entry(from).or_default();
            noted.frames = noted.frames.saturating_add(1);
        }
    }
}

/// Le serveur TAK : où en est le client, et ce que l'adaptateur a refusé.
type TakSource<'a> = Box<dyn Fn() -> Option<(ClientStatus, Refusals)> + 'a>;

/// Ce dont la boucle tire les lignes d'état.
pub struct Status<'a> {
    neighbors: Vec<Neighbor>,
    sight: Sight,
    tak: TakSource<'a>,
    /// Au premier appel de [`Status::say`], d'où compte le silence d'un voisin jamais entendu.
    started: Option<Millis>,
    /// L'instant des dernières lignes et ce qu'elles disaient de l'état.
    said: Option<(Millis, State)>,
}

#[derive(Debug, Clone, Copy)]
struct Neighbor {
    id: NodeId,
    heard: Option<Heard>,
}

/// La dernière trame d'un voisin.
#[derive(Debug, Clone, Copy)]
struct Heard {
    at: Millis,
    frames: u64,
    /// Trames au sceau faux ou de clé inconnue comptées jusque-là.
    rejected: u64,
}

/// Ce dont un changement fait dire les lignes sans attendre.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    links: Vec<LinkState>,
    tak: Option<ConnectionState>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LinkState {
    heard: bool,
    silent: bool,
}

impl fmt::Debug for Status<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Status")
            .field("neighbors", &self.neighbors)
            .finish_non_exhaustive()
    }
}

impl<'a> Status<'a> {
    /// `neighbor` est un voisin, `sight` ce que le transport a vu, `tak` rend `None` sans
    /// serveur TAK.
    pub fn new(
        neighbor: NodeId,
        sight: Sight,
        tak: impl Fn() -> Option<(ClientStatus, Refusals)> + 'a,
    ) -> Self {
        Self {
            neighbors: vec![Neighbor {
                id: neighbor,
                heard: None,
            }],
            sight,
            tak: Box::new(tak),
            started: None,
            said: None,
        }
    }

    /// Un voisin de plus, avec sa ligne après celles des voisins déjà donnés. Les donner dans
    /// l'ordre des liens du fichier : leur rang départage deux clés qui commencent pareil.
    #[must_use]
    pub fn with_neighbor(mut self, neighbor: NodeId) -> Self {
        self.neighbors.push(Neighbor {
            id: neighbor,
            heard: None,
        });
        self
    }

    /// Le nom d'un voisin dans les messages : le début de sa clé, suivi du rang de son lien
    /// quand un autre voisin a le même.
    pub(crate) fn name(&self, neighbor: NodeId) -> String {
        name(&self.neighbors, neighbor)
    }

    /// Écrit les lignes d'état si [`PERIOD`] est passée depuis les dernières, ou [`FLOOR`] et que
    /// l'état a changé : un état passé avant n'est pas dit. `now` est le temps monotone.
    pub(crate) fn say(&mut self, now: Millis, report: &mut dyn Write) {
        self.say_after(now, PERIOD, FLOOR, report);
    }

    /// À l'arrêt : un changement que [`FLOOR`] retient est dit tout de suite, rien d'autre.
    pub(crate) fn flush(&mut self, now: Millis, report: &mut dyn Write) {
        self.say_after(now, Millis(u64::MAX), Millis(0), report);
    }

    fn say_after(&mut self, now: Millis, period: Millis, floor: Millis, report: &mut dyn Write) {
        let started = *self.started.get_or_insert(now);
        let mut links = Vec::with_capacity(self.neighbors.len());
        let mut lines = Vec::with_capacity(self.neighbors.len());
        let names: Vec<_> = self.neighbors.iter().map(|it| self.name(it.id)).collect();
        for (neighbor, key) in self.neighbors.iter_mut().zip(names) {
            let seen = self.sight.of(neighbor.id);
            if seen.frames != neighbor.heard.map_or(0, |heard| heard.frames) {
                neighbor.heard = Some(Heard {
                    at: now,
                    frames: seen.frames,
                    rejected: rejected(&seen.counters),
                });
            }
            let since = neighbor.heard.map_or(started, |heard| heard.at);
            let age = Millis(now.0.saturating_sub(since.0));
            let link = LinkState {
                heard: neighbor.heard.is_some(),
                silent: age.0 >= SILENT.0,
            };
            links.push(link);
            lines.push(neighbor_line(&key, neighbor, link, age, &seen.counters));
        }
        let tak = (self.tak)();
        let state = State {
            links,
            tak: tak.map(|(client, _)| client.state),
        };
        if self.said.as_ref().is_some_and(|(at, said)| {
            let wait = if *said == state { period } else { floor };
            now.0.saturating_sub(at.0) < wait.0
        }) {
            return;
        }
        self.said = Some((now, state));
        for line in lines {
            say(report, &line);
        }
        if let Some((client, refusals)) = tak {
            say(report, &tak_line(&client, &refusals));
            let full = refusals
                .too_many_uids
                .saturating_add(client.publication.too_many_uids);
            if full > 0 {
                // La borne avec laquelle `Config::assemble` construit l'adaptateur.
                let limit = CotLimits::default().tracked_uids;
                say(
                    report,
                    &format!(
                        "serveur TAK : {full} refus d'objets neufs, {limit} objets déjà suivis ; \
                         ceux dont la validité est longue gardent leur place, même après un \
                         redémarrage"
                    ),
                );
            }
        }
    }
}

fn name(neighbors: &[Neighbor], neighbor: NodeId) -> String {
    let key = hex::short(&neighbor.0);
    let shared = neighbors
        .iter()
        .any(|it| it.id != neighbor && hex::short(&it.id.0) == key);
    match neighbors.iter().position(|it| it.id == neighbor) {
        Some(index) if shared => format!("{key} (lien {})", index.saturating_add(1)),
        _ => key,
    }
}

fn neighbor_line(
    key: &str,
    neighbor: &Neighbor,
    state: LinkState,
    age: Millis,
    counters: &LinkCounters,
) -> String {
    let seconds = age.0 / 1_000;
    let mut line = if state.silent {
        format!("voisin {key} : silencieux depuis {seconds} s")
    } else if state.heard {
        format!("voisin {key} : reçu il y a {seconds} s")
    } else {
        format!("voisin {key} : rien reçu depuis le démarrage ({seconds} s)")
    };
    let link = counters.encrypted.unwrap_or_default();
    let udp = counters.udp;
    let counted = named(&[
        ("mal formées", link.malformed),
        ("autre pair", link.foreign_peer),
        ("clé inconnue", link.unknown_key),
        ("ancienne époque", link.old_epoch),
        ("rejouées", link.replayed),
        ("sceau faux", link.unauthenticated),
        ("autre source", udp.foreign_datagrams),
        ("envois perdus", udp.lost_sends),
        ("erreurs de réception", udp.receive_errors),
    ]);
    if let Some(counted) = counted {
        line = format!("{line} ; {counted}");
    }
    // Refusées depuis la dernière trame reçue : on émet depuis `link.remote`, sans être
    // entendu. L'adresse source n'est pas authentifiée : rien ne dit que c'est le voisin.
    if state.silent && rejected(counters) > neighbor.heard.map_or(0, |heard| heard.rejected) {
        line.push_str(
            " (quelqu'un émet depuis link.remote : comparer link.key, key_id et link.neighbor \
             des deux nœuds)",
        );
    }
    line
}

fn rejected(counters: &LinkCounters) -> u64 {
    counters.encrypted.map_or(0, |link| {
        link.unauthenticated.saturating_add(link.unknown_key)
    })
}

/// Les compteurs non nuls, `None` s'ils le sont tous.
fn named(counters: &[(&str, u64)]) -> Option<String> {
    let said: Vec<String> = counters
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(name, count)| format!("{name} {count}"))
        .collect();
    (!said.is_empty()).then(|| said.join(", "))
}

/// Jamais les octets reçus ni le contenu d'un objet : l'état, des nombres et la dernière fin.
fn tak_line(client: &ClientStatus, refusals: &Refusals) -> String {
    let state = match client.state {
        ConnectionState::Connecting => "connexion",
        ConnectionState::Negotiating => "négociation TLS",
        ConnectionState::Connected => "connecté",
        // `Waiting`, et l'énumération peut grandir.
        _ => "attente",
    };
    let published = client.publication;
    let mut line = format!(
        "serveur TAK : {state} ; reçus {}, publiés {}",
        client.events, published.published
    );
    if let Some(failure) = client
        .last_failure
        .filter(|_| client.state != ConnectionState::Connected)
    {
        line = format!("{line} ; dernière fin : {failure}");
    }
    // Un événement illisible n'est pas offert à l'adaptateur : `refusals` ne le compte pas.
    let refused = named(&[
        ("illisibles", client.rejected_events),
        ("service TAK", refusals.service),
        ("périmés", refusals.expired),
        ("datés dans le futur", refusals.future),
        ("pas plus récents", refusals.not_newer),
        ("autre UID", refusals.other_uid),
        ("collision d'UID", refusals.uid_collision),
        ("file pleine", refusals.queue_full),
    ]);
    if let Some(refused) = refused {
        line = format!("{line} ; refusés : {refused}");
    }
    let unpublished = named(&[
        ("remplacés", published.replaced),
        ("contenu illisible", published.not_cot),
        ("hors de l'espace", published.outside_area),
        ("autre UID", published.other_uid),
        ("type non publié", published.other_type),
        ("venus de ce serveur", published.own_origin),
        ("périmés", published.expired),
        ("datés dans le futur", published.future),
        ("déjà connus", published.already_known),
        ("non écrivables", published.unwritable),
    ]);
    if let Some(unpublished) = unpublished {
        line = format!("{line} ; non publiés : {unpublished}");
    }
    line
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::VecDeque;

    use super::*;

    fn status(sight: &Sight) -> Status<'static> {
        Status::new(NodeId([0xab; 32]), sight.clone(), || None)
    }

    fn said(status: &mut Status<'_>, now: u64) -> String {
        let mut report = Vec::new();
        status.say(Millis(now), &mut report);
        String::from_utf8(report).expect("UTF-8")
    }

    fn see(sight: &Sight, frames: u64, fill: impl FnOnce(&mut LinkCounters)) {
        let mut counters = LinkCounters {
            encrypted: Some(mx_crypto_link::LinkStats::default()),
            ..LinkCounters::default()
        };
        fill(&mut counters);
        let seen = Seen { frames, counters };
        sight.0.borrow_mut().insert(NodeId([0xab; 32]), seen);
    }

    fn link(counters: &mut LinkCounters) -> &mut mx_crypto_link::LinkStats {
        counters.encrypted.as_mut().expect("chiffré")
    }

    #[test]
    fn the_debug_text_names_the_status_and_every_neighbor() {
        let status = status(&Sight::default()).with_neighbor(NodeId([0xcd; 32]));
        let text = format!("{status:?}");
        assert!(text.starts_with("Status {"), "{text}");
        for key in [0xab, 0xcd] {
            let neighbor = format!("{:?}", NodeId([key; 32]));
            assert!(text.contains(&neighbor), "{text}");
        }
    }

    #[test]
    fn silence_is_said_from_90_000_ms_and_lines_every_10_000_ms() {
        let sight = Sight::default();
        let mut status = status(&sight);
        let line = |text: &str| format!("mx-node : voisin abababab : {text}\n");
        assert_eq!(
            said(&mut status, 5_000),
            line("rien reçu depuis le démarrage (0 s)")
        );
        assert_eq!(said(&mut status, 14_999), "");
        assert_eq!(
            said(&mut status, 15_000),
            line("rien reçu depuis le démarrage (10 s)")
        );
        assert_eq!(
            said(&mut status, 94_000),
            line("rien reçu depuis le démarrage (89 s)")
        );
        // Le changement d'état ne suit pas la période.
        assert_eq!(said(&mut status, 95_000), line("silencieux depuis 90 s"));
    }

    #[test]
    fn every_link_counter_is_named_when_not_zero() {
        let sight = Sight::default();
        see(&sight, 1, |counters| {
            let link = link(counters);
            (link.malformed, link.foreign_peer, link.unknown_key) = (1, 2, 3);
            (link.old_epoch, link.replayed, link.unauthenticated) = (4, 5, 6);
            counters.udp.foreign_datagrams = 7;
            counters.udp.lost_sends = 8;
            counters.udp.receive_errors = 9;
        });
        assert_eq!(
            said(&mut status(&sight), 0),
            "mx-node : voisin abababab : reçu il y a 0 s ; mal formées 1, autre pair 2, clé \
             inconnue 3, ancienne époque 4, rejouées 5, sceau faux 6, autre source 7, envois \
             perdus 8, erreurs de réception 9\n"
        );
    }

    #[test]
    fn changes_are_said_at_most_once_in_1_000_ms_and_the_last_one_is_not_lost() {
        let state = Cell::new(ConnectionState::Connecting);
        let mut status = Status::new(NodeId([0xab; 32]), Sight::default(), || {
            let mut client = ClientStatus::default();
            client.state = state.get();
            Some((client, Refusals::default()))
        });
        assert!(said(&mut status, 5_000).contains("TAK : connexion"));
        state.set(ConnectionState::Waiting);
        assert_eq!(said(&mut status, 5_001), "");
        state.set(ConnectionState::Connected);
        assert_eq!(said(&mut status, 5_999), "");
        assert!(said(&mut status, 6_000).contains("TAK : connecté"));
        state.set(ConnectionState::Waiting);
        assert_eq!(said(&mut status, 6_999), "");
        assert!(said(&mut status, 7_000).contains("TAK : attente"));
    }

    /// Seuls les refus postérieurs à la dernière trame disent qu'on émet sans être entendu.
    #[test]
    fn the_key_hint_needs_silence_and_a_refusal_since_the_last_frame() {
        let hint = "comparer link.key";
        for by_key_id in [false, true] {
            let sight = Sight::default();
            let refused = |count, counters: &mut LinkCounters| {
                if by_key_id {
                    link(counters).unknown_key = count;
                } else {
                    link(counters).unauthenticated = count;
                }
            };
            let mut status = status(&sight);
            see(&sight, 1, |counters| refused(2, counters));
            assert!(!said(&mut status, 0).contains(hint));
            assert!(!said(&mut status, 90_000).contains(hint), "refus d'avant");
            see(&sight, 1, |counters| refused(3, counters));
            let line = said(&mut status, 100_000);
            assert!(line.contains("silencieux depuis 100 s"), "{line}");
            assert!(line.contains(hint), "{line}");
            // Une trame revenue efface la conclusion.
            see(&sight, 2, |counters| refused(3, counters));
            let line = said(&mut status, 101_000);
            assert!(line.contains("reçu il y a 0 s"), "{line}");
            assert!(!line.contains(hint), "{line}");
        }
    }

    /// Deux liens en mémoire : les trames à rendre, et les compteurs de chaque voisin.
    #[derive(Debug, Clone, Default)]
    struct Two(Rc<RefCell<TwoLinks>>);

    #[derive(Debug, Default)]
    struct TwoLinks {
        inbox: VecDeque<u8>,
        counters: Vec<(NodeId, LinkCounters)>,
        released: Option<(NodeId, ReleasedBytes)>,
        /// Appels du port à session, dans l'ordre.
        calls: Vec<String>,
        event: Option<(NodeId, LinkChange)>,
    }

    impl SessionTransport for Two {
        type Error = fmt::Error;

        fn is_up(&self, peer: &NodeId) -> bool {
            *peer == NodeId([7; 32])
        }

        fn poll(&mut self, now: Millis) -> Result<(), Self::Error> {
            self.0.borrow_mut().calls.push(format!("poll {}", now.0));
            Err(fmt::Error)
        }

        fn poll_event(&mut self) -> Option<(NodeId, LinkChange)> {
            self.0.borrow_mut().event.take()
        }

        fn more_to_read(&self) -> bool {
            !self.0.borrow().inbox.is_empty()
        }

        fn close(&mut self, peer: &NodeId) {
            self.0
                .borrow_mut()
                .calls
                .push(format!("close {}", peer.0[0]));
        }

        fn reopen(&mut self, peer: &NodeId) {
            self.0
                .borrow_mut()
                .calls
                .push(format!("reopen {}", peer.0[0]));
        }
    }

    impl Transport for Two {
        fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
            Ok(())
        }

        fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
            let from = self.0.borrow_mut().inbox.pop_front()?;
            Some((NodeId([from; 32]), Frame { bytes: Vec::new() }))
        }

        fn poll_released(&mut self, _now: Millis) -> Option<(NodeId, ReleasedBytes)> {
            self.0.borrow_mut().released.take()
        }
    }

    impl Counted for Two {
        fn each_counters(&self) -> impl Iterator<Item = (NodeId, LinkCounters)> + '_ {
            self.0.borrow().counters.clone().into_iter()
        }
    }

    fn counters(fill: impl FnOnce(&mut mx_crypto_link::LinkStats)) -> LinkCounters {
        let mut link = mx_crypto_link::LinkStats::default();
        fill(&mut link);
        LinkCounters {
            encrypted: Some(link),
            ..LinkCounters::default()
        }
    }

    #[test]
    fn the_announcements_pass_through_the_watch() {
        let two = Two::default();
        let announced = (NodeId([7; 32]), ReleasedBytes(31));
        two.0.borrow_mut().released = Some(announced);
        let (mut watched, _) = Watched::new(two);
        assert_eq!(watched.poll_released(Millis(0)), Some(announced));
        assert_eq!(watched.poll_released(Millis(0)), None);
    }

    #[test]
    fn the_session_port_passes_through_the_watch() {
        let two = Two::default();
        let event = (NodeId([7; 32]), LinkChange::Replaced);
        two.0.borrow_mut().event = Some(event);
        two.0.borrow_mut().inbox.push_back(7);
        let (mut watched, _) = Watched::new(two.clone());
        assert!(watched.is_up(&NodeId([7; 32])));
        assert!(!watched.is_up(&NodeId([8; 32])));
        assert_eq!(watched.poll(Millis(3)), Err(fmt::Error));
        assert_eq!(watched.poll_event(), Some(event));
        assert_eq!(watched.poll_event(), None);
        assert!(watched.more_to_read());
        assert!(watched.poll_recv().is_some());
        assert!(!watched.more_to_read());
        watched.close(&NodeId([4; 32]));
        watched.reopen(&NodeId([5; 32]));
        assert_eq!(two.0.borrow().calls, ["poll 3", "close 4", "reopen 5"]);
    }

    #[test]
    fn each_neighbor_has_its_line_its_silence_and_its_counters() {
        let two = Two::default();
        two.0.borrow_mut().counters = vec![
            (NodeId([0xab; 32]), counters(|link| link.replayed = 2)),
            (NodeId([0xcd; 32]), counters(|link| link.replayed = 5)),
        ];
        let (mut watched, sight) = Watched::new(two.clone());
        let mut status = status(&sight).with_neighbor(NodeId([0xcd; 32]));
        assert!(watched.poll_recv().is_none());
        assert_eq!(
            said(&mut status, 0),
            "mx-node : voisin abababab : rien reçu depuis le démarrage (0 s) ; rejouées 2\n\
             mx-node : voisin cdcdcdcd : rien reçu depuis le démarrage (0 s) ; rejouées 5\n"
        );
        two.0.borrow_mut().inbox.push_back(0xab);
        assert!(watched.poll_recv().is_some());
        // Le changement d'un seul voisin fait dire les lignes sans attendre la période.
        assert_eq!(
            said(&mut status, 1_000),
            "mx-node : voisin abababab : reçu il y a 0 s ; rejouées 2\n\
             mx-node : voisin cdcdcdcd : rien reçu depuis le démarrage (1 s) ; rejouées 5\n"
        );
        assert_eq!(
            said(&mut status, 89_000),
            "mx-node : voisin abababab : reçu il y a 88 s ; rejouées 2\n\
             mx-node : voisin cdcdcdcd : rien reçu depuis le démarrage (89 s) ; rejouées 5\n"
        );
        two.0.borrow_mut().counters[1].1 = counters(|link| link.unauthenticated = 1);
        assert!(watched.poll_recv().is_none());
        // La clé à comparer n'est dite que pour le voisin dont les sceaux sont faux.
        assert_eq!(
            said(&mut status, 90_000),
            "mx-node : voisin abababab : reçu il y a 89 s ; rejouées 2\n\
             mx-node : voisin cdcdcdcd : silencieux depuis 90 s ; sceau faux 1 (quelqu'un émet \
             depuis link.remote : comparer link.key, key_id et link.neighbor des deux nœuds)\n"
        );
    }

    /// Les lignes dites à un nœud dont les voisins sont `neighbors`, rien entendu.
    fn first_lines(neighbors: [[u8; 32]; 2]) -> String {
        let [one, other] = neighbors.map(NodeId);
        let mut status = Status::new(one, Sight::default(), || None).with_neighbor(other);
        said(&mut status, 0)
    }

    #[test]
    fn two_neighbors_whose_keys_start_alike_are_told_apart_by_their_rank() {
        let mut twin = [0xab; 32];
        twin[31] = 0;
        let end = "rien reçu depuis le démarrage (0 s)";
        assert_eq!(
            first_lines([[0xab; 32], twin]),
            format!(
                "mx-node : voisin abababab (lien 1) : {end}\n\
                 mx-node : voisin abababab (lien 2) : {end}\n"
            )
        );
    }

    /// La différence au quatrième octet, le dernier que le nom montre.
    #[test]
    fn two_neighbors_whose_names_differ_have_no_rank() {
        let mut near = [0xab; 32];
        near[3] = 0xac;
        let end = "rien reçu depuis le démarrage (0 s)";
        assert_eq!(
            first_lines([[0xab; 32], near]),
            format!("mx-node : voisin abababab : {end}\nmx-node : voisin abababac : {end}\n")
        );
    }
}
