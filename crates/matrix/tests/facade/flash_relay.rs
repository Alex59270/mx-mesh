//! Relais `Flash` réglé par lien depuis la façade (#565).

use std::collections::BTreeMap;

use crate::common::*;
use crate::node::{builder, TestNode};
use matrix::mx_core::{Priority, UnixMillis};
use matrix::ports::Destination;
use matrix::{BuildError, LinkKind, NodeBuilder};
use mx_store_mem::MemStore;

const ENTITY: &str = "/t1/c42/state/alerte/a";
/// Charge d'un `state` qui pose « alerte » : le tableau CBOR `[0, h'alerte']`.
const SET_ALERT: &[u8] = b"\x82\x00\x46alerte";
/// La valeur que l'hôte en reçoit.
const ALERT: &[u8] = b"alerte";
/// Une période de réconciliation du moteur (`DEFAULT_SYNC_PERIOD`).
const SYNC_PERIOD: u64 = 30_000;
/// Au-delà, l'échange est tenu pour sans fin.
const ROUNDS: usize = 100;

/// Déclarations de voisins d'un nœud, appliquées à son assembleur.
pub(crate) type Declare = fn(NodeBuilder<Host, Wire>) -> NodeBuilder<Host, Wire>;

/// Nœuds de graines 1, 2 et 3 (rangs 0, 1 et 2), reliés par un réseau qui remet chaque trame à
/// son destinataire et la compte.
pub(crate) struct Net {
    pub(crate) nodes: Vec<TestNode>,
    pub(crate) hosts: Vec<Host>,
    pub(crate) wires: Vec<Wire>,
    /// (émetteur, destinataire) vers (trames, octets).
    traffic: BTreeMap<(usize, usize), (usize, usize)>,
}

impl Net {
    /// Construit les trois nœuds et laisse leurs liens s'ouvrir à l'instant 0.
    pub(crate) fn new(declare: [Declare; 3]) -> Self {
        let wires: Vec<Wire> = (1..=3).map(Wire::alone).collect();
        let hosts: Vec<Host> = (1..=3).map(|_| Host::default()).collect();
        let nodes = (1..=3)
            .zip(&wires)
            .zip(&hosts)
            .zip(declare)
            .map(|(((seed, wire), host), declare)| {
                let builder = builder(seed, host, wire).registry(registry(&[1, 2, 3]));
                declare(builder).build().expect("nœud")
            })
            .collect();
        let mut net = Self {
            nodes,
            hosts,
            wires,
            traffic: BTreeMap::new(),
        };
        net.settle(0);
        net
    }

    /// Fait avancer tous les nœuds à l'instant `ms`, jusqu'à ce qu'aucune trame ne circule.
    pub(crate) fn settle(&mut self, ms: u64) {
        for _ in 0..ROUNDS {
            for node in &mut self.nodes {
                let notices = node.step(at(ms)).expect("pas");
                assert_eq!(notices, [], "à {ms} ms");
            }
            if !self.deliver() {
                return;
            }
        }
        panic!("des trames circulent encore après {ROUNDS} tours");
    }

    /// Remet les trames émises ; faux quand il n'y en avait aucune.
    fn deliver(&mut self) -> bool {
        let mut any = false;
        for from in 0..self.wires.len() {
            let sent: Vec<_> = self.wires[from].sent.borrow_mut().drain(..).collect();
            let frames: Vec<_> = self.wires[from].outbox.borrow_mut().drain(..).collect();
            assert_eq!(sent.len(), frames.len());
            for ((to, bytes), frame) in sent.into_iter().zip(frames) {
                let Destination::Peer(to) = to else {
                    panic!("diffusion");
                };
                let to = self.wires.iter().position(|w| w.me == to).expect("pair");
                let count = self.traffic.entry((from, to)).or_default();
                count.0 += 1;
                count.1 += bytes;
                self.wires[to].inbox.borrow_mut().push_back(frame);
                any = true;
            }
        }
        any
    }

    pub(crate) fn write(&mut self, node: usize, priority: Priority, ms: u64) {
        self.hosts[node].push(write(ENTITY, priority, SET_ALERT));
        self.settle(ms);
    }

