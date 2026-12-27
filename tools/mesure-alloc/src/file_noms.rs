//! Tas retenu par la file des trames en attente d'un nom d'entité, pleine de trames au budget du
//! lien, à 16 places (défaut du moteur) puis 64 (façade `matrix`).

use mx_core::{Hlc, Millis, Operation, Priority, UnixMillis};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_custody::StaticPolicy;
use mx_engine::{
    Action, Engine, EngineConfig, Event, FrameBudget, HostTime, LinkId, Output, RetrySeed,
};
use mx_ports::{Frame, LocalWrite, Signer};
use mx_registry::Registry;
use mx_store_mem::MemStore;

use super::THREAD_LIVE;

type Node = Engine<MemStore, Ed25519Signer>;

const LINK: LinkId = LinkId(0);
const OBJECTS: usize = 100;

fn now() -> HostTime {
    HostTime::new(UnixMillis(1_700_000_000_000), Millis(0))
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn registry() -> Registry {
    let admin = signer(0xad);
    let mut registry = Registry::new("t1", [admin.public_key()]).expect("registre");
    for seed in [1, 2] {
        let key = signer(seed).public_key();
        let prefix = "".parse().expect("préfixe");
        for (entity, payload) in [
            mx_registry::enrolment("t1", &key).expect("enrôlement"),
            mx_registry::acl_grant("t1", &key, &prefix).expect("octroi"),
        ] {
            let op = Operation::new(
                entity,
                Vec::new(),
                Hlc::from_raw(1_000),
                admin.public_key(),
                Priority::Flash,
                payload,
            )
            .expect("opération");
            let verified = open(seal(&op, &admin).expect("scellement")).expect("ouverture");
            registry.admit(&verified).expect("admission");
        }
    }
    registry
}

fn node(seed: u8, budget: usize, capacity: usize) -> Node {
    let mut config = EngineConfig::default();
    config.link_credit_frames = None;
    config.parents_retry_seed = RetrySeed(u64::from(seed));
    config.frame_budget = FrameBudget(budget);
    config.unverified_wait_capacity = capacity.try_into().expect("capacité non nulle");
    Engine::new(
        MemStore::new(),
        signer(seed),
        registry(),
        config,
        StaticPolicy::unsecured(),
    )
}

fn sent(output: Output) -> Vec<Frame> {
    output
        .actions
        .into_iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

fn receive(node: &mut Node, from: u8, frame: Frame) -> Vec<Frame> {
    let peer = mx_core::NodeId(signer(from).public_key().0);
    let event = Event::FrameReceived {
        from: LINK,
        peer,
        frame,
        now: now(),
    };
    sent(node.handle(event).expect("trame"))
}

/// Deux voisins, lien ouvert des deux côtés et plus aucune trame à remettre.
fn linked(budget: usize, capacity: usize) -> (Node, Node) {
    let mut a = node(1, budget, capacity);
    let mut b = node(2, budget, capacity);
    let up = Event::LinkUp {
        link: LINK,
        now: now(),
    };
    let mut to_b = sent(a.handle(up.clone()).expect("lien"));
    let mut to_a = sent(b.handle(up).expect("lien"));
    for _ in 0..50 {
        let replies: Vec<Frame> = std::mem::take(&mut to_b)
            .into_iter()
            .flat_map(|frame| receive(&mut b, 1, frame))
            .collect();
        to_b = std::mem::take(&mut to_a)
            .into_iter()
            .flat_map(|frame| receive(&mut a, 2, frame))
            .collect();
        to_a = replies;
    }
    assert!(to_a.is_empty() && to_b.is_empty(), "le lien se calme");
    (a, b)
}

/// Aucune trame quand le moteur refuse un contenu trop grand pour le budget.
fn write(a: &mut Node, object: usize, payload: usize) -> Vec<Frame> {
    let write = LocalWrite {
        entity: format!("/t1/c42/obs/track/{object:02}")
            .parse()
            .expect("nom"),
        priority: Priority::Flash,
        payload: vec![7; payload],
    };
    let event = Event::LocalWrite { write, now: now() };
    a.handle(event).map(sent).unwrap_or_default()
}

/// Plus grand contenu dont la trame part encore sur un lien de `budget` octets.
fn largest_payload(budget: usize) -> usize {
    let mut a = linked(budget, 16).0;
    (91..budget)
        .rev()
        .find(|payload| !write(&mut a, 0, *payload).is_empty())
        .expect("un contenu tient")
}

/// Octets de tas retenus par le récepteur après `OBJECTS` trames de noms inconnus, et longueur de
/// ces trames.
fn retained(budget: usize, payload: usize, capacity: usize) -> (isize, usize) {
    let (mut a, mut b) = linked(budget, capacity);
    let frames: Vec<Frame> = (0..OBJECTS)
        .flat_map(|object| write(&mut a, object, payload))
        .collect();
    assert_eq!(frames.len(), OBJECTS);
    let longest = frames.iter().map(|f| f.bytes.len()).max().expect("trames");
    assert!(longest <= budget);
    let before = THREAD_LIVE.with(std::cell::Cell::get);
    for frame in &frames {
        drop(receive(&mut b, 1, frame.clone()));
    }
    let after = THREAD_LIVE.with(std::cell::Cell::get);
    let evicted = u64::try_from(OBJECTS - capacity).expect("petit");
    assert_eq!(b.evicted(), evicted, "chaque trame a attendu son nom");
    (after - before, longest)
}

#[test]
fn a_full_name_wait_queue_retains_at_most_these_bytes() {
    for (budget, bounds) in [(200, [8_000, 32_000]), (1_200, [24_000, 96_000])] {
        let payload = largest_payload(budget);
        for (capacity, bound) in [16, 64].into_iter().zip(bounds) {
            let (bytes, longest) = retained(budget, payload, capacity);
            println!(
                "trames de {budget} o (mesurée {longest}), {capacity} places : {bytes} o retenus"
            );
            assert!(longest + 8 > budget, "trame pleine : {longest}");
            let frames = isize::try_from(capacity * longest).expect("petit");
            assert!((frames..=bound).contains(&bytes), "{bytes}");
        }
    }
}
