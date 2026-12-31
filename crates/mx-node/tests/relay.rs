//! `mx-node` déclare ses voisins en IP : celui du milieu d'une chaîne relaie une alerte `Flash`
//! dès sa réception.

#[path = "common/chain.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod chain;
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;
#[path = "common/peer.rs"]
#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod peer;
#[path = "common/wire.rs"]
mod wire;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use matrix::mx_core::{Millis, NodeId, Priority, UnixMillis};
use matrix::ports::{Destination, Frame, LocalWrite, Transport, TransportError};
use matrix::HostTime;
use mx_node::Config;
use mx_store_mem::MemStore;

use common::key;
use wire::{Queue, Wire};

/// 2023-11-14T22:13:20Z.
const START: u64 = 1_700_000_000_000;

fn at(ms: u64) -> HostTime {
    HostTime::new(UnixMillis(START + ms), Millis(ms))
}

fn clock() -> UnixMillis {
    UnixMillis(START)
}

/// Transport du nœud du milieu, qui garde le destinataire de chaque trame.
#[derive(Default)]
struct Hub {
    inbox: Queue,
    outbox: Rc<RefCell<VecDeque<(NodeId, Frame)>>>,
}

impl Transport for Hub {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let Destination::Peer(to) = to else {
            return Err(TransportError::Unreachable);
        };
        self.outbox.borrow_mut().push_back((*to, frame));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.inbox.borrow_mut().pop_front()
    }
}

#[test]
fn the_middle_of_a_chain_of_three_relays_a_flash_alert_at_once() {
    let essai = chain::trial(3);
    let ids = [0, 1, 2].map(|node| NodeId(key(chain::NODES[node]).0));
    let (inbox, outbox) = (Queue::default(), Rc::default());
    let hub = Hub {
        inbox: Rc::clone(&inbox),
        outbox: Rc::clone(&outbox),
    };
    let config = Config::from_file(essai.join("b/node.toml")).expect("configuration");
    let neighbors = config.neighbors();
    let mut middle = config
        .assemble(hub, MemStore::new(), neighbors, clock)
        .expect("assemblage");
    let ends = ["a", "c"].map(|name| {
        let wire = Wire {
            me: if name == "a" { ids[0] } else { ids[2] },
            inbox: Queue::default(),
            outbox: Queue::default(),
        };
        let queues = (Rc::clone(&wire.inbox), Rc::clone(&wire.outbox));
        let dir = essai.join(name);
        let identity = dir.join("identity.key");
        let (node, writes) = peer::peer(
            &identity,
            &dir.join("rights.toml"),
            key(chain::NODES[1]),
            wire,
            MemStore::new(),
        );
        (node, writes, queues)
    });
    let [mut a, mut c] = ends;

    // Ouvre les liens à l'instant 0, jusqu'au silence. Rend les trames du milieu vers `c`.
    let mut settle = |a: &mut (
        matrix::Node<peer::Writes, Wire>,
        peer::Writes,
        (Queue, Queue),
    ),
                      c: &mut (
        matrix::Node<peer::Writes, Wire>,
        peer::Writes,
        (Queue, Queue),
    ),
                      now: HostTime| {
        let mut towards_c = Vec::new();
        for _ in 0..100 {
            a.0.step(now).expect("pas");
            middle.node.step(now).expect("pas");
            c.0.step(now).expect("pas");
            let mut moved = false;
            for end in [&*a, &*c] {
                let sent: Vec<_> = end.2 .1.borrow_mut().drain(..).collect();
                moved |= !sent.is_empty();
                inbox.borrow_mut().extend(sent);
            }
            let sent: Vec<(NodeId, Frame)> = outbox.borrow_mut().drain(..).collect();
            for (to, frame) in sent {
                moved = true;
                let end = if to == ids[0] { &*a } else { &*c };
                if to == ids[2] {
                    towards_c.push(frame.clone());
                }
                end.2 .0.borrow_mut().push_back((ids[1], frame));
            }
            if !moved {
                return towards_c;
            }
        }
        panic!("des trames circulent encore");
    };

    settle(&mut a, &mut c, at(0));
    a.1 .0.borrow_mut().push_back(LocalWrite {
        entity: "/t1/c1/obs/track/alerte".parse().expect("nom"),
        priority: Priority::Flash,
        payload: b"alerte".to_vec(),
    });
    let relayed = settle(&mut a, &mut c, at(10));
    // Sans le relais, `c` n'aurait l'alerte qu'à la réconciliation suivante.
    assert!(
        relayed
            .iter()
            .any(|frame| frame.bytes.windows(6).any(|bytes| bytes == b"alerte")),
        "{relayed:?}"
    );
}
