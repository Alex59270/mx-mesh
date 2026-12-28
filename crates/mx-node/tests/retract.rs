//! Un auteur révoqué : son objet ne repart plus vers le serveur TAK. La boucle tourne avec le
//! vrai client TAK devant un faux serveur, et un voisin en mémoire qui porte la clé
//! d'administration.

#![cfg(target_os = "linux")]

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/peer.rs"]
mod peer;
#[path = "../../mx-adapter-cot/tests/common/pki.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie du banc TAK")]
mod pki;
#[path = "../../mx-adapter-cot/tests/common/server.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie du banc TAK")]
mod server;
#[path = "common/wire.rs"]
mod wire;

use std::io::{self, Read};
use std::net::Shutdown;
use std::time::{Duration, Instant};

use common::{key, signer, trial, write, ADMIN, NODE_B};
use matrix::mx_core::{Hlc, NodeId, Operation, Priority, UnixMillis};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry;
use matrix::ports::{LocalWrite, Store};
use matrix::{HostTime, Node};
use mx_adapter_cot::{
    ConnectionId, CotClient, CotObservation, CotOutput, CotType, EntityArea, Latitude, Longitude,
    Uid,
};
use mx_node::{boot_time, run, wall_time, Assembled, Config, Host, Paths, Sight, Status};
use mx_store_mem::MemStore;
use peer::{peer, Failing, Writes};
use pki::Authority;
use server::{Server, Session};
use wire::{Queue, Wire};

type Running = Assembled<Wire, Failing, fn() -> UnixMillis>;

/// Le nœud testé, le journal qu'on peut faire échouer et son voisin, qui porte la clé
/// d'administration et un objet écrit par le nœud `b`.
struct Bench {
    running: Running,
    neighbor: Node<Writes, Wire>,
    writes: Writes,
    failing: std::rc::Rc<std::cell::Cell<Option<usize>>>,
    server: Server,
    authority: Authority,
}

fn bench() -> Bench {
    let essai = trial();
    let dir = essai.join("a");
    let rights = dir.join("rights.toml");
    let authority = Authority::new();
    let server = Server::of(&authority);
    write(&dir.join("ca.pem"), authority.cert_pem());
    // Le voisin du nœud testé est la clé d'administration, seule à signer des révocations.
    let text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    let text = text.replace(&common::hex(&key(NODE_B).0), &common::hex(&key(ADMIN).0));
    write(
        &dir.join("node.toml"),
        format!(
            "{text}\n[tak]\nconnection = \"tak-a\"\naddress = \"{}\"\nserver_name = \
             \"{}\"\nauthorities = \"ca.pem\"\npresentation = \"mx-a\"\npublish = true\n",
            server.address(),
            pki::SERVER_NAME
        ),
    );
    let mut store = MemStore::new();
    store.insert(object_of_b()).expect("insertion");
    let link = Wire {
        me: NodeId(key(common::NODE_A).0),
        inbox: Queue::default(),
        outbox: Queue::default(),
    };
    let back = Wire {
        me: NodeId(key(ADMIN).0),
        inbox: link.outbox.clone(),
        outbox: link.inbox.clone(),
    };
    let (neighbor, writes) = peer(
        &essai.join("admin/anchor.key"),
        &rights,
        key(common::NODE_A),
        back,
        store,
    );
    let journal = Failing::default();
    let failing = journal.left.clone();
    let running = Config::from_file(dir.join("node.toml"))
        .expect("configuration")
        .assemble(
            link,
            journal,
            NodeId(key(ADMIN).0),
            wall_time as fn() -> UnixMillis,
        )
        .expect("assemblage");
    Bench {
        running,
        neighbor,
        writes,
        failing,
        server,
        authority,
    }
}

/// L'observation `de-b` du nœud `b`, telle que son adaptateur l'écrirait à l'instant.
fn object_of_b() -> matrix::mx_core::VerifiedOp {
    let now = wall_time();
    let uid = Uid::new("de-b").expect("UID");
    let observation = CotObservation {
        uid: uid.clone(),
        connection: ConnectionId::new("tak-b").expect("connexion"),
        cot_type: CotType::new("a-f-G").expect("type"),
        time: now,
        stale: UnixMillis(now.0 + 3_600_000),
        lat: Latitude::from_e7(450_000_000).expect("latitude"),
        lon: Longitude::from_e7(50_000_000).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    };
    let area = EntityArea::new("t1", "c1").expect("zone");
    let op = Operation::new(
        area.entity(&uid).expect("nom"),
        Vec::new(),
        Hlc::from_raw(now.0 << 16),
        key(NODE_B),
        Priority::Routine,
        observation.encode().expect("contenu"),
    )
    .expect("opération");
    open(seal(&op, &signer(NODE_B)).expect("scellement")).expect("ouverture")
}

/// La révocation du nœud `seed_of`, à partir d'il y a une minute.
fn revocation(seed_of: u8) -> LocalWrite {
    let horizon = Hlc::from_raw((wall_time().0 - 60_000) << 16);
    let (entity, payload) =
        mx_registry::revocation("t1", &key(seed_of), horizon).expect("révocation");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

/// Horloges du système ; `script` est appelé après chaque attente et dit s'il faut arrêter.
struct Real<F> {
    started: Instant,
    stop: bool,
    script: F,
}

impl<F: FnMut() -> bool> Real<F> {
    fn new(script: F) -> Self {
        Self {
            started: Instant::now(),
            stop: false,
            script,
        }
    }
}

impl<F: FnMut() -> bool> Host for Real<F> {
    fn now(&mut self) -> HostTime {
        HostTime::new(wall_time(), boot_time())
    }

    fn stop_requested(&mut self) -> bool {
        assert!(
            self.started.elapsed() < server::LIMIT * 3,
            "état jamais atteint"
        );
        self.stop
    }

    fn wait(&mut self, duration: Duration) {
        std::thread::sleep(duration);
        self.stop = (self.script)();
    }
}

fn paths() -> Paths<'static> {
    Paths {
        config: std::path::Path::new("node.toml"),
        journal: std::path::Path::new("journal.redb"),
        rights: std::path::Path::new("rights.toml"),
    }
}

