//! La façade avec un journal `redb` sur disque et 10 voisins en mémoire, en temps réel : retard des
//! alertes, taille des lots, octets écrits, mémoire d'un tour et démarrage après une révocation.
//! N'emploie que l'API publique, pour se compiler aussi avant les écritures groupées.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use matrix::mx_core::{
    DataClass, EntityName, EntityPrefix, Hlc, Millis, NodeId, OpId, Operation, ParentPrefix,
    Priority, PublicKey, UnixMillis, VerifiedOp,
};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry::{self, Registry};
use matrix::ports::{
    Adapter, Destination, EntityUpdate, Frame, Inserted, LocalWrite, Signer, Store, StoreError,
    SyncDigest, SyncKey, SyncRange, Transport, TransportError,
};
use matrix::{HostTime, Node, NodeBuilder, NodeConfig, Notice};
use mx_store_mem::MemStore;
use mx_store_redb::RedbStore;

const NODE: u8 = 1;
const NEIGHBORS: std::ops::RangeInclusive<u8> = 2..=11;
const ADMIN: u8 = 0xad;
const ENTITIES: u64 = 200;
const STATES: u64 = 20;
const FRAME: usize = 1_200;
/// Début de la mesure : les objets sont créés avant.
const WARMUP_MS: u64 = 2_000;

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn node_id(seed: u8) -> NodeId {
    NodeId(signer(seed).public_key().0)
}

fn wall() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("horloge");
    u64::try_from(since.as_millis()).expect("horloge")
}

fn directory() -> PathBuf {
    let base = std::env::var_os("MX_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
    let dir = base.join(format!("mesure-tour-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dossier");
    dir
}

fn registry() -> Registry {
    let admin = signer(ADMIN);
    let mut registry = Registry::new("t1", [admin.public_key()]).expect("registre");
    for seed in NEIGHBORS.chain([NODE]) {
        let target = signer(seed).public_key();
        let prefix: EntityPrefix = "".parse().expect("préfixe");
        for (entity, payload) in [
            mx_registry::enrolment("t1", &target).expect("enrôlement"),
            mx_registry::acl_grant("t1", &target, &prefix).expect("octroi"),
        ] {
            let op = sealed(&admin, &entity, Vec::new(), 1_000, Priority::Flash, payload);
            registry.admit(&op).expect("admission");
        }
    }
    registry
}

fn sealed(
    author: &Ed25519Signer,
    entity: &EntityName,
    parents: Vec<OpId>,
    hlc: u64,
    priority: Priority,
    payload: Vec<u8>,
) -> VerifiedOp {
    let op = Operation::new(
        entity.clone(),
        parents,
        Hlc::from_raw(hlc),
        author.public_key(),
        priority,
        payload,
    )
    .expect("opération");
    open(seal(&op, author).expect("scellement")).expect("ouverture")
}

fn frame(op: &VerifiedOp) -> Frame {
    mx_engine::encode_envelope_frame(&op.to_envelope(), FRAME).expect("trame")
}

fn name(text: &str) -> EntityName {
    text.parse().expect("nom")
}

/// Delta `state` « poser » : `[0, h'...']` en CBOR.
fn set(value: u64) -> Vec<u8> {
    let mut payload = vec![0x82, 0x00, 0x48];
    payload.extend(value.to_be_bytes());
    payload
}

/// Ce que l'hôte et le transport factices voient passer.
#[derive(Default)]
struct World {
    start: Option<Instant>,
    inbox: VecDeque<(NodeId, Frame)>,
    writes: VecDeque<LocalWrite>,
    /// Alerte attendue : son arrivée ou sa mise à disposition, en ms.
    due: HashMap<String, f64>,
    /// Retards en ms, par sorte d'alerte.
    delays: [Vec<f64>; 3],
    /// Alerte locale relevée, pas encore partie.
    leaving: Vec<f64>,
    published: u64,
    sent: u64,
    keep: bool,
    outbox: Vec<(Destination, Frame)>,
}

const KINDS: [&str; 3] = ["obs reçue", "state reçue", "obs écrite ici"];

impl World {
    fn elapsed(&self) -> f64 {
        self.start
            .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1_000.0)
    }
}

#[derive(Clone, Default)]
struct Ports(Rc<RefCell<World>>);

impl Adapter for Ports {
    fn poll_write(&mut self) -> Option<LocalWrite> {
        let mut world = self.0.borrow_mut();
        let write = world.writes.pop_front()?;
        if let Some(due) = world.due.remove(write.entity.as_str()) {
            world.leaving.push(due);
        }
        Some(write)
    }

    fn publish(&mut self, update: EntityUpdate) {
        let mut world = self.0.borrow_mut();
        world.published += 1;
        if let Some(due) = world.due.remove(update.entity.as_str()) {
            let kind = usize::from(update.entity.as_str().contains("/state/"));
            let delay = world.elapsed() - due;
            world.delays[kind].push(delay);
        }
    }
}

impl Transport for Ports {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let mut world = self.0.borrow_mut();
        world.sent += 1;
        let now = world.elapsed();
        for due in std::mem::take(&mut world.leaving) {
            world.delays[2].push(now - due);
        }
        if world.keep {
            world.outbox.push((to.clone(), frame));
        }
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.0.borrow_mut().inbox.pop_front()
    }
}