    /// Comme [`Net::write`], mais ce que `node` émet alors se perd.
    pub(crate) fn write_lost(&mut self, node: usize, priority: Priority, ms: u64) {
        self.hosts[node].push(write(ENTITY, priority, SET_ALERT));
        self.nodes[node].step(at(ms)).expect("pas");
        self.wires[node].sent.borrow_mut().clear();
        self.wires[node].outbox.borrow_mut().clear();
    }

    pub(crate) fn next_deadline(&self, node: usize) -> Option<UnixMillis> {
        self.nodes[node].next_deadline()
    }

    /// Nombre de fois où l'hôte du nœud `node` a reçu l'alerte.
    pub(crate) fn alerts(&self, node: usize) -> usize {
        let alert = (ENTITY.to_owned(), ALERT.to_vec());
        let published = self.hosts[node].published();
        published.iter().filter(|p| **p == alert).count()
    }
}

/// Un bout de chaîne : un lien IP vers le milieu.
const END: Declare = |b| b.neighbor_over(neighbor(2), LinkKind::Ip);

fn ip_chain() -> [Declare; 3] {
    chain(|b| {
        b.neighbor_over(neighbor(1), LinkKind::Ip)
            .neighbor_over(neighbor(3), LinkKind::Ip)
    })
}

/// Trois nœuds, chacun voisin IP des deux autres.
fn ip_chain_closed() -> [Declare; 3] {
    [
        |b| {
            b.neighbor_over(neighbor(2), LinkKind::Ip)
                .neighbor_over(neighbor(3), LinkKind::Ip)
        },
        |b| {
            b.neighbor_over(neighbor(1), LinkKind::Ip)
                .neighbor_over(neighbor(3), LinkKind::Ip)
        },
        |b| {
            b.neighbor_over(neighbor(1), LinkKind::Ip)
                .neighbor_over(neighbor(2), LinkKind::Ip)
        },
    ]
}

/// Le nœud du milieu déclare `middle` ; les deux bouts, leur lien en IP.
fn chain(middle: Declare) -> [Declare; 3] {
    [END, middle, END]
}

/// L'alerte écrite par le premier arrive au troisième sans que l'heure avance.
#[track_caller]
fn assert_relayed(mut net: Net) {
    net.write(0, Priority::Flash, 0);
    assert_eq!((net.alerts(1), net.alerts(2)), (1, 1));
}

/// L'alerte s'arrête au deuxième, puis la réconciliation la livre au troisième.
#[track_caller]
fn assert_reconciled_only(mut net: Net) {
    net.write(0, Priority::Flash, 0);
    assert_eq!((net.alerts(1), net.alerts(2)), (1, 0));
    net.settle(SYNC_PERIOD);
    assert_eq!((net.alerts(1), net.alerts(2)), (1, 1));
}

#[test]
fn ip_links_relay_a_flash_alert_without_waiting() {
    assert_relayed(Net::new(ip_chain()));
}

#[test]
fn a_radio_link_does_not_relay_and_reconciliation_delivers() {
    assert_reconciled_only(Net::new(chain(|b| {
        b.neighbor_over(neighbor(1), LinkKind::Ip)
            .neighbor_over(neighbor(3), LinkKind::Radio)
    })));
}

#[test]
fn a_neighbor_of_unknown_kind_does_not_relay() {
    assert_reconciled_only(Net::new(chain(|b| {
        b.neighbor(neighbor(1)).neighbor(neighbor(3))
    })));
}

#[test]
fn the_host_forces_the_relay_on_over_radio_whatever_the_call_order() {
    let after: Declare = |b| {
        b.neighbor(neighbor(1))
            .neighbor_over(neighbor(3), LinkKind::Radio)
            .flash_relay(neighbor(3), true)
    };
    let before: Declare = |b| {
        b.flash_relay(neighbor(3), true)
            .neighbor(neighbor(1))
            .neighbor_over(neighbor(3), LinkKind::Radio)
    };
    for middle in [after, before] {
        assert_relayed(Net::new(chain(middle)));
    }
}