/// Ce que le serveur reçoit du client pendant 500 ms.
fn received(session: &mut Session) -> String {
    session
        .socket
        .set_read_timeout(Some(Duration::from_millis(50)))
        .expect("borne");
    let until = Instant::now() + Duration::from_millis(500);
    let (mut clear, mut buffer) = (Vec::new(), [0_u8; 4096]);
    while Instant::now() < until {
        let mut stream = rustls::Stream::new(&mut session.tls, &mut session.socket);
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => clear.extend_from_slice(&buffer[..read]),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            Err(error) => panic!("lecture : {error}"),
        }
    }
    String::from_utf8(clear).expect("UTF-8")
}

/// Vrai pour un texte où l'objet `de-b` figure.
fn holds_the_object(clear: &str) -> bool {
    clear.contains("uid=\"de-b\"")
}

/// Fait tourner le nœud devant son voisin. Quand l'objet est arrivé au serveur, le voisin écrit
/// `writes` ; une fois le retrait le temps de passer, `end` juge. Rend le résultat de la boucle.
fn after_publication(
    bench: &mut Bench,
    writes: impl FnOnce(&Scene<'_>),
    mut end: impl FnMut(&mut Session, &Server),
) -> bool {
    let tak = bench.running.tak.take().expect("serveur TAK");
    let client = CotClient::start(tak, bench.running.input.clone()).expect("client");
    let mut writes = Some(writes);
    let (mut session, mut steps) = (None, 0);
    let (neighbor, added, failing, server) = (
        &mut bench.neighbor,
        &bench.writes,
        &bench.failing,
        &bench.server,
    );
    let status = &client;
    let mut host = Real::new(|| {
        neighbor
            .step(HostTime::new(wall_time(), boot_time()))
            .expect("voisin");
        let session = session.get_or_insert_with(|| server.accept().expect("connexion"));
        if writes.is_some() {
            if status.status().publication.published == 0 {
                return false;
            }
            assert!(holds_the_object(&received(session)), "objet jamais reçu");
            (writes.take().expect("écritures"))(&Scene {
                writes: added,
                failing,
            });
            return false;
        }
        steps += 1;
        if steps < 25 {
            return false;
        }
        end(session, server);
        true
    });
    run(
        &mut bench.running.node,
        &bench.running.output,
        || {},
        &paths(),
        &mut host,
        &mut Status::new(NodeId(key(ADMIN).0), Sight::default(), || None),
        &mut Vec::new(),
    )
    .is_ok()
}

/// Ce que le scénario peut changer au moment voulu.
struct Scene<'a> {
    writes: &'a Writes,
    failing: &'a std::cell::Cell<Option<usize>>,
}

/// Ce qu'un nouveau client, branché sur `output`, envoie à un serveur à la connexion.
fn sent_to_a_new_connection(output: CotOutput, authority: &Authority) -> String {
    let server = Server::of(authority);
    let config = server::client_config(&server.address(), authority, None)
        .with_presentation("mx-a")
        .expect("présentation")
        .with_publication(output)
        .expect("publication");
    let adapter_input = common_input();
    let client = CotClient::start(config, adapter_input).expect("client");
    let mut session = server.accept().expect("connexion");
    let clear = received(&mut session);
    client.stop();
    clear
}

/// Une entrée que personne ne lit.
fn common_input() -> mx_adapter_cot::CotInput {
    let area = EntityArea::new("t1", "c1").expect("zone");
    mx_adapter_cot::CotAdapter::new(area, wall_time, Default::default(), &MemStore::new())
        .expect("adaptateur")
        .input()
}

#[test]
fn a_revoked_author_is_not_sent_again_even_on_a_new_connection() {
    let mut bench = bench();
    let mut again = None;
    let stopped_cleanly = after_publication(
        &mut bench,
        |bench| bench.writes.0.borrow_mut().push_back(revocation(NODE_B)),
        |session, server| {
            // Le serveur coupe : le client revient et redonne ce qu'il tient.
            session.socket.shutdown(Shutdown::Both).expect("coupure");
            again = Some(server.accept().map(|mut session| received(&mut session)));
        },
    );
    assert!(stopped_cleanly);
    let again = again.expect("seconde connexion").expect("connexion");
    assert!(again.contains("mx-a"), "{again}");
    assert!(!holds_the_object(&again), "{again}");
}

/// La seconde révocation ne s'écrit pas : le retrait de la première est rendu avec la panne.
#[test]
fn the_retracts_of_a_storage_failure_are_applied() {
    let mut bench = bench();
    let stopped_cleanly = after_publication(
        &mut bench,
        |bench| {
            bench.failing.set(Some(1));
            let mut writes = bench.writes.0.borrow_mut();
            writes.extend([revocation(NODE_B), revocation(0x10)]);
        },
        |_, _| {},
    );
    assert!(!stopped_cleanly, "la panne n'a pas eu lieu");
    let clear = sent_to_a_new_connection(bench.running.output, &bench.authority);
    assert!(clear.contains("mx-a"), "{clear}");
    assert!(!holds_the_object(&clear), "{clear}");
}
