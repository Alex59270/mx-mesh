//! Banc de la publication : des nœuds CoT sur un même lien, et de faux serveurs TLS avec le
//! vrai client.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Destination, Frame, Transport, TransportError};
use matrix::{HostTime, Node, NodeBuilder};
use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotClientConfig, CotInput, CotLimits, CotObservation, CotOutput,
    CotStream, EntityArea, PublicationCounts,
};

use crate::common::{config, node_of, registry, Clock, Journal, Queue, START};
use crate::pki::{Authority, SERVER_NAME};
use crate::server::*;

pub(crate) const PRESENTATION: &str = "mx-poste";

/// Les nœuds reliés par un même lien radio, dont des paires peuvent être coupées.
#[derive(Clone, Default)]
pub(crate) struct Bus {
    pub(crate) inboxes: Vec<Queue>,
    pub(crate) cut: Rc<RefCell<HashSet<(usize, usize)>>>,
}

pub(crate) struct Radio {
    pub(crate) me: usize,
    pub(crate) bus: Bus,
}

impl Transport for Radio {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        for (to_index, inbox) in self.bus.inboxes.iter().enumerate() {
            let meant = match to {
                Destination::Peer(peer) => *peer == node_of(seed(to_index)),
                Destination::Broadcast => true,
            };
            let pair = (self.me.min(to_index), self.me.max(to_index));
            if meant && to_index != self.me && !self.bus.cut.borrow().contains(&pair) {
                inbox
                    .borrow_mut()
                    .push_back((node_of(seed(self.me)), frame.clone()));
            }
        }
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.bus.inboxes[self.me].borrow_mut().pop_front()
    }
}

pub(crate) fn seed(index: usize) -> u8 {
    u8::try_from(index).expect("nœud") + 1
}

pub(crate) fn area() -> EntityArea {
    EntityArea::new("t1", "c42").expect("espace")
}

pub(crate) struct CotNode {
    pub(crate) node: Node<CotAdapter<Clock>, Radio, Journal>,
    pub(crate) input: CotInput,
    pub(crate) output: CotOutput,
    pub(crate) journal: Journal,
}

/// Des nœuds CoT sur la même horloge, au départ du banc.
pub(crate) struct Mesh {
    pub(crate) nodes: Vec<CotNode>,
    pub(crate) bus: Bus,
    pub(crate) now: Rc<Cell<u64>>,
}

impl Mesh {
    pub(crate) fn new(count: usize) -> Self {
        let bus = Bus {
            inboxes: (0..count).map(|_| Queue::default()).collect(),
            cut: Rc::default(),
        };
        let now = Rc::new(Cell::new(START));
        let nodes = (0..count)
            .map(|index| Self::node(&bus, &now, index, Journal::default()))
            .collect();
        Self { nodes, bus, now }
    }

    pub(crate) fn node(bus: &Bus, now: &Rc<Cell<u64>>, index: usize, journal: Journal) -> CotNode {
        let read = Rc::clone(now);
        let clock: Clock = Box::new(move || UnixMillis(read.get()));
        let adapter =
            CotAdapter::new(area(), clock, CotLimits::default(), &journal).expect("adaptateur");
        let (input, output) = (adapter.input(), adapter.output());
        let seeds: Vec<u8> = (0..bus.inboxes.len()).map(seed).collect();
        let mut builder = NodeBuilder::new(config(seed(index), 1_200))
            .adapter(adapter)
            .transport(Radio {
                me: index,
                bus: bus.clone(),
            })
            .registry(registry(&seeds))
            .store(journal.clone());
        for other in (0..seeds.len()).filter(|&other| other != index) {
            builder = builder.neighbor(node_of(seed(other)));
        }
        CotNode {
            node: builder.build().expect("nœud"),
            input,
            output,
            journal,
        }
    }

    /// Redémarre le nœud `index` sur `journal`, ses trames en attente perdues.
    pub(crate) fn restart(&mut self, index: usize, journal: Journal) {
        self.bus.inboxes[index].borrow_mut().clear();
        self.nodes[index] = Self::node(&self.bus, &self.now, index, journal);
    }

    pub(crate) fn run(&mut self, turns: usize) {
        for _ in 0..turns {
            let host = HostTime::new(UnixMillis(self.now.get()), Millis(self.now.get() - START));
            for node in &mut self.nodes {
                assert_eq!(node.node.step(host).expect("pas"), Vec::new());
            }
            self.now.set(self.now.get() + 100);
        }
    }

