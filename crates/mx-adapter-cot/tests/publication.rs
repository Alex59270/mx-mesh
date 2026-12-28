//! La publication vers TAK : des nœuds, de faux serveurs TLS sur la boucle locale, le vrai
//! client.
//!
//! Le client juge `stale` et `time` à l'heure du système : les objets de ces tests datent du
//! départ du banc et expirent en 2099.

#[expect(dead_code, reason = "banc partagé, pris en partie")]
mod common;
#[path = "common/pki.rs"]
#[expect(dead_code, reason = "certificats partagés, pris en partie")]
mod pki;
#[path = "common/server.rs"]
#[expect(dead_code, reason = "faux serveur partagé, pris en partie")]
mod server;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

use common::{admin, config, name, node_of, registry, sealed, signer, Journal, Queue, START};
use matrix::mx_core::{EntityName, Hlc, Millis, NodeId, Priority, UnixMillis};
use matrix::mx_registry;
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, Signer, Store, Transport, TransportError,
};
use matrix::{Action, HostTime, Node, NodeBuilder, Notice};
use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotClientConfig, CotInput, CotLimits, CotObservation, CotOutput,
    CotStream, CotType, EntityArea, Latitude, Longitude, PublicationCounts, Uid,
};
use mx_store_mem::MemStore;
use pki::{Authority, SERVER_NAME};
use server::*;

const HOUR: u64 = 3_600_000;
const PRESENTATION: &str = "mx-poste";

type Clock = Box<dyn Fn() -> UnixMillis>;

/// Les nœuds reliés par un même lien radio, dont des paires peuvent être coupées.
#[derive(Clone, Default)]
struct Bus {
    inboxes: Vec<Queue>,
    cut: Rc<RefCell<HashSet<(usize, usize)>>>,
}