#[derive(Default)]
struct Commits {
    /// Durée en ms, octets écrits, lignes du lot.
    all: Vec<(f64, u64, u64)>,
    observations: BTreeSet<EntityName>,
    operations: u64,
}

/// Journal qui relève chaque validation.
struct Watched<S> {
    inner: S,
    commits: Rc<RefCell<Commits>>,
}

fn written_bytes() -> u64 {
    let io = std::fs::read_to_string("/proc/self/io").unwrap_or_default();
    io.lines()
        .find_map(|line| line.strip_prefix("write_bytes: "))
        .and_then(|value| value.parse().ok())
        .unwrap_or(0)
}

impl<S: Store> Store for Watched<S> {
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        let obs = (op.op().class() == DataClass::Obs).then(|| op.op().id().clone());
        let inserted = self.inner.insert(op)?;
        if inserted == Inserted::New {
            let mut commits = self.commits.borrow_mut();
            match obs {
                Some(entity) => drop(commits.observations.insert(entity)),
                None => commits.operations += 1,
            }
        }
        Ok(inserted)
    }

    fn commit(&mut self) -> Result<(), StoreError> {
        let (before, start) = (written_bytes(), Instant::now());
        self.inner.commit()?;
        let took = start.elapsed().as_secs_f64() * 1_000.0;
        let bytes = written_bytes().saturating_sub(before);
        let mut commits = self.commits.borrow_mut();
        let rows = commits.observations.len() as u64 + commits.operations;
        commits.observations.clear();
        commits.operations = 0;
        if rows > 0 {
            commits.all.push((took, bytes, rows));
        }
        Ok(())
    }

    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.get(id)
    }
    fn heads(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.heads(entity)
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        self.inner.latest_obs(entity)
    }
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        self.inner.remove_obs(entity)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        self.inner.missing_parents()
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys(after, limit)
    }
    fn ops_by_prefix(&self, prefix: ParentPrefix) -> Result<Vec<OpId>, StoreError> {
        self.inner.ops_by_prefix(prefix)
    }
    fn entity_ops(&self, entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        self.inner.entity_ops(entity)
    }
    fn entities_by_author(&self, author: &PublicKey) -> Result<Vec<EntityName>, StoreError> {
        self.inner.entities_by_author(author)
    }
    fn entities_by_author_page(
        &self,
        author: &PublicKey,
        after: Option<&EntityName>,
        limit: usize,
    ) -> Result<Vec<EntityName>, StoreError> {
        self.inner.entities_by_author_page(author, after, limit)
    }
    fn sync_keys_by_priority(
        &self,
        priority: Priority,
        after: Option<&SyncKey>,
        limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        self.inner.sync_keys_by_priority(priority, after, limit)
    }
    fn sync_digest(&self, range: SyncRange, priority: Priority) -> Result<SyncDigest, StoreError> {
        self.inner.sync_digest(range, priority)
    }
    fn max_local_hlc(&self, author: &PublicKey) -> Result<Option<Hlc>, StoreError> {
        self.inner.max_local_hlc(author)
    }
}