    pub(crate) fn present(&self, index: usize, uid: &str) -> Option<CotObservation> {
        Some(self.nodes[index].journal.present(uid)?.1)
    }

    pub(crate) fn cut(&self, a: usize, b: usize) {
        self.bus.cut.borrow_mut().insert((a.min(b), a.max(b)));
    }

    pub(crate) fn heal(&self) {
        self.bus.cut.borrow_mut().clear();
    }
}

pub(crate) fn configuration(
    server: &Server,
    authority: &Authority,
    connection: &str,
    output: Option<CotOutput>,
) -> CotClientConfig {
    let config = CotClientConfig::new(
        &server.address(),
        SERVER_NAME,
        &authority.cert_pem(),
        None,
        ConnectionId::new(connection).expect("connexion"),
    )
    .expect("configuration")
    .with_presentation(PRESENTATION)
    .expect("nom");
    match output {
        Some(output) => config.with_publication(output).expect("publication"),
        None => config,
    }
}

/// Un faux serveur, le client qui y publie `output`, et sa session.
pub(crate) struct Link {
    pub(crate) server: Server,
    pub(crate) client: Client,
    pub(crate) session: Session,
    /// Le clair reçu sur la session en cours.
    pub(crate) clear: Vec<u8>,
}

impl Link {
    pub(crate) fn new(
        authority: &Authority,
        connection: &str,
        input: CotInput,
        output: CotOutput,
    ) -> Self {
        let server = Server::of(authority);
        let config = configuration(&server, authority, connection, Some(output));
        let client = start(config, input);
        let session = server.accept().expect("négociation");
        Self {
            server,
            client,
            session,
            clear: Vec::new(),
        }
    }

    /// Envoie au client et attend qu'il ait offert `events` observations en tout.
    pub(crate) fn send(&mut self, bytes: &[u8], events: u64) {
        self.session.send(bytes);
        wait_for(&self.client, |status| status.events == events);
    }

    pub(crate) fn counts(&self) -> PublicationCounts {
        self.client.status().publication
    }

    /// Attend que le client ait écrit `published` événements en tout.
    pub(crate) fn published(&self, published: u64) {
        wait_for(&self.client, |status| {
            status.publication.published >= published
        });
        assert_eq!(self.counts().published, published);
    }

    /// Coupe la session, attend que le client le voie, puis accepte la suivante.
    pub(crate) fn reconnect(&mut self, during: impl FnOnce()) {
        let server_side = &self.session.socket;
        server_side
            .shutdown(std::net::Shutdown::Both)
            .expect("coupure");
        wait_for(&self.client, |status| status.failures >= 1);
        during();
        self.session = self.server.accept().expect("reconnexion");
        self.clear.clear();
    }

    /// Arrête le client et rend les objets publiés sur la session, après la présentation.
    pub(crate) fn end(self) -> Vec<(String, u64)> {
        objects(&self.end_clear())
    }

    /// Arrête le client et rend tout le clair reçu sur la session.
    pub(crate) fn end_clear(mut self) -> Vec<u8> {
        self.client.stop();
        self.clear.extend(self.session.receive(|_| false));
        self.clear
    }
}

/// UID et `time`, après le départ du banc, des événements de `clear`, dont le premier est la
/// présentation.
pub(crate) fn objects(clear: &[u8]) -> Vec<(String, u64)> {
    let connection = ConnectionId::new("lu").expect("connexion");
    let mut events = CotStream::new(connection).push(clear).into_iter();
    let first = events.next().expect("présentation").expect("présentation");
    assert_eq!(first.uid.as_str(), PRESENTATION);
    events
        .map(|event| {
            let event = event.expect("événement");
            (event.uid.as_str().to_owned(), event.time.0 - START)
        })
        .collect()
}

pub(crate) fn sent(uid: &str, second: u32) -> (String, u64) {
    (uid.to_owned(), u64::from(second) * 1_000)
}

/// Événement d'un serveur, `second` secondes après le départ, qui expire en 2099.
pub(crate) fn event(uid: &str, second: u32) -> Vec<u8> {
    let event = String::from_utf8(xml(uid, second)).expect("UTF-8");
    event
        .replace("2023-11-14T23:13:20Z", "2099-01-01T00:00:00Z")
        .into_bytes()
}