struct Radio {
    me: usize,
    bus: Bus,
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

fn seed(index: usize) -> u8 {
    u8::try_from(index).expect("nœud") + 1
}

fn area() -> EntityArea {
    EntityArea::new("t1", "c42").expect("espace")
}

struct CotNode {
    node: Node<CotAdapter<Clock>, Radio, Journal>,
    input: CotInput,
    output: CotOutput,
    journal: Journal,
}

/// Des nœuds CoT sur la même horloge, au départ du banc.
struct Mesh {
    nodes: Vec<CotNode>,
    bus: Bus,
    now: Rc<Cell<u64>>,
}

impl Mesh {
    fn new(count: usize) -> Self {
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

    fn node(bus: &Bus, now: &Rc<Cell<u64>>, index: usize, journal: Journal) -> CotNode {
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
    fn restart(&mut self, index: usize, journal: Journal) {
        self.bus.inboxes[index].borrow_mut().clear();
        self.nodes[index] = Self::node(&self.bus, &self.now, index, journal);
    }

    fn run(&mut self, turns: usize) {
        for _ in 0..turns {
            let host = HostTime::new(UnixMillis(self.now.get()), Millis(self.now.get() - START));
            for node in &mut self.nodes {
                assert_eq!(node.node.step(host).expect("pas"), Vec::new());
            }
            self.now.set(self.now.get() + 100);
        }
    }

    fn present(&self, index: usize, uid: &str) -> Option<CotObservation> {
        Some(self.nodes[index].journal.present(uid)?.1)
    }

    fn cut(&self, a: usize, b: usize) {
        self.bus.cut.borrow_mut().insert((a.min(b), a.max(b)));
    }

    fn heal(&self) {
        self.bus.cut.borrow_mut().clear();
    }
}

fn configuration(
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
struct Link {
    server: Server,
    client: Client,
    session: Session,
    /// Le clair reçu sur la session en cours.
    clear: Vec<u8>,
}

impl Link {
    fn new(authority: &Authority, connection: &str, input: CotInput, output: CotOutput) -> Self {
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
    fn send(&mut self, bytes: &[u8], events: u64) {
        self.session.send(bytes);
        wait_for(&self.client, |status| status.events == events);
    }

    fn counts(&self) -> PublicationCounts {
        self.client.status().publication
    }

    /// Attend que le client ait écrit `published` événements en tout.
    fn published(&self, published: u64) {
        wait_for(&self.client, |status| {
            status.publication.published >= published
        });
        assert_eq!(self.counts().published, published);
    }

    /// Coupe la session, attend que le client le voie, puis accepte la suivante.
    fn reconnect(&mut self, during: impl FnOnce()) {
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
    fn end(mut self) -> Vec<(String, u64)> {
        self.client.stop();
        self.clear.extend(self.session.receive(|_| false));
        objects(&self.clear)
    }
}

/// UID et `time`, après le départ du banc, des événements de `clear`, dont le premier est la
/// présentation.
fn objects(clear: &[u8]) -> Vec<(String, u64)> {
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

fn sent(uid: &str, second: u32) -> (String, u64) {
    (uid.to_owned(), u64::from(second) * 1_000)
}

/// Événement d'un serveur, `second` secondes après le départ, qui expire en 2099.
fn event(uid: &str, second: u32) -> Vec<u8> {
    let event = String::from_utf8(xml(uid, second)).expect("UTF-8");
    event
        .replace("2023-11-14T23:13:20Z", "2099-01-01T00:00:00Z")
        .into_bytes()
}

fn observation(uid: &str, second: u32) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("ailleurs").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(START + u64::from(second) * 1_000),
        stale: UnixMillis(4_070_908_800_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    }
}

#[test]
fn an_object_of_one_server_reaches_the_other_and_never_goes_back() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(2);
    let (input, output) = (mesh.nodes[0].input.clone(), mesh.nodes[0].output.clone());
    let mut one = Link::new(&authority, "tak-1", input, output);
    let (input, output) = (mesh.nodes[1].input.clone(), mesh.nodes[1].output.clone());
    let mut two = Link::new(&authority, "tak-2", input, output);

    one.send(&event("u", 0), 1);
    mesh.run(20);
    two.published(1);
    two.send(&event("v", 1), 1);
    mesh.run(20);
    one.published(1);

    assert_eq!(one.counts().own_origin, 1);
    assert_eq!(two.counts().own_origin, 1);
    assert_eq!(one.end(), [sent("v", 1)]);
    assert_eq!(two.end(), [sent("u", 0)]);
}

#[test]
fn two_nodes_of_one_server_send_nothing_back_to_it() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(2);
    let mut links: Vec<Link> = mesh
        .nodes
        .iter()
        .map(|node| Link::new(&authority, "tak", node.input.clone(), node.output.clone()))
        .collect();
    // Le serveur diffuse le même objet à ses deux clients.
    for link in &mut links {
        link.send(&event("u", 0), 1);
    }
    mesh.run(20);
    for link in links {
        assert!(link.counts().own_origin >= 1);
        assert_eq!(link.end(), []);
    }
}

/// Le chemin serveur 1, A, mx, B, serveur 2, C, mx, A, sans puis avec une partition qui cache
/// l'objet à C : C l'écrit alors avec une autre origine, que seul le `time` retient.
#[test]
fn a_loop_through_a_third_node_stops_after_a_bounded_number_of_sends() {
    let authority = Authority::new();
    for partition in [false, true] {
        let mut mesh = Mesh::new(3);
        let mut links: Vec<Link> = ["tak-1", "tak-2", "tak-2"]
            .iter()
            .zip(&mesh.nodes)
            .map(|(server, node)| {
                Link::new(&authority, server, node.input.clone(), node.output.clone())
            })
            .collect();
        if partition {
            mesh.cut(0, 2);
            mesh.cut(1, 2);
        }
        links[0].send(&event("u", 0), 1);
        mesh.run(20);
        links[1].published(1);
        if !partition {
            links[2].published(1);
        }
        // Le serveur 2 diffuse à C ce que B lui a envoyé, et à B ce que C lui a envoyé.
        links[2].send(&event("u", 0), 1);
        links[1].send(&event("u", 0), 1);
        mesh.run(20);
        let (input, c_has_it) = (&mesh.nodes[2].input, mesh.present(2, "u"));
        assert!(c_has_it.is_some(), "{partition} {input:?}");
        mesh.heal();
        mesh.run(100);
        if partition {
            // La version de C, d'origine `tak-2`, est arrivée chez A : le cas est bien joué.
            let held = mesh.present(0, "u").expect("objet");
            assert_eq!(held.connection.as_str(), "tak-2");
            // A la juge à l'envoi : déjà reçue du serveur 1.
            wait_for(&links[0].client, |status| {
                status.publication.already_known == 1
            });
        }
        // Puis le silence.
        mesh.run(100);
        let published: Vec<u64> = links.iter().map(|link| link.counts().published).collect();
        let expected = if partition { [0, 1, 0] } else { [0, 1, 1] };
        assert_eq!(published, expected, "{partition}");
        let sessions: Vec<_> = links.into_iter().map(Link::end).collect();
        assert_eq!(sessions[0], [], "{partition}");
        assert_eq!(sessions[1], [sent("u", 0)], "{partition}");
    }
}

impl Mesh {
    /// Comme [`Mesh::run`], l'hôte de chaque nœud passant chaque `Retract` à sa sortie, comme
    /// l'intégration le demande. Rend les noms retirés par le nœud `index`.
    fn run_retracting(&mut self, turns: usize, index: usize) -> Vec<EntityName> {
        let mut retracted = Vec::new();
        for _ in 0..turns {
            let host = HostTime::new(UnixMillis(self.now.get()), Millis(self.now.get() - START));
            for (at, node) in self.nodes.iter_mut().enumerate() {
                for notice in node.node.step(host).expect("pas") {
                    let Notice::Action(Action::Retract(entity)) = notice else {
                        continue;
                    };
                    node.output.retract(&entity);
                    if at == index {
                        retracted.push(entity);
                    }
                }
            }
            self.now.set(self.now.get() + 100);
        }
        retracted
    }
}

#[test]
fn an_object_of_a_revoked_author_is_not_sent_to_a_new_nor_to_a_reconnected_client() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(2);
    let node = &mesh.nodes[0];
    let mut early = Link::new(&authority, "tak-1", node.input.clone(), node.output.clone());
    node.input.offer(observation("u", 0)).expect("file");
    mesh.run(20);
    early.published(1);
    // Le voisin apporte la révocation de l'auteur, le nœud qui publie.
    let (entity, payload) =
        mx_registry::revocation("t1", &signer(seed(0)).public_key(), Hlc::from_raw(0))
            .expect("révocation");
    let revocation = sealed(
        &admin(),
        entity,
        Hlc::from_raw((mesh.now.get()) << 16),
        Priority::Flash,
        payload,
    );
    let mut journal = mesh.nodes[1].journal.clone();
    journal.insert(revocation).expect("insertion");
    mesh.restart(1, journal);
    assert_eq!(mesh.run_retracting(100, 0), [name("u")]);

    early.reconnect(|| {});
    let node = &mesh.nodes[0];
    let late = Link::new(&authority, "tak-2", node.input.clone(), node.output.clone());
    // Un objet du voisin, lui, part : ce qui le précède serait déjà arrivé.
    mesh.nodes[1]
        .input
        .offer(observation("w", 0))
        .expect("file");
    assert_eq!(mesh.run_retracting(100, 0), []);
    early.published(2);
    late.published(1);
    assert_eq!(early.end(), [sent("w", 0)]);
    assert_eq!(late.end(), [sent("w", 0)]);
}

/// Un intrus écrit par le second nœud couvre l'objet du premier.
#[test]
fn an_object_covered_by_an_intruder_is_still_sent_even_once_its_author_is_revoked() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(3);
    let node = &mesh.nodes[0];
    let mut link = Link::new(&authority, "tak-1", node.input.clone(), node.output.clone());
    mesh.nodes[1]
        .input
        .offer(observation("u", 0))
        .expect("file");
    mesh.run(20);
    link.published(1);
    let intruder = observation("intrus", 0).encode().expect("contenu");
    let hlc = Hlc::from_raw(mesh.now.get() << 16);
    let intrusion = sealed(&signer(seed(2)), name("u"), hlc, Priority::Flash, intruder);
    let mut journal = mesh.nodes[2].journal.clone();
    journal.insert(intrusion).expect("insertion");
    mesh.restart(2, journal);
    mesh.run(100);
    let (author, _) = mesh.nodes[0].journal.present("u").expect("intrus");
    assert_eq!(author, node_of(seed(2)));
    link.reconnect(|| {});
    link.published(2);
    let (entity, payload) =
        mx_registry::revocation("t1", &signer(seed(1)).public_key(), Hlc::from_raw(0))
            .expect("révocation");
    let hlc = Hlc::from_raw(mesh.now.get() << 16);
    let revocation = sealed(&admin(), entity, hlc, Priority::Flash, payload);
    let mut journal = mesh.nodes[2].journal.clone();
    journal.insert(revocation).expect("insertion");
    mesh.restart(2, journal);
    assert_eq!(mesh.run_retracting(100, 0), []);
    link.reconnect(|| {});
    link.published(3);
    assert_eq!(link.end(), [sent("u", 0)]);
}

/// Au retour d'une partition, le nœud qui publie reçoit la révocation de l'auteur de l'objet et
/// sa nouvelle valeur dans le même pas.
#[test]
fn a_value_received_with_the_retraction_at_the_end_of_a_partition_is_sent_and_sent_again() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(3);
    let node = &mesh.nodes[0];
    let mut link = Link::new(&authority, "tak-1", node.input.clone(), node.output.clone());
    mesh.nodes[1]
        .input
        .offer(observation("u", 0))
        .expect("file");
    mesh.run(20);
    link.published(1);
    mesh.cut(0, 1);
    mesh.cut(0, 2);
    // Loin du serveur, l'auteur est révoqué puis un autre nœud réécrit l'objet.
    let (entity, payload) =
        mx_registry::revocation("t1", &signer(seed(1)).public_key(), Hlc::from_raw(0))
            .expect("révocation");
    let revocation = sealed(
        &admin(),
        entity,
        Hlc::from_raw((mesh.now.get()) << 16),
        Priority::Flash,
        payload,
    );
    let mut journal = mesh.nodes[2].journal.clone();
    journal.insert(revocation).expect("insertion");
    mesh.restart(2, journal);
    mesh.nodes[2]
        .input
        .offer(observation("u", 1))
        .expect("file");
    mesh.run_retracting(20, 0);
    mesh.heal();
    let retracted = mesh.run_retracting(400, 0);
    let (author, held) = mesh.nodes[0].journal.present("u").expect("objet");
    assert_eq!((author, held.time.0), (node_of(seed(2)), START + 1_000));
    link.published(2);
    link.reconnect(|| {});
    link.published(3);
    assert_eq!(link.end(), [sent("u", 1)]);
    assert_eq!(retracted, []);
}

#[test]
fn a_restarted_node_sends_what_it_kept_once_and_what_it_lost_after_the_resync() {
    let authority = Authority::new();
    for kept in [true, false] {
        let mut mesh = Mesh::new(2);
        let input = mesh.nodes[0].input.clone();
        input.offer(observation("u", 0)).expect("file");
        mesh.run(20);
        assert!(mesh.present(1, "u").is_some());
        let journal = if kept {
            mesh.nodes[1].journal.clone()
        } else {
            Journal::default()
        };
        // Coupé de son voisin, le nœud redémarré n'a que son journal.
        mesh.cut(0, 1);
        mesh.restart(1, journal);
        let node = &mesh.nodes[1];
        let link = Link::new(&authority, "tak-2", node.input.clone(), node.output.clone());
        if kept {
            link.published(1);
        } else {
            mesh.run(20);
            assert_eq!(link.counts(), PublicationCounts::default());
            mesh.heal();
            mesh.run(100);
            link.published(1);
        }
        assert_eq!(link.end(), [sent("u", 0)], "{kept}");
    }
}

/// Un adaptateur sans nœud : le test joue `publish`.
fn adapter() -> CotAdapter<Clock> {
    let clock: Clock = Box::new(|| UnixMillis(START));
    let mut limits = CotLimits::default();
    limits.tracked_uids = NonZeroUsize::new(16_384).expect("borne");
    limits.queued = NonZeroUsize::MIN;
    CotAdapter::new(area(), clock, limits, &MemStore::new()).expect("adaptateur")
}

fn publish(adapter: &mut CotAdapter<Clock>, observation: &CotObservation) {
    adapter.publish(EntityUpdate {
        entity: name(observation.uid.as_str()),
        hlc: Hlc::from_raw(1),
        value: observation.encode().expect("contenu"),
    });
}

#[test]
fn a_new_connection_presents_itself_then_sends_each_live_object_once() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut link = Link::new(&authority, "tak", adapter.input(), adapter.output());
    publish(&mut adapter, &observation("u", 0));
    publish(&mut adapter, &observation("w", 0));
    // Vivant pour l'adaptateur, expiré à l'heure du client : jugé à l'envoi.
    let mut brief = observation("bref", 0);
    brief.stale = UnixMillis(START + HOUR);
    publish(&mut adapter, &brief);
    link.published(2);
    link.reconnect(|| {
        publish(&mut adapter, &observation("u", 1));
        publish(&mut adapter, &observation("u", 2));
    });
    link.published(4);
    let mut again = link.end();
    again.sort();
    assert_eq!(again, [sent("u", 2), sent("w", 0)]);
}