fn builder(seed: u8, ports: &Ports, dir: &std::path::Path) -> NodeBuilder<Ports, Ports> {
    let identity = dir.join(format!("{seed}.key"));
    std::fs::write(&identity, [seed; 32]).expect("identité");
    let config = dir.join(format!("{seed}.toml"));
    std::fs::write(
        &config,
        format!("[node]\nidentity = {identity:?}\n[transport]\nframe_bytes = {FRAME}\n"),
    )
    .expect("configuration");
    NodeBuilder::new(NodeConfig::from_file(config).expect("configuration"))
        .adapter(ports.clone())
        .transport(ports.clone())
        .registry(registry())
}

/// Ouvre les 10 liens : chaque voisin répond à l'ouverture puis se tait.
fn connect<S: Store>(
    node: &mut Node<Ports, Ports, S>,
    ports: &Ports,
    dir: &std::path::Path,
    ip: bool,
) {
    let mut peers: Vec<_> = NEIGHBORS
        .map(|seed| {
            let peer_ports = Ports::default();
            peer_ports.0.borrow_mut().keep = true;
            let builder = builder(seed, &peer_ports, dir);
            let peer = if ip {
                builder.neighbor_over(node_id(NODE), matrix::LinkKind::Ip)
            } else {
                builder.neighbor(node_id(NODE))
            };
            (seed, peer_ports, peer.build().expect("voisin"))
        })
        .collect();
    ports.0.borrow_mut().keep = true;
    for round in 0..10 {
        let now = HostTime::new(UnixMillis(wall()), Millis(round));
        node.step(now).expect("ouverture");
        let sent = std::mem::take(&mut ports.0.borrow_mut().outbox);
        for (seed, peer_ports, peer) in &mut peers {
            let to = Destination::Peer(node_id(*seed));
            let frames = sent.iter().filter(|(d, _)| *d == to);
            let inbox = frames.map(|(_, f)| (node_id(NODE), f.clone()));
            peer_ports.0.borrow_mut().inbox.extend(inbox);
            peer.step(now).expect("voisin");
            let answers = std::mem::take(&mut peer_ports.0.borrow_mut().outbox);
            let inbox = answers.into_iter().map(|(_, f)| (node_id(*seed), f));
            ports.0.borrow_mut().inbox.extend(inbox);
        }
    }
    let mut world = ports.0.borrow_mut();
    world.keep = false;
    world.outbox.clear();
}

/// Un pas dont aucune écriture n'est refusée : un refus fausserait tout ce qui est compté.
fn step<S: Store>(node: &mut Node<Ports, Ports, S>, time: HostTime) {
    for notice in node.step(time).expect("pas") {
        assert!(
            !matches!(notice, Notice::WriteRejected { .. }),
            "{notice:?}"
        );
    }
}

enum Arrival {
    Frame(NodeId, Frame),
    Write(LocalWrite),
}