#[test]
fn the_host_forces_the_relay_off_over_ip_whatever_the_call_order() {
    let after: Declare = |b| {
        b.neighbor(neighbor(1))
            .neighbor_over(neighbor(3), LinkKind::Ip)
            .flash_relay(neighbor(3), false)
    };
    let before: Declare = |b| {
        b.flash_relay(neighbor(3), false)
            .neighbor(neighbor(1))
            .neighbor_over(neighbor(3), LinkKind::Ip)
    };
    for middle in [after, before] {
        assert_reconciled_only(Net::new(chain(middle)));
    }
}

#[test]
fn the_last_forced_setting_wins() {
    assert_relayed(Net::new(chain(|b| {
        b.neighbor(neighbor(1))
            .neighbor(neighbor(3))
            .flash_relay(neighbor(3), false)
            .flash_relay(neighbor(3), true)
    })));
}

/// Changer d'adaptateur, de transport ou de journal garde les réglages déjà donnés.
#[test]
fn settings_given_before_the_components_are_kept() {
    let wires: Vec<Wire> = (1..=3).map(Wire::alone).collect();
    let hosts: Vec<Host> = (1..=3).map(|_| Host::default()).collect();
    let node = |seed: u8, declared: NodeBuilder| {
        let at = usize::from(seed) - 1;
        declared
            .adapter(hosts[at].clone())
            .transport(wires[at].clone())
            .store(MemStore::new())
            .registry(registry(&[1, 2, 3]))
            .build()
            .expect("nœud")
    };
    let config = |seed| NodeBuilder::new(config_for(seed, ""));
    let nodes = vec![
        node(1, config(1).neighbor(neighbor(2))),
        node(
            2,
            config(2)
                .neighbor_over(neighbor(1), LinkKind::Radio)
                .neighbor(neighbor(3))
                .flash_relay(neighbor(3), true),
        ),
        node(3, config(3).neighbor(neighbor(2))),
    ];
    let mut net = Net {
        nodes,
        hosts,
        wires,
        traffic: BTreeMap::new(),
    };
    net.settle(0);
    assert_relayed(net);
}

/// Deux voisins de natures différentes, déclarés dans les deux ordres : le réglage suit le voisin.
#[test]
fn each_setting_reaches_its_own_neighbor() {
    let radio_first: Declare = |b| {
        b.neighbor_over(neighbor(1), LinkKind::Radio)
            .neighbor_over(neighbor(3), LinkKind::Ip)
    };
    let ip_first: Declare = |b| {
        b.neighbor_over(neighbor(3), LinkKind::Ip)
            .neighbor_over(neighbor(1), LinkKind::Radio)
    };
    for middle in [radio_first, ip_first] {
        // Vers le troisième, IP : relayée. Vers le premier, radio : pas relayée.
        assert_relayed(Net::new(chain(middle)));
        let mut net = Net::new(chain(middle));
        net.write(2, Priority::Flash, 0);
        assert_eq!((net.alerts(1), net.alerts(0)), (1, 0));
    }
}

#[test]
fn only_flash_is_relayed() {
    for priority in [Priority::Immediate, Priority::Routine] {
        let mut net = Net::new(ip_chain());
        net.write(0, priority, 0);
        // Avant toute réconciliation périodique, et après les vidages de file ordinaires.
        for ms in (1_000..SYNC_PERIOD).step_by(1_000) {
            net.settle(ms);
        }
        assert_eq!((net.alerts(1), net.alerts(2)), (1, 0), "{priority:?}");
    }
}