#[test]
fn a_time_far_ahead_from_the_server_does_not_block_a_normal_object() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut link = Link::new(&authority, "tak", adapter.input(), adapter.output());
    let ahead = String::from_utf8(event("u", 0))
        .expect("UTF-8")
        .replace("2023-11-14T22:13:20Z", "2098-01-01T00:00:00Z");
    link.send(ahead.as_bytes(), 1);
    publish(&mut adapter, &observation("u", 0));
    link.published(1);
    assert_eq!(link.end(), [sent("u", 0)]);
}

/// L'événement perdu, la file de réception pleine, vient quand même du serveur.
#[test]
fn a_time_received_but_lost_in_a_full_queue_is_not_sent_back() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let input = adapter.input();
    let mut link = Link::new(&authority, "tak", input.clone(), adapter.output());
    let mut both = event("u", 0);
    both.extend(event("v", 0));
    link.send(&both, 2);
    assert_eq!(input.refusals().queue_full, 1);
    publish(&mut adapter, &observation("v", 0));
    wait_for(&link.client, |status| status.publication.already_known == 1);
    publish(&mut adapter, &observation("v", 1));
    link.published(1);
    assert_eq!(link.end(), [sent("v", 1)]);
}

#[test]
fn without_the_setting_nothing_is_sent_beyond_the_presentation() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let server = Server::of(&authority);
    let client = start(
        configuration(&server, &authority, "tak", None),
        adapter.input(),
    );
    let mut session = server.accept().expect("négociation");
    publish(&mut adapter, &observation("u", 0));
    session.send(&event("v", 0));
    wait_for(&client, |status| status.events == 1);
    assert_eq!(client.status().publication, PublicationCounts::default());
    client.stop();
    assert_eq!(objects(&session.receive(|_| false)), []);
}