/// Trafic daté : `obs` et `state` reçus des `senders` premiers voisins, plus une alerte `Flash` de
/// chaque sorte par seconde, à un instant qui glisse dans la seconde.
fn traffic(obs: u64, state: u64, senders: u64, ms: u64) -> Vec<(u64, Option<String>, Arrival)> {
    let start = wall();
    let authors: Vec<Ed25519Signer> = NEIGHBORS.map(signer).collect();
    let mut all = Vec::new();
    let mut counter = 0;
    let mut heads: HashMap<u64, OpId> = HashMap::new();
    let mut received = |at: u64, rank: u64, entity: &str, parents, priority, payload| {
        counter += 1;
        let sender = usize::try_from(rank % senders).expect("rang");
        let hlc = ((start + at) << 16) | (counter & 0xffff);
        let op = sealed(
            &authors[sender],
            &name(entity),
            parents,
            hlc,
            priority,
            payload,
        );
        let from = NodeId(authors[sender].public_key().0);
        (op.id(), Arrival::Frame(from, frame(&op)))
    };
    for n in 0..obs * ms / 1_000 {
        let at = n * 1_000 / obs;
        let entity = format!("/t1/c42/obs/track/{}", n % ENTITIES);
        let (_, arrival) = received(at, n, &entity, Vec::new(), Priority::Routine, vec![7; 100]);
        all.push((at, None, arrival));
    }
    for n in 0..state * ms / 1_000 {
        let at = n * 1_000 / state;
        let slot = n % STATES;
        let entity = format!("/t1/c42/state/track/{slot}");
        let parents = heads.get(&slot).copied().into_iter().collect();
        // Toujours le même auteur pour une entité : pas d'équivoque ni de branche.
        let (id, arrival) = received(at, slot, &entity, parents, Priority::Routine, set(n));
        heads.insert(slot, id);
        all.push((at, None, arrival));
    }
    for n in 0..ms / 1_000 {
        for (kind, offset) in [(0, 137), (1, 471), (2, 809)] {
            let at = n * 1_000 + (n * 263 + offset) % 1_000;
            let class = ["obs", "state", "obs"][kind];
            let entity = format!("/t1/c42/{class}/alerte{kind}/{n}");
            let payload = if kind == 1 { set(n) } else { vec![9; 100] };
            let arrival = if kind == 2 {
                Arrival::Write(LocalWrite {
                    entity: name(&entity),
                    priority: Priority::Flash,
                    payload,
                })
            } else {
                received(at, n, &entity, Vec::new(), Priority::Flash, payload).1
            };
            all.push((at, Some(entity), arrival));
        }
    }
    all.sort_by_key(|(at, ..)| *at);
    all
}

fn percentile(sorted: &[f64], p: usize) -> f64 {
    let rank = (sorted.len() * p).div_ceil(100).max(1);
    sorted.get(rank - 1).copied().unwrap_or(f64::NAN)
}

fn summary(mut values: Vec<f64>) -> String {
    values.sort_by(f64::total_cmp);
    format!(
        "n={} p50={:.1} p99={:.1} max={:.1}",
        values.len(),
        percentile(&values, 50),
        percentile(&values, 99),
        percentile(&values, 100)
    )
}

