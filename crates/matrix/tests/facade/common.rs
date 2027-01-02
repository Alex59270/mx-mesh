//! Provision, adaptateur factice et transport en mémoire, par la façade publique seulement.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use matrix::mx_core::{
    EntityPrefix, Hlc, Millis, NodeId, Operation, Priority, PublicKey, UnixMillis, VerifiedOp,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, LocalWrite, Signer, Transport, TransportError,
};
use matrix::{HostTime, NodeConfig};

pub(crate) const START: u64 = 1_700_000_000_000;

/// Instant `ms` millisecondes après le départ, horloges murale et monotone d'accord.
pub(crate) fn at(ms: u64) -> HostTime {
    HostTime::new(UnixMillis(START + ms), Millis(ms))
}

pub(crate) fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

pub(crate) fn key(seed: u8) -> PublicKey {
    signer(seed).public_key()
}

pub(crate) fn neighbor(seed: u8) -> NodeId {
    NodeId(key(seed).0)
}

pub(crate) fn admin() -> Ed25519Signer {
    signer(0xad)
}

pub(crate) fn anchored_registry(theatre: &str) -> Registry {
    Registry::new(theatre, [admin().public_key()]).expect("registre")
}

/// Opérations qui enrôlent la clé de `seed` et lui octroient tout le théâtre.
pub(crate) fn provisioning(theatre: &str, seed: u8) -> [VerifiedOp; 2] {
    let target = key(seed);
    let enrolment = mx_registry::enrolment(theatre, &target).expect("enrôlement");
    let prefix: EntityPrefix = "".parse().expect("préfixe");
    let grant = mx_registry::acl_grant(theatre, &target, &prefix).expect("octroi");
    [enrolment, grant].map(|(entity, payload)| {
        let op = Operation::new(
            entity,
            Vec::new(),
            Hlc::from_raw(1_000),
            admin().public_key(),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        open(seal(&op, &admin()).expect("scellement")).expect("ouverture")
    })
}

/// Registre `t1` où les clés des `seeds` sont enrôlées et peuvent tout écrire.
pub(crate) fn registry(seeds: &[u8]) -> Registry {
    let mut registry = anchored_registry("t1");
    for seed in seeds {
        for op in provisioning("t1", *seed) {
            registry.admit(&op).expect("admission");
        }
    }
    registry
}

fn temporary(name: &str, content: &[u8]) -> PathBuf {
    static FILES: AtomicUsize = AtomicUsize::new(0);
    let file = FILES.fetch_add(1, Ordering::Relaxed);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{}-{file}-{name}", std::process::id()));
    std::fs::write(&path, content).expect("écriture");
    path
}

pub(crate) fn load(toml: &str) -> NodeConfig {
    NodeConfig::from_file(temporary("mx.toml", toml.as_bytes())).expect("configuration")
}

/// Configuration du nœud de graine `seed`, fichier d'identité écrit, suivie de `extra`.
pub(crate) fn config_for(seed: u8, extra: &str) -> NodeConfig {
    let identity = temporary("node.key", &[seed; 32]);
    load(&format!("[node]\nidentity = {identity:?}\n{extra}"))
}

pub(crate) fn write(entity: &str, priority: Priority, payload: &[u8]) -> LocalWrite {
    LocalWrite {
        entity: entity.parse().expect("nom"),
        priority,
        payload: payload.to_vec(),
    }
}

/// Aucun `step` des tests n'approche cette durée.
const WINDOW: Duration = Duration::from_secs(60);
/// Aucun test n'en approche autant : la suite entière tient en moins que cela.
const WINDOWS: u32 = 3;

/// Surveille le test du fil courant par ses appels aux ports, et arrête le processus, donc le
/// fait échouer, dans deux cas : plus aucun appel pendant une [`WINDOW`] (un `step` ne rend pas la
/// main, rien d'autre ne peut l'interrompre) ou un test encore en cours après [`WINDOWS`].
fn watch() -> Arc<AtomicU64> {
    let calls = Arc::new(AtomicU64::new(0));
    let seen = Arc::clone(&calls);
    let test = std::thread::current().name().unwrap_or("?").to_owned();
    std::thread::spawn(move || {
        // `eprintln!` serait capturé par le harnais et perdu.
        let give_up = |why: &str| {
            let _ = writeln!(std::io::stderr(), "{test} : {why}");
            std::process::abort();
        };
        for _ in 0..WINDOWS {
            let before = seen.load(Ordering::Relaxed);
            std::thread::sleep(WINDOW);
            // Le test fini, son fil a rendu sa poignée.
            if Arc::strong_count(&seen) == 1 {
                return;
            }
            if seen.load(Ordering::Relaxed) == before {
                give_up("`step` ne rend pas la main");
            }
        }
        give_up("test trop long");
    });
    calls
}

fn port_called() {
    thread_local! {
        static CALLS: Arc<AtomicU64> = watch();
    }
    CALLS.with(|calls| calls.fetch_add(1, Ordering::Relaxed));
}

#[derive(Debug, Default)]
pub(crate) struct HostState {
    pub(crate) writes: VecDeque<LocalWrite>,
    pub(crate) published: Vec<EntityUpdate>,
}

/// Système hôte factice, dont le test garde une poignée.
#[derive(Debug, Clone, Default)]
pub(crate) struct Host(pub Rc<RefCell<HostState>>);

impl Host {
    pub(crate) fn push(&self, write: LocalWrite) {
        self.0.borrow_mut().writes.push_back(write);
    }

    pub(crate) fn pending(&self) -> usize {
        self.0.borrow().writes.len()
    }

    pub(crate) fn published(&self) -> Vec<(String, Vec<u8>)> {
        self.0
            .borrow()
            .published
            .iter()
            .map(|update| (update.entity.as_str().to_owned(), update.value.clone()))
            .collect()
    }
}

impl Adapter for Host {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        port_called();
        self.0.borrow_mut().writes.pop_front()
    }

    fn publish(&mut self, update: EntityUpdate) {
        port_called();
        self.0.borrow_mut().published.push(update);
    }
}

pub(crate) type Queue = Rc<RefCell<VecDeque<(NodeId, Frame)>>>;

/// Transport en mémoire : ce qu'il émet va dans `outbox`, ce qu'il reçoit vient de `inbox`.
#[derive(Debug, Clone)]
pub(crate) struct Wire {
    pub(crate) me: NodeId,
    pub(crate) inbox: Queue,
    pub(crate) outbox: Queue,
    pub(crate) sent: Rc<RefCell<Vec<(Destination, usize)>>>,
    pub(crate) broken: Rc<RefCell<bool>>,
}

impl Wire {
    pub(crate) fn alone(seed: u8) -> Self {
        Self {
            me: neighbor(seed),
            inbox: Queue::default(),
            outbox: Queue::default(),
            sent: Rc::default(),
            broken: Rc::default(),
        }
    }

    pub(crate) fn pair(a: u8, b: u8) -> (Self, Self) {
        let first = Self::alone(a);
        let mut second = Self::alone(b);
        second.inbox = first.outbox.clone();
        second.outbox = first.inbox.clone();
        (first, second)
    }
}

impl Transport for Wire {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        port_called();
        if *self.broken.borrow() {
            return Err(TransportError::Unreachable);
        }
        self.sent.borrow_mut().push((to.clone(), frame.bytes.len()));
        self.outbox.borrow_mut().push_back((self.me, frame));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        port_called();
        self.inbox.borrow_mut().pop_front()
    }
}
