//! Cinq nœuds créés en chaîne par `create`, sur de vrais liens UDP chiffrés en boucle locale, au
//! temps simulé.

#[path = "common/chain.rs"]
mod chain;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/ports.rs"]
mod ports;

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use common::{key, write};
use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::{HostTime, Notice};
use mx_adapter_cot::{ConnectionId, CotObservation, CotStream};
use mx_node::{Assembled, Config, Link};
use mx_store_redb::RedbStore;
use ports::free_port;

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;
/// Un pas de chaque nœud.
const STEP: u64 = 100;
/// Temps simulé laissé à une écriture pour traverser la chaîne.
const CROSSING: u64 = 120_000;

type Running = Assembled<Link, RedbStore, fn() -> UnixMillis>;

fn clock() -> UnixMillis {
    UnixMillis(START)
}

fn start(dir: &Path) -> Running {
    let config = Config::from_file(dir.join("node.toml")).expect("configuration");
    let link = config.open_link(&mut io::sink()).expect("lien");
    let store = config.open_journal(&link).expect("journal");
    let neighbors = config.neighbors();
    config
        .assemble(link, store, neighbors, clock as _)
        .expect("assemblage")
}

/// Cinq dossiers de `create`, chaque port d'exemple remplacé partout par le même port libre : le
/// câblage reste celui de la commande.
fn five() -> [Running; 5] {
    let essai = chain::trial(5);
    let mut ports = BTreeMap::new();
    for name in chain::NAMES {
        let path = essai.join(name).join("node.toml");
        let text = std::fs::read_to_string(&path).expect("configuration");
        let mut parts = text.split("127.0.0.1:");
        let mut moved = parts.next().expect("début").to_owned();
        for part in parts {
            let (port, rest) = part.split_at(4);
            let free = *ports.entry(port.to_owned()).or_insert_with(free_port);
            moved.push_str(&format!("127.0.0.1:{free}{rest}"));
        }
        write(&path, moved);
    }
    assert_eq!(ports.len(), 8);
    let a = Config::from_file(essai.join("a/node.toml")).expect("configuration");
    let b = NodeId(key(chain::NODES[1]).0);
    assert_eq!(a.neighbors(), [b], "a n'est relié qu'à b");
    chain::NAMES.map(|name| start(&essai.join(name)))
}

/// Le temps monotone des nœuds d'un essai, qui ne recule pas.
#[derive(Default)]
struct Clock(u64);

impl Clock {
    fn run(&mut self, nodes: &mut [&mut Running], millis: u64) {
        let end = self.0 + millis;
        while self.0 < end {
            self.0 += STEP;
            let at = HostTime::new(UnixMillis(START + self.0), Millis(self.0));
            for running in nodes.iter_mut() {
                for notice in running.node.step(at).expect("pas") {
                    assert!(
                        !matches!(notice, Notice::WriteRejected { .. }),
                        "{notice:?}"
                    );
                }
            }
            std::thread::yield_now();
        }
    }
}

fn observation(uid: &str) -> CotObservation {
    let event = format!(
        "<event version=\"2.0\" uid=\"{uid}\" type=\"a-f-G\" time=\"2023-11-14T22:13:20Z\" \
         stale=\"2023-11-14T23:13:20Z\"><point lat=\"1\" lon=\"2\" hae=\"0\" ce=\"1\" \
         le=\"1\"/></event>"
    );
    let connection = ConnectionId::new("tak-a").expect("connexion");
    CotStream::new(connection)
        .push(event.as_bytes())
        .into_iter()
        .next()
        .expect("événement")
        .expect("lisible")
}

fn write_on(running: &mut Running, uid: &str) {
    running.input.offer(observation(uid)).expect("file");
}

/// Vrai si l'objet `uid`, offert de nouveau, est refusé comme déjà connu. Sinon, il est écrit
/// ici : à n'appeler qu'une fois le temps laissé à l'écriture écoulé.
fn knows(running: &mut Running, uid: &str, time: &mut Clock) -> bool {
    let seen = running.input.refusals().not_newer;
    write_on(running, uid);
    time.run(&mut [running], STEP);
    running.input.refusals().not_newer > seen
}

#[test]
fn a_write_crosses_the_chain_of_five_from_each_end() {
    let [mut a, mut b, mut c, mut d, mut e] = five();
    let mut time = Clock::default();

    write_on(&mut a, "de-a");
    time.run(&mut [&mut a, &mut b, &mut c, &mut d, &mut e], CROSSING);
    assert!(knows(&mut e, "de-a", &mut time), "de a vers e");

    write_on(&mut e, "de-e");
    time.run(&mut [&mut a, &mut b, &mut c, &mut d, &mut e], CROSSING);
    assert!(knows(&mut a, "de-e", &mut time), "de e vers a");
}

#[test]
fn with_the_middle_node_stopped_a_write_does_not_cross() {
    let [mut a, mut b, c, mut d, mut e] = five();
    drop(c);
    let mut time = Clock::default();

    write_on(&mut a, "de-a");
    time.run(&mut [&mut a, &mut b, &mut d, &mut e], CROSSING);
    assert!(knows(&mut b, "de-a", &mut time), "de a vers b");
    assert!(!knows(&mut e, "de-a", &mut time), "de a vers e");
    assert!(!knows(&mut d, "de-a", &mut time), "de a vers d");
}
