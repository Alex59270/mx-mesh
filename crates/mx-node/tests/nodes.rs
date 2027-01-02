//! Deux nœuds assemblés depuis les fichiers de la commande de création, sur un transport en
//! mémoire : chacun accepte les écritures CoT de l'autre. Par les entrées à session, des liens
//! `noise`, que seul un nœud qui mène ses sessions peut ouvrir.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/wire.rs"]
mod wire;

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use common::{key, signer, trial, write, NODE_A, NODE_B};
use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::ports::{Adapter, EntityUpdate, LocalWrite};
use matrix::{HostTime, Notice};
use mx_adapter_cot::{ConnectionId, CotClient, CotObservation, CotStream};
use mx_crypto_link::{
    Entropy, EntropyError, HandshakeTiming, LinkBudget, LinkKey, NoiseIdentity, NoiseLink,
};
use mx_node::{Assembled, Config};
use mx_store_mem::MemStore;
use wire::{Queue, Wire};

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;

type Running = Assembled<Wire, MemStore, fn() -> UnixMillis>;

fn clock() -> UnixMillis {
    UnixMillis(START)
}

fn assemble(dir: &Path, inbox: &Queue, outbox: &Queue, me: u8, neighbor: u8) -> Running {
    let config = Config::from_file(dir.join("node.toml")).expect("configuration");
    let wire = Wire {
        me: NodeId(key(me).0),
        inbox: inbox.clone(),
        outbox: outbox.clone(),
    };
    config
        .assemble(wire, MemStore::new(), [NodeId(key(neighbor).0)], clock as _)
        .expect("assemblage")
}

fn pair(essai: &Path) -> (Running, Running) {
    let (to_a, to_b) = (Queue::default(), Queue::default());
    (
        assemble(&essai.join("a"), &to_a, &to_b, NODE_A, NODE_B),
        assemble(&essai.join("b"), &to_b, &to_a, NODE_B, NODE_A),
    )
}

fn observation(uid: &str, connection: &str) -> CotObservation {
    let event = format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2023-11-14T22:13:20Z\" \
         stale=\"2023-11-14T23:13:20Z\"><point lat=\"1\" lon=\"2\" hae=\"0\" ce=\"1\" \
         le=\"1\"/></event>"
    );
    let connection = ConnectionId::new(connection).expect("connexion");
    CotStream::new(connection)
        .push(event.as_bytes())
        .into_iter()
        .next()
        .expect("événement")
        .expect("lisible")
}

fn run(a: &mut Running, b: &mut Running) {
    for round in 0..50 {
        let at = HostTime::new(UnixMillis(START + round * 100), Millis(round * 100));
        for running in [&mut *a, &mut *b] {
            for notice in running.node.step(at).expect("pas") {
                assert!(
                    !matches!(notice, Notice::WriteRejected { .. }),
                    "{notice:?}"
                );
            }
        }
    }
}

/// Écrit un objet sur chaque nœud, puis offre à chacun celui de l'autre : un nœud qui l'a reçu le
/// refuse comme déjà connu. Rend ces refus pour `a` puis `b`.
fn exchange(essai: &Path) -> (u64, u64) {
    let (mut a, mut b) = pair(essai);
    a.input.offer(observation("de-a", "tak-a")).expect("file");
    b.input.offer(observation("de-b", "tak-b")).expect("file");
    run(&mut a, &mut b);
    a.input.offer(observation("de-b", "tak-b")).expect("file");
    b.input.offer(observation("de-a", "tak-a")).expect("file");
    run(&mut a, &mut b);
    (a.input.refusals().not_newer, b.input.refusals().not_newer)
}

#[test]
fn two_nodes_made_by_the_command_accept_each_other_s_cot_writes() {
    assert_eq!(exchange(&trial()), (1, 1));
}

