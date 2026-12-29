//! L'hôte ne reçoit un `Retract` que si l'entité est encore sans valeur quand l'avis est rendu.

use std::cell::RefCell;
use std::rc::Rc;

use matrix::mx_core::{EntityName, Hlc, Operation, Priority, VerifiedOp};
use matrix::mx_crypto::{open, seal};
use matrix::mx_registry;
use matrix::ports::{LocalWrite, Store};
use matrix::{Action, EngineError, Node, NodeError, Notice};
use mx_store_mem::MemStore;

use crate::common::*;
use crate::node::{builder, TestNode};
use crate::pas::{disk_full, Failing, Fault, Faults};

const OBS: &str = "/t1/c42/obs/track/a";
const OTHER: &str = "/t1/c42/obs/track/b";
const STATE: &str = "/t1/c42/state/unit/a";
const ADMIN: u8 = 0xad;
const SEEDS: [u8; 3] = [1, 2, 3];
/// Premier instant après l'ouverture des liens.
const NOW: u64 = 500;

struct Peer {
    node: TestNode,
    host: Host,
    inbox: Queue,
}

/// Nœud sous test et ses voisins, qui émettent tous vers sa file de réception. Il n'entend un
/// voisin que par [`Star::say`], et le voisin ne l'entend pas après l'ouverture des liens.
struct Star<S> {
    node: Node<Host, Wire, S>,
    host: Host,
    wire: Wire,
    peers: Vec<Peer>,
}

fn star<S: Store>(seed: u8, peers: &[u8], store: S) -> Star<S> {
    let (host, wire) = (Host::default(), Wire::alone(seed));
    let mut hub = builder(seed, &host, &wire).registry(registry(&SEEDS));
    for peer in peers {
        hub = hub.neighbor(neighbor(*peer));
    }
    let mut node = hub.store(store).build().expect("nœud sous test");
    let mut peers: Vec<Peer> = peers
        .iter()
        .map(|peer| {
            let host = Host::default();
            let own = Wire {
                outbox: wire.inbox.clone(),
                ..Wire::alone(*peer)
            };
            Peer {
                node: builder(*peer, &host, &own)
                    .registry(registry(&SEEDS))
                    .neighbor(neighbor(seed))
                    .build()
                    .expect("voisin"),
                host,
                inbox: own.inbox,
            }
        })
        .collect();
    for now in (0..NOW).step_by(100) {
        node.step(at(now)).expect("nœud sous test");
        let sent: Vec<_> = wire.outbox.borrow_mut().drain(..).collect();
        for peer in &mut peers {
            peer.inbox.borrow_mut().extend(sent.iter().cloned());
            peer.node.step(at(now)).expect("voisin");
        }
    }
    node.step(at(NOW)).expect("nœud sous test");
    assert!(wire.inbox.borrow().is_empty());
    Star {
        node,
        host,
        wire,
        peers,
    }
}

impl<S: Store> Star<S> {
    /// Le voisin de rang `peer` fait `write` : ses trames attendent le prochain pas.
    fn say(&mut self, peer: usize, write: LocalWrite) {
        let peer = &mut self.peers[peer];
        peer.host.push(write);
        peer.node.step(at(NOW)).expect("voisin");
        assert_eq!(peer.host.pending(), 0);
    }

    fn step(&mut self) -> Vec<Notice> {
        self.node.step(at(NOW)).expect("pas")
    }

    fn values(&self, entity: &str) -> Vec<Vec<u8>> {
        let published = self.host.published().into_iter();
        published
            .filter_map(|(name, value)| (name == entity).then_some(value))
            .collect()
    }
}

fn obs(entity: &str, value: &[u8]) -> LocalWrite {
    write(entity, Priority::Flash, value)
}

fn revoke(seed: u8) -> LocalWrite {
    let (entity, payload) =
        mx_registry::revocation("t1", &key(seed), Hlc::from_raw(0)).expect("révocation");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

fn retract(entity: &str) -> Notice {
    let entity: EntityName = entity.parse().expect("nom");
    Notice::Action(Action::Retract(entity))
}

fn signed(author: u8, entity: &str, payload: &[u8]) -> VerifiedOp {
    let op = Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        key(author),
        Priority::Routine,
        payload.to_vec(),
    )
    .expect("opération");
    open(seal(&op, &signer(author)).expect("scellement")).expect("ouverture")
}

/// Journal où la clé 1 a écrit les `entities`. Le premier pas d'un nœud construit dessus republie
/// ces valeurs.
fn written_by_1(entities: &[&str]) -> MemStore {
    let mut store = MemStore::new();
    for entity in entities {
        store.insert(signed(1, entity, b"de 1")).expect("insertion");
    }
    store
}

#[test]
fn a_value_published_after_a_retraction_of_the_same_step_cancels_it() {
    let mut net = star(ADMIN, &[2], written_by_1(&[OBS]));
    net.say(0, obs(OBS, b"de 2"));
    net.host.push(revoke(1));
    assert_eq!(net.step(), []);
    assert_eq!(net.values(OBS), [b"de 1".to_vec(), b"de 2".to_vec()]);
}