/// `retard <obs/s> <state/s> <voisins qui émettent> <secondes> [coupure en s]`. Avec une coupure,
/// ce qui devait arriver pendant ces secondes, à partir de la 10e, arrive d'un coup à la fin, et le
/// retard se compte depuis cette arrivée.
pub(crate) fn delays(args: &[u64]) {
    let [obs, state, senders, secs, cut @ ..] = args else {
        panic!("retard <obs/s> <state/s> <voisins> <secondes> [coupure]");
    };
    let dir = directory();
    let commits = Rc::<RefCell<Commits>>::default();
    let ports = Ports::default();
    let journal = RedbStore::open(dir.join("journal.redb"), "t1", signer(NODE).public_key());
    let store = Watched {
        inner: journal.expect("journal"),
        commits: commits.clone(),
    };
    let mut builder = builder(NODE, &ports, &dir).store(store);
    for seed in NEIGHBORS {
        builder = builder.neighbor(node_id(seed));
    }
    let mut node = builder.build().expect("nœud");
    connect(&mut node, &ports, &dir, false);
    let mut schedule: VecDeque<_> = traffic(*obs, *state, *senders, secs * 1_000).into();
    if let Some(cut) = cut.first() {
        let (from, to) = (10_000, 10_000 + cut * 1_000);
        for (at, ..) in &mut schedule {
            if (from..to).contains(at) {
                *at = to;
            }
        }
    }
    commits.borrow_mut().all.clear();
    let start = Instant::now();
    ports.0.borrow_mut().start = Some(start);
    let (mut longest, mut expected, mut measuring) = (0.0_f64, [0; 3], false);
    loop {
        let now = u64::try_from(start.elapsed().as_millis()).expect("durée");
        if !measuring && now >= WARMUP_MS {
            measuring = true;
            commits.borrow_mut().all.clear();
            let mut world = ports.0.borrow_mut();
            (world.published, world.sent) = (0, 0);
        }
        {
            let mut world = ports.0.borrow_mut();
            while schedule.front().is_some_and(|(at, ..)| *at <= now) {
                let (at, alert, arrival) = schedule.pop_front().expect("arrivée");
                if let Some(entity) = alert.filter(|_| at >= WARMUP_MS) {
                    let kind = usize::from(entity.contains("/state/"));
                    let kind = if matches!(arrival, Arrival::Write(_)) {
                        2
                    } else {
                        kind
                    };
                    expected[kind] += 1;
                    world.due.insert(entity, at as f64);
                }
                match arrival {
                    Arrival::Frame(from, frame) => world.inbox.push_back((from, frame)),
                    Arrival::Write(write) => world.writes.push_back(write),
                }
            }
        }
        let before = Instant::now();
        let at = u64::try_from(start.elapsed().as_millis()).expect("durée");
        let time = HostTime::new(UnixMillis(wall()), Millis(at + 100));
        step(&mut node, time);
        if measuring {
            longest = longest.max(before.elapsed().as_secs_f64() * 1_000.0);
        }
        let drained = ports.0.borrow().inbox.is_empty() && ports.0.borrow().writes.is_empty();
        let backlog = node.next_deadline().is_some_and(|due| due.0 <= wall());
        if schedule.is_empty() && drained && !backlog {
            break;
        }
        // Une trame ou une écriture réveille l'hôte ; sans rien, il rappelle au bout de 10 ms.
        if !backlog {
            let next = schedule.front().map_or(u64::MAX, |(at, ..)| *at);
            let wake = next.saturating_sub(at).min(10);
            std::thread::sleep(Duration::from_millis(wake));
        }
    }
    let wall_s = (start.elapsed().as_millis() as f64 - WARMUP_MS as f64) / 1_000.0;
    let world = ports.0.borrow();
    println!("CAS obs={obs} state={state} voisins={senders} secondes={secs} coupure={cut:?}");
    for (kind, label) in KINDS.iter().enumerate() {
        let lost = expected[kind] - world.delays[kind].len();
        println!(
            "RETARD {label} : {} perdues={lost} (ms)",
            summary(world.delays[kind].clone())
        );
    }
    let all = &commits.borrow().all;
    let bytes: u64 = all.iter().map(|c| c.1).sum();
    println!(
        "VALIDATION durée : {} (ms)",
        summary(all.iter().map(|c| c.0).collect())
    );
    println!(
        "VALIDATION lignes : {}",
        summary(all.iter().map(|c| c.2 as f64).collect())
    );
    println!(
        "VALIDATION octets : {}",
        summary(all.iter().map(|c| c.1 as f64).collect())
    );
    println!(
        "TOTAL validations={} octets={bytes} publiées={} envoyées={} durée={wall_s:.1}s pas_max={longest:.1}ms",
        all.len(),
        world.published,
        world.sent
    );
    drop(node);
    std::fs::remove_dir_all(dir).expect("nettoyage");
}