#[test]
fn two_clients_of_one_adapter_each_keep_their_own_state() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut one = Link::new(&authority, "tak-1", adapter.input(), adapter.output());
    let two = Link::new(&authority, "tak-2", adapter.input(), adapter.output());
    one.send(&event("u", 5), 1);
    publish(&mut adapter, &observation("u", 5));
    publish(&mut adapter, &observation("v", 0));
    one.published(1);
    two.published(2);
    assert_eq!(one.end(), [sent("v", 0)]);
    let mut all = two.end();
    all.sort();
    assert_eq!(all, [sent("u", 5), sent("v", 0)]);
}

/// Lit ce qui est arrivé sans attendre plus de 10 ms.
fn read_some(session: &mut Session, clear: &mut Vec<u8>) {
    use io::Read;
    session
        .socket
        .set_read_timeout(Some(Duration::from_millis(10)))
        .expect("borne");
    match session.tls.read_tls(&mut session.socket) {
        Ok(_) => {
            session.tls.process_new_packets().expect("TLS");
        }
        // Le délai de lecture expiré est `WouldBlock` sous Unix, `TimedOut` sous Windows.
        Err(error) => assert!(
            matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ),
            "{error}"
        ),
    }
    let _ = session.tls.reader().read_to_end(clear);
}