#[test]
fn a_retraction_after_a_value_of_the_same_step_is_handed_back() {
    let mut net = star(2, &[ADMIN], MemStore::new());
    net.say(0, revoke(2));
    net.host.push(obs(OBS, b"de 2"));
    assert_eq!(net.step(), [retract(OBS)]);
    assert_eq!(net.values(OBS), [b"de 2".to_vec()]);
}

/// Les trames des voisins sont données au moteur à tour de rôle : une révocation, la valeur, une
/// révocation.
#[test]
fn a_retraction_a_value_and_a_retraction_hand_back_one_retraction() {
    let mut net = star(2, &[ADMIN, 3], MemStore::new());
    net.host.push(obs(OBS, b"de 2"));
    assert_eq!(net.step(), []);
    net.say(0, revoke(2));
    net.say(0, revoke(3));
    net.say(1, obs(OBS, b"de 3"));
    assert_eq!(net.step(), [retract(OBS)]);
    assert_eq!(net.values(OBS), [b"de 2".to_vec(), b"de 3".to_vec()]);
}

#[test]
fn a_value_cancels_the_retraction_of_its_entity_only() {
    let mut net = star(ADMIN, &[2], written_by_1(&[OBS, OTHER]));
    let stranger = (neighbor(9), matrix::ports::Frame { bytes: vec![1] });
    net.say(0, obs(OBS, b"de 2"));
    net.wire.inbox.borrow_mut().push_back(stranger);
    net.host.push(revoke(1));
    assert_eq!(
        net.step(),
        [Notice::UnknownPeer(neighbor(9)), retract(OTHER)]
    );
}

/// Le voisin 2 écrit un `state` que le journal porte illisible : le pas échoue après la
/// révocation, et garde ses avis.
fn failed_after_a_retraction() -> Star<MemStore> {
    let mut store = written_by_1(&[OBS]);
    store.insert(signed(3, STATE, &[0xff])).expect("insertion");
    let mut net = star(ADMIN, &[2], store);
    net.say(0, obs(STATE, b""));
    net.host.push(revoke(1));
    let failed = net.node.step(at(NOW));
    assert!(
        matches!(failed, Err(NodeError::Engine(EngineError::Mutation(_)))),
        "{failed:?}"
    );
    net
}

#[test]
fn a_retraction_kept_by_a_failed_step_is_handed_back_by_the_next_one() {
    let mut net = failed_after_a_retraction();
    assert_eq!(net.step(), [retract(OBS)]);
}

#[test]
fn a_value_cancels_a_retraction_kept_by_a_failed_step() {
    let mut net = failed_after_a_retraction();
    net.say(0, obs(OBS, b"de 2"));
    assert_eq!(net.step(), []);
    assert_eq!(net.values(OBS), [b"de 1".to_vec(), b"de 2".to_vec()]);
}

#[test]
fn a_storage_failure_hands_back_the_retraction_whose_new_value_is_dropped() {
    let faults = Faults::default();
    let store = Failing {
        watch: None,
        inner: Rc::new(RefCell::new(written_by_1(&[OBS]))),
        faults: faults.clone(),
    };
    let mut net = star(ADMIN, &[2], store);
    net.say(0, obs(OBS, b"de 2"));
    net.say(0, obs(OTHER, b"perdue"));
    let revocation = revoke(1);
    net.host.push(revocation.clone());
    // La révocation et la première valeur sont enregistrées, pas la seconde.
    *faults.borrow_mut() = Fault::Inserts { after: 2 };
    assert_eq!(
        net.node.step(at(NOW)),
        Err(NodeError::Storage {
            error: disk_full(),
            notices: vec![
                Notice::WriteRejected {
                    write: revocation,
                    error: EngineError::Store(disk_full()),
                },
                retract(OBS),
            ],
        })
    );
    // Le tour est jeté : la valeur qu'il apportait n'est pas publiée, le retrait reste dû.
    assert_eq!(net.values(OBS), [b"de 1".to_vec()]);
}

/// Le pas échoue sur le `state` illisible après avoir reçu la révocation de la clé 1.
fn failed_before_shutdown() -> Star<MemStore> {
    let mut store = written_by_1(&[OBS]);
    store.insert(signed(3, STATE, &[0xff])).expect("insertion");
    let mut net = star(2, &[ADMIN, 3], store);
    net.say(0, revoke(1));
    net.say(1, obs(STATE, b""));
    let failed = net.node.step(at(NOW));
    assert!(
        matches!(failed, Err(NodeError::Engine(EngineError::Mutation(_)))),
        "{failed:?}"
    );
    net
}

#[test]
fn shutdown_hands_back_a_retraction_still_without_a_value() {
    let mut net = failed_before_shutdown();
    assert_eq!(net.node.shutdown(at(NOW)), Ok(vec![retract(OBS)]));
}

#[test]
fn a_value_written_by_shutdown_cancels_the_retraction() {
    let mut net = failed_before_shutdown();
    net.host.push(obs(OBS, b"de 2"));
    assert_eq!(net.node.shutdown(at(NOW)), Ok(Vec::new()));
    assert_eq!(net.values(OBS), [b"de 1".to_vec(), b"de 2".to_vec()]);
}