/// `gardes` : pic du tas pendant un pas, au-dessus de l'état d'avant le pas. Les envois et les
/// publications sont jetés par les ports : ne restent que ce que le nœud retient.
pub(crate) fn held() {
    let dir = directory();
    for (label, received, written, size) in [
        ("calme", 10, 2, 100),
        ("plein, 100 o", 256, 64, 100),
        ("plein, 1 000 o", 256, 64, 1_000),
    ] {
        // Avec un `state` écrit en premier, rien ne sort avant la validation : la façade retient
        // aussi les publications et les écritures elles-mêmes.
        for (flash, state) in [(false, false), (true, false), (false, true), (true, true)] {
            let ports = Ports::default();
            let mut builder = builder(NODE, &ports, &dir).store(MemStore::new());
            for seed in NEIGHBORS {
                builder = builder.neighbor_over(node_id(seed), matrix::LinkKind::Ip);
            }
            let mut node = builder.build().expect("nœud");
            connect(&mut node, &ports, &dir, true);
            let priority = if flash {
                Priority::Flash
            } else {
                Priority::Routine
            };
            {
                let mut world = ports.0.borrow_mut();
                let hlc = wall() << 16;
                for n in 0..received {
                    let seed = 2 + u8::try_from(n % 10).expect("voisin");
                    let entity = name(&format!("/t1/c42/obs/track/{n}"));
                    let payload = vec![7; size];
                    let op = sealed(&signer(seed), &entity, Vec::new(), hlc, priority, payload);
                    world.inbox.push_back((node_id(seed), frame(&op)));
                }
                if state {
                    world.writes.push_back(LocalWrite {
                        entity: name("/t1/c42/state/track/0"),
                        priority: Priority::Routine,
                        payload: set(0),
                    });
                }
                for n in 0..written {
                    world.writes.push_back(LocalWrite {
                        entity: name(&format!("/t1/c42/obs/ici/{n}")),
                        priority,
                        payload: vec![7; size],
                    });
                }
                world.sent = 0;
            }
            let before = crate::live();
            crate::reset_peak();
            let now = HostTime::new(UnixMillis(wall()), Millis(100));
            step(&mut node, now);
            println!(
                "GARDES {label}, {}{} : reçues={received} écrites={written} envoyées={} pic={} o reste={} o",
                if flash { "Flash" } else { "Routine" },
                if state { ", avec state" } else { "" },
                ports.0.borrow().sent,
                crate::peak().saturating_sub(before),
                crate::live().saturating_sub(before),
            );
        }
    }
    std::fs::remove_dir_all(dir).expect("nettoyage");
}

/// `retrait` : durée du premier pas d'un nœud dont le journal porte une révocation pas encore
/// suivie du retrait des `obs` de la clé.
pub(crate) fn removal() {
    for count in [100, 1_000] {
        let (mut firsts, mut stops) = (Vec::new(), Vec::new());
        let mut bytes = 0;
        for _ in 0..6 {
            let dir = directory();
            let mut journal =
                RedbStore::open(dir.join("journal.redb"), "t1", signer(NODE).public_key())
                    .expect("journal");
            let hlc = wall() << 16;
            for n in 0..count {
                let entity = name(&format!("/t1/c42/obs/track/{n}"));
                let op = sealed(
                    &signer(2),
                    &entity,
                    Vec::new(),
                    hlc,
                    Priority::Routine,
                    vec![7],
                );
                journal.insert(op).expect("insertion");
            }
            let (entity, payload) =
                mx_registry::revocation("t1", &signer(2).public_key(), Hlc::from_raw(0))
                    .expect("révocation");
            let revocation = sealed(
                &signer(ADMIN),
                &entity,
                Vec::new(),
                hlc,
                Priority::Flash,
                payload,
            );
            journal.insert(revocation).expect("insertion");
            journal.commit().expect("validation");
            let commits = Rc::<RefCell<Commits>>::default();
            let ports = Ports::default();
            let store = Watched {
                inner: journal,
                commits: commits.clone(),
            };
            let mut node = builder(NODE, &ports, &dir)
                .store(store)
                .build()
                .expect("nœud");
            let before = written_bytes();
            let start = Instant::now();
            step(&mut node, HostTime::new(UnixMillis(wall()), Millis(0)));
            firsts.push(start.elapsed().as_secs_f64() * 1_000.0);
            // Le retrait attend comme une `obs` : l'arrêt le valide.
            let start = Instant::now();
            node.shutdown(HostTime::new(UnixMillis(wall()), Millis(1)))
                .expect("arrêt");
            stops.push(start.elapsed().as_secs_f64() * 1_000.0);
            bytes = written_bytes().saturating_sub(before);
            drop(node);
            std::fs::remove_dir_all(dir).expect("nettoyage");
        }
        let done = summary(firsts);
        println!("RETRAIT {count} obs, premier pas : {done} (ms)");
        println!(
            "RETRAIT {count} obs, arrêt : {} (ms) ; octets={bytes}",
            summary(stops)
        );
    }
}