#[test]
fn a_server_that_sends_without_pause_still_receives_the_objects() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut link = Link::new(&authority, "tak", adapter.input(), adapter.output());
    for n in 0..50 {
        publish(&mut adapter, &observation(&format!("o{n}"), 0));
    }
    let noise: Vec<u8> = (0..20).flat_map(|n| event(&format!("n{n}"), 0)).collect();
    let deadline = Instant::now() + LIMIT;
    while link.clear.windows(8).filter(|w| w == b"</event>").count() < 51 {
        assert!(Instant::now() < deadline, "rien n'arrive au serveur");
        link.session.send(&noise);
        read_some(&mut link.session, &mut link.clear);
    }
    assert!(link.client.status().events >= 20);
    let took = link.client.stop();
    assert!(took < Duration::from_secs(2), "{took:?}");
}

const FILLING: u32 = 1_000;

/// Des guillemets : chacun s'écrit sur 6 octets, la socket se remplit plus vite.
fn filling_uid(n: u32) -> String {
    format!("{n:04}{}", "\"".repeat(60))
}

/// Publie des valeurs toujours plus récentes, vers un serveur qui ne lit pas, jusqu'à ce que plus
/// rien ne parte : un événement est alors en cours d'écriture. Rend le nombre d'objets partis.
fn fill(adapter: &mut CotAdapter<Clock>, link: &Link) -> u64 {
    let deadline = Instant::now() + LIMIT * 3;
    let (mut second, mut before, mut still) = (0, 0, 0);
    while still < 10 {
        assert!(Instant::now() < deadline, "la socket ne se remplit pas");
        second += 1;
        for n in 0..FILLING {
            publish(adapter, &observation(&filling_uid(n), second));
        }
        thread::sleep(Duration::from_millis(50));
        let published = link.counts().published;
        still = if published == before && published > 0 {
            still + 1
        } else {
            0
        };
        before = published;
    }
    before
}