#[test]
fn without_its_grant_on_the_other_node_a_write_is_not_accepted() {
    let essai = trial();
    let path = essai.join("b/rights.toml");
    let mut rights: toml::Table =
        toml::from_str(&std::fs::read_to_string(&path).expect("droits")).expect("TOML");
    // La deuxième opération est l'octroi de `a`.
    rights["operations"]
        .as_array_mut()
        .expect("liste")
        .remove(1);
    write(&path, toml::to_string(&rights).expect("TOML"));
    assert_eq!(exchange(&essai), (1, 0));
}

/// Nombre d'objets que la publication vers TAK de `a` voit comme venus de son propre serveur.
fn published_from_own_server(publish: bool) -> u64 {
    let essai = trial();
    let dir = essai.join("a");
    write(&dir.join("ca.pem"), common::certificate().0);
    let mut text = std::fs::read_to_string(dir.join("node.toml")).expect("configuration");
    // Port 1 : aucun serveur, la publication se compte sans connexion.
    text.push_str(&format!(
        "[tak]\nconnection = \"tak-a\"\naddress = \"127.0.0.1:1\"\nserver_name = \"tak.test\"\n\
         authorities = \"ca.pem\"\npresentation = \"mx-a\"\npublish = {publish}\n"
    ));
    write(&dir.join("node.toml"), text);
    let (mut a, mut b) = pair(&essai);
    let tak = a.tak.take().expect("serveur TAK");
    let client = CotClient::start(tak, a.input.clone()).expect("client");
    a.input.offer(observation("de-a", "tak-a")).expect("file");
    run(&mut a, &mut b);
    client.status().publication.own_origin
}

#[test]
fn publication_is_wired_to_the_adapter_only_when_asked() {
    assert_eq!(published_from_own_server(true), 1);
    assert_eq!(published_from_own_server(false), 0);
}

/// Aléa d'essai : des octets qui se suivent, distincts d'un tirage à l'autre.
#[derive(Debug)]
struct Draws(u64);

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        for chunk in dest.chunks_mut(8) {
            self.0 += 1;
            chunk.copy_from_slice(&self.0.to_le_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

fn noise(inbox: &Queue, outbox: &Queue, me: u8, neighbor: u8) -> NoiseLink<Wire, Draws> {
    let wire = Wire {
        me: NodeId(key(me).0),
        inbox: inbox.clone(),
        outbox: outbox.clone(),
    };
    let identity =
        NoiseIdentity::new(LinkKey::new([me.wrapping_add(1); 32]), &signer(me)).expect("identité");
    NoiseLink::open(
        wire,
        identity,
        NodeId(key(neighbor).0),
        HandshakeTiming::default(),
        Draws(u64::from(me) << 32),
        LinkBudget(1_232),
    )
    .expect("lien")
}

/// Ce que l'application d'un nœud sans serveur TAK a reçu.
#[derive(Debug, Clone, Default)]
struct Recorder(Rc<RefCell<Vec<EntityUpdate>>>);

impl Adapter for Recorder {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        None
    }

    fn publish(&mut self, update: EntityUpdate) {
        self.0.borrow_mut().push(update);
    }
}

#[test]
fn a_write_arrives_between_two_nodes_assembled_by_the_session_entries() {
    let essai = trial();
    let (to_a, to_b) = (Queue::default(), Queue::default());
    let config = |dir| Config::from_file(essai.join(dir).join("node.toml")).expect("configuration");
    let mut a = config("a")
        .assemble_session(
            noise(&to_a, &to_b, NODE_A, NODE_B),
            MemStore::new(),
            [NodeId(key(NODE_B).0)],
            clock as fn() -> UnixMillis,
        )
        .expect("assemblage");
    let received = Recorder::default();
    let mut b = config("b")
        .assemble_session_over(
            received.clone(),
            noise(&to_b, &to_a, NODE_B, NODE_A),
            MemStore::new(),
            [NodeId(key(NODE_A).0)],
        )
        .expect("assemblage");
    a.input.offer(observation("de-a", "tak-a")).expect("file");
    for round in 0..50 {
        let at = HostTime::new(UnixMillis(START + round * 100), Millis(round * 100));
        a.node.step(at).expect("pas");
        b.step(at).expect("pas");
    }
    assert!(!received.0.borrow().is_empty(), "rien n'est arrivé");
}