/// Trois nœuds IP en boucle, avec ou sans relais, renvoi coupé : trames et octets d'une alerte, par lien,
/// jusqu'à extinction puis sur une minute.
fn loop_traffic(relay: bool) -> [BTreeMap<(usize, usize), (usize, usize)>; 2] {
    let declare: [Declare; 3] = if relay {
        [
            |b| {
                b.neighbor_over(neighbor(2), LinkKind::Ip)
                    .neighbor_over(neighbor(3), LinkKind::Ip)
                    .flash_repeat(neighbor(2), false)
                    .flash_repeat(neighbor(3), false)
            },
            |b| {
                b.neighbor_over(neighbor(1), LinkKind::Ip)
                    .neighbor_over(neighbor(3), LinkKind::Ip)
                    .flash_repeat(neighbor(1), false)
                    .flash_repeat(neighbor(3), false)
            },
            |b| {
                b.neighbor_over(neighbor(1), LinkKind::Ip)
                    .neighbor_over(neighbor(2), LinkKind::Ip)
                    .flash_repeat(neighbor(1), false)
                    .flash_repeat(neighbor(2), false)
            },
        ]
    } else {
        [
            |b| {
                b.neighbor(neighbor(2))
                    .neighbor(neighbor(3))
                    .flash_repeat(neighbor(2), false)
                    .flash_repeat(neighbor(3), false)
            },
            |b| {
                b.neighbor(neighbor(1))
                    .neighbor(neighbor(3))
                    .flash_repeat(neighbor(1), false)
                    .flash_repeat(neighbor(3), false)
            },
            |b| {
                b.neighbor(neighbor(1))
                    .neighbor(neighbor(2))
                    .flash_repeat(neighbor(1), false)
                    .flash_repeat(neighbor(2), false)
            },
        ]
    };
    let mut net = Net::new(declare);
    net.traffic.clear();
    net.write(0, Priority::Flash, 0);
    let quiet = net.traffic.clone();
    for ms in (1_000..=60_000).step_by(1_000) {
        net.settle(ms);
    }
    // L'auteur publie aussi sa propre écriture, une fois.
    assert_eq!([0, 1, 2].map(|n| net.alerts(n)), [1, 1, 1]);
    [quiet, net.traffic]
}

#[test]
fn an_ip_loop_goes_quiet_and_each_host_gets_the_alert_once() {
    let [with, with_minute] = loop_traffic(true);
    let [without, without_minute] = loop_traffic(false);
    println!("jusqu'à extinction, avec : {with:?}\njusqu'à extinction, sans : {without:?}");
    println!("sur 60 s, avec : {with_minute:?}\nsur 60 s, sans : {without_minute:?}");
    let frames = |t: &BTreeMap<(usize, usize), (usize, usize)>, link| {
        t.get(&link).map_or(0, |c: &(usize, usize)| c.0)
    };
    // Le surcoût immédiat : une copie de B vers C, une de C vers B, aucune vers l'auteur.
    for link in [(0, 1), (0, 2), (1, 0), (2, 0), (1, 2), (2, 1)] {
        let extra = usize::from(link == (1, 2) || link == (2, 1));
        assert_eq!(
            frames(&with, link),
            frames(&without, link) + extra,
            "{link:?}"
        );
        // Une minute plus tard, le surcoût est resté celui de ces deux copies.
        let bytes = |t: &BTreeMap<(usize, usize), (usize, usize)>| t.get(&link).map_or(0, |c| c.1);
        assert_eq!(
            bytes(&with_minute) - bytes(&without_minute),
            bytes(&with) - bytes(&without),
            "{link:?}"
        );
    }
}

#[test]
fn an_ip_loop_with_resends_goes_quiet_and_each_host_gets_the_alert_once() {
    let mut net = Net::new(ip_chain_closed());
    net.write(0, Priority::Flash, 0);
    for ms in (1_000..=9_000).step_by(1_000) {
        net.settle(ms);
    }
    let after_the_resends: usize = net.traffic.values().map(|c| c.0).sum();
    for ms in (10_000..SYNC_PERIOD).step_by(1_000) {
        net.settle(ms);
    }
    assert_eq!([0, 1, 2].map(|n| net.alerts(n)), [1, 1, 1]);
    let total: usize = net.traffic.values().map(|c| c.0).sum();
    assert_eq!(total, after_the_resends, "plus rien après le second renvoi");
}

#[test]
fn forcing_the_relay_of_an_undeclared_neighbor_is_refused() {
    for relay in [true, false] {
        let built = builder(1, &Host::default(), &Wire::alone(1))
            .neighbor(neighbor(2))
            .flash_relay(neighbor(3), relay)
            .build();
        assert_eq!(
            built.err(),
            Some(BuildError::UnknownNeighbor(neighbor(3))),
            "{relay}"
        );
    }
}

#[test]
fn a_neighbor_declared_with_and_without_a_kind_is_a_duplicate() {
    let built = builder(1, &Host::default(), &Wire::alone(1))
        .neighbor(neighbor(2))
        .neighbor_over(neighbor(2), LinkKind::Ip)
        .build();
    assert_eq!(
        built.err(),
        Some(BuildError::DuplicateNeighbor(neighbor(2)))
    );
}