#[test]
fn a_retraction_during_an_unfinished_write_leaves_nothing_of_the_object_to_the_next_session() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let output = adapter.output();
    let mut link = Link::new(&authority, "tak", adapter.input(), output.clone());
    fill(&mut adapter, &link);
    for n in 0..FILLING {
        output.retract(&name(&filling_uid(n)));
    }
    link.reconnect(|| {});
    publish(&mut adapter, &observation("fin", 0));
    wait_for(&link.client, |status| status.connections == 2);
    // La présentation d'abord, ce que `end` vérifie, puis le seul objet publié depuis.
    while !link.clear.windows(10).any(|w| w == b"uid=\"fin\" ") {
        read_some(&mut link.session, &mut link.clear);
        assert!(link.client.status().connections == 2);
    }
    assert_eq!(link.end(), [sent("fin", 0)]);
}

/// Le serveur ne lit plus : la socket se remplit et ne prend plus rien.
#[test]
fn a_server_that_does_not_read_is_still_heard_and_does_not_hold_the_stop() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut link = Link::new(&authority, "tak", adapter.input(), adapter.output());
    let before = fill(&mut adapter, &link);
    link.send(&event("recu", 0), 1);
    let took = link.client.stop();
    println!("arrêt face à un serveur qui ne lit pas : {took:?}, {before} objets partis");
    assert!(took < Duration::from_secs(2), "{took:?}");
}
