//! La publication vers TAK : des nœuds, de faux serveurs TLS sur la boucle locale, le vrai
//! client.
//!
//! Le client juge `stale` et `time` à l'heure du système : les objets de ces tests datent du
//! départ du banc et expirent en 2099.

#[expect(dead_code, reason = "banc partagé, pris en partie")]
mod common;
#[path = "common/mesh.rs"]
mod mesh;
#[path = "common/pki.rs"]
#[expect(dead_code, reason = "certificats partagés, pris en partie")]
mod pki;
#[path = "common/server.rs"]
#[expect(dead_code, reason = "faux serveur partagé, pris en partie")]
mod server;

use std::io;
use std::num::NonZeroUsize;
use std::thread;
use std::time::{Duration, Instant};

use common::{
    admin, config, name, node_of, provisioning, registry, sealed, signer, wires, Clock, Journal,
    START,
};
use matrix::mx_core::{
    DataClass, EntityName, EntityPrefix, Hlc, Millis, OpId, Priority, UnixMillis, VerifiedOp,
};
use matrix::mx_registry;
use matrix::ports::{Adapter, EntityUpdate, Inserted, Signer, Store, StoreError, SyncKey};
use matrix::{Action, HostTime, NodeBuilder, Notice};
use mesh::*;
use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotLimits, CotObservation, CotType, Latitude, Longitude,
    PublicationCounts, Uid,
};
use mx_store_mem::MemStore;
use pki::Authority;
use server::*;

const HOUR: u64 = 3_600_000;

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
        let mut link = Link::new(&authority, "tak-2", node.input.clone(), node.output.clone());
        if kept {
            // Le journal gardé ne part qu'au premier `step`.
            assert_silent(&mut link);
            mesh.run(20);
        } else {
            mesh.run(20);
            assert_eq!(link.counts(), PublicationCounts::default());
            mesh.heal();
            mesh.run(100);
        }
        link.published(1);
        assert_eq!(link.end(), [sent("u", 0)], "{kept}");
    }
}

/// Le client a présenté le nœud, puis rien ne part de lui : 500 ms, soit plus de vingt réveils du
/// fil d'un client qui publie.
fn assert_silent(link: &mut Link) {
    let presentation = link
        .session
        .receive(|clear| ends_an_event(clear, PRESENTATION));
    link.clear.extend(presentation);
    thread::sleep(Duration::from_millis(500));
    assert_eq!(link.counts(), PublicationCounts::default());
}

/// Vrai si `clear` porte en entier l'événement de `uid`.
fn ends_an_event(clear: &[u8], uid: &str) -> bool {
    let text = String::from_utf8_lossy(clear);
    text.split_once(&format!("uid=\"{uid}\""))
        .is_some_and(|(_, rest)| rest.contains("</event>"))
}

/// UID et `time` de ce que la session reçoit, les repères exceptés, triés. Deux repères écrits
/// l'un après l'autre par le nœud `index` : quand le premier est arrivé, la session a pris l'état
/// de la sortie ; tout ce qu'elle y a pris précède donc le second.
fn received(mesh: &mut Mesh, index: usize, link: &mut Link, round: u32) -> Vec<(String, u64)> {
    for step in 0..2 {
        let mark = format!("fin-{round}-{step}");
        let input = &mesh.nodes[index].input;
        input.offer(observation(&mark, 9)).expect("file");
        assert_eq!(mesh.run_retracting(5, index), []);
        let more = link.session.receive(|clear| ends_an_event(clear, &mark));
        link.clear.extend(more);
    }
    let mut all = objects(&link.clear);
    all.retain(|(uid, _)| !uid.starts_with("fin-"));
    all.sort();
    all
}

fn link_to(authority: &Authority, server: &str, node: &CotNode) -> Link {
    Link::new(authority, server, node.input.clone(), node.output.clone())
}

fn at(ms: u64) -> Hlc {
    Hlc::from_raw((START + ms) << 16)
}

/// Observation de la clé de `author`, écrite `ms` après le départ, au `time` de `second`.
fn stored(author: u8, uid: &str, ms: u64, second: u32) -> VerifiedOp {
    let payload = observation(uid, second).encode().expect("contenu");
    let author = signer(author);
    sealed(&author, name(uid), at(ms), Priority::Routine, payload)
}

/// Opération d'administration, écrite après toutes les observations.
fn decided((entity, payload): (EntityName, Vec<u8>)) -> VerifiedOp {
    sealed(&admin(), entity, at(4_000), Priority::Flash, payload)
}

fn journal_of(ops: impl IntoIterator<Item = VerifiedOp>) -> Journal {
    let mut journal = Journal::default();
    for op in ops {
        journal.insert(op).expect("insertion");
    }
    journal
}

/// Journal gardé du nœud 1 : `u` de la clé 1, `w` de la sienne, `a` et `b` de la clé 3, `c` et `d`
/// de la clé 4, `a` et `c` écrits avant l'instant 1,5 s, `b` et `d` après ; puis `decisions`.
fn kept_journal(decisions: impl IntoIterator<Item = VerifiedOp>) -> Journal {
    let observations = [
        stored(1, "u", 100, 0),
        stored(2, "w", 100, 0),
        stored(3, "a", 1_000, 0),
        stored(3, "b", 2_000, 0),
        stored(4, "c", 1_000, 0),
        stored(4, "d", 2_000, 0),
    ];
    let rights = [3, 4].into_iter().flat_map(provisioning);
    journal_of(observations.into_iter().chain(rights).chain(decisions))
}

fn revoked(author: u8, horizon: Hlc) -> VerifiedOp {
    let key = signer(author).public_key();
    decided(mx_registry::revocation("t1", &key, horizon).expect("révocation"))
}

/// La clé 3 révoquée et le droit d'écrire de la clé 4 retiré, à l'instant 1,5 s.
fn partial_cuts() -> [VerifiedOp; 2] {
    let everything: EntityPrefix = "".parse().expect("préfixe");
    let key = signer(4).public_key();
    let retraction =
        mx_registry::acl_retraction("t1", &key, &everything, at(1_500)).expect("retrait");
    [revoked(3, at(1_500)), decided(retraction)]
}

/// Toutes les coupures : restent `a`, `c` et `w`.
fn every_cut() -> impl Iterator<Item = VerifiedOp> {
    partial_cuts()
        .into_iter()
        .chain([revoked(1, Hlc::from_raw(0))])
}

/// Banc à deux nœuds dont le second, coupé de son voisin, redémarre sur `journal`, avant tout
/// `step`.
fn restarted_on(journal: Journal) -> Mesh {
    let mut mesh = Mesh::new(2);
    mesh.cut(0, 1);
    mesh.now.set(START + 10_000);
    mesh.restart(1, journal);
    mesh
}

fn first_of(uids: &[&str]) -> Vec<(String, u64)> {
    uids.iter().map(|uid| sent(uid, 0)).collect()
}

/// Un client démarré avant le premier `step` du nœud redémarré sur `journal` ne reçoit rien
/// avant lui, puis les seuls objets de `admitted`.
fn assert_sent_only_from_the_first_step(journal: Journal, admitted: &[&str]) {
    let authority = Authority::new();
    let mut mesh = restarted_on(journal);
    let mut link = link_to(&authority, "tak-1", &mesh.nodes[1]);
    assert_silent(&mut link);
    assert_eq!(mesh.run_retracting(20, 1), []);
    assert_eq!(received(&mut mesh, 1, &mut link, 0), first_of(admitted));
}

/// Un client démarré après le premier `step`, puis reconnecté, reçoit les objets de `admitted`.
fn assert_sent_to_a_new_and_a_reconnected_client(journal: Journal, admitted: &[&str]) {
    let authority = Authority::new();
    let mut mesh = restarted_on(journal);
    assert_eq!(mesh.run_retracting(20, 1), []);
    let mut link = link_to(&authority, "tak-2", &mesh.nodes[1]);
    assert_eq!(received(&mut mesh, 1, &mut link, 0), first_of(admitted));
    link.reconnect(|| {});
    assert_eq!(received(&mut mesh, 1, &mut link, 1), first_of(admitted));
}

#[test]
fn a_client_started_before_the_first_step_gets_only_the_admitted_objects_from_it() {
    assert_sent_only_from_the_first_step(kept_journal(every_cut()), &["a", "c", "w"]);
}

#[test]
fn a_new_and_a_reconnected_client_get_no_revoked_object_after_a_restart() {
    assert_sent_to_a_new_and_a_reconnected_client(kept_journal(every_cut()), &["a", "c", "w"]);
}

#[test]
fn a_client_started_before_the_first_step_gets_every_kept_object_without_revocation() {
    let all = ["a", "b", "c", "d", "u", "w"];
    assert_sent_only_from_the_first_step(kept_journal([]), &all);
}

#[test]
fn a_new_and_a_reconnected_client_get_every_kept_object_without_revocation() {
    let all = ["a", "b", "c", "d", "u", "w"];
    assert_sent_to_a_new_and_a_reconnected_client(kept_journal([]), &all);
}

#[test]
fn a_client_started_before_the_first_step_gets_no_object_written_after_the_horizon() {
    let admitted = ["a", "c", "u", "w"];
    assert_sent_only_from_the_first_step(kept_journal(partial_cuts()), &admitted);
}

#[test]
fn a_new_and_a_reconnected_client_get_no_object_written_after_the_horizon() {
    let admitted = ["a", "c", "u", "w"];
    assert_sent_to_a_new_and_a_reconnected_client(kept_journal(partial_cuts()), &admitted);
}

#[test]
fn a_revocation_received_after_the_restart_withdraws_the_republished_object() {
    let authority = Authority::new();
    let mut mesh = Mesh::new(2);
    let input = mesh.nodes[1].input.clone();
    input.offer(observation("u", 0)).expect("file");
    mesh.run(20);
    assert!(mesh.present(0, "u").is_some());
    mesh.cut(0, 1);
    let journal = mesh.nodes[0].journal.clone();
    mesh.restart(0, journal);
    let mut link = link_to(&authority, "tak-1", &mesh.nodes[0]);
    assert_silent(&mut link);
    assert_eq!(mesh.run_retracting(20, 0), []);
    link.published(1);
    let mut journal = mesh.nodes[1].journal.clone();
    let (entity, payload) =
        mx_registry::revocation("t1", &signer(2).public_key(), Hlc::from_raw(0))
            .expect("révocation");
    let hlc = Hlc::from_raw(mesh.now.get() << 16);
    let revocation = sealed(&admin(), entity, hlc, Priority::Flash, payload);
    journal.insert(revocation).expect("insertion");
    mesh.restart(1, journal);
    mesh.heal();
    assert_eq!(mesh.run_retracting(400, 0), [name("u")]);
    let mut late = link_to(&authority, "tak-2", &mesh.nodes[0]);
    assert_eq!(received(&mut mesh, 0, &mut late, 0), []);
    link.reconnect(|| {});
    assert_eq!(received(&mut mesh, 0, &mut link, 1), []);
}

/// Journal qui garde aussi les `obs` supplantées, au contraire de `MemStore` : la dernière rendue
/// est la plus récente de celles qui restent.
#[derive(Default)]
struct KeepsAll(Vec<VerifiedOp>);

impl KeepsAll {
    fn latest(&self, entity: &EntityName) -> Option<usize> {
        self.0
            .iter()
            .rposition(|op| op.op().id() == entity && op.op().class() == DataClass::Obs)
    }
}

impl Store for KeepsAll {
    fn commit(&mut self) -> Result<(), StoreError> {
        Ok(())
    }
    fn insert(&mut self, op: VerifiedOp) -> Result<Inserted, StoreError> {
        if self.0.iter().any(|held| held.id() == op.id()) {
            return Ok(Inserted::AlreadyPresent);
        }
        self.0.push(op);
        self.0.sort_by_key(|op| (op.op().hlc(), op.id()));
        Ok(Inserted::New)
    }
    fn get(&self, id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self.0.iter().find(|op| op.id() == *id).cloned())
    }
    fn heads(&self, _entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Ok(Vec::new())
    }
    fn latest_obs(&self, entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        Ok(self.latest(entity).and_then(|at| self.0.get(at)).cloned())
    }
    fn remove_obs(&mut self, entity: &EntityName) -> Result<(), StoreError> {
        if let Some(at) = self.latest(entity) {
            self.0.remove(at);
        }
        Ok(())
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        Ok(Vec::new())
    }
    fn sync_keys(&self, after: Option<&SyncKey>, limit: usize) -> Result<Vec<SyncKey>, StoreError> {
        let keys = self.0.iter().map(|op| SyncKey {
            hlc: op.op().hlc(),
            id: op.id(),
        });
        Ok(keys
            .filter(|key| after.is_none_or(|after| key > after))
            .take(limit)
            .collect())
    }
}

#[test]
fn the_valid_observation_the_journal_still_holds_is_the_one_sent() {
    let authority = Authority::new();
    let mut store = KeepsAll::default();
    let kept = [
        stored(2, "u", 100, 0),
        stored(1, "u", 200, 1),
        revoked(1, Hlc::from_raw(0)),
    ];
    for op in kept {
        store.insert(op).expect("insertion");
    }
    let clock: Clock = Box::new(|| UnixMillis(START + 10_000));
    let adapter = CotAdapter::new(area(), clock, CotLimits::default(), &store).expect("adaptateur");
    let (input, output) = (adapter.input(), adapter.output());
    let mut node = NodeBuilder::new(config(2, 1_200))
        .adapter(adapter)
        .transport(wires().0)
        .registry(registry(&[1, 2]))
        .store(store)
        .build()
        .expect("nœud");
    let mut link = Link::new(&authority, "tak", input.clone(), output);
    assert_silent(&mut link);
    let now = HostTime::new(UnixMillis(START + 10_000), Millis(10_000));
    node.step(now).expect("pas");
    link.published(1);
    input.offer(observation("fin", 9)).expect("file");
    node.step(now).expect("pas");
    let more = link.session.receive(|clear| ends_an_event(clear, "fin"));
    link.clear.extend(more);
    assert_eq!(objects(&link.clear), [sent("u", 0), sent("fin", 9)]);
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

/// Au repos, un objet publié part sans attendre le réveil de 250 ms du fil : après des repos
/// étalés, ce réveil donnerait une médiane de plus de 100 ms. Seul le meilleur de 3 essais compte,
/// contre un retard isolé de la machine ; chacun suit le même repos, donc attendrait ce réveil
/// aussi longtemps.
#[test]
fn an_object_published_at_rest_is_sent_without_waiting_for_the_next_quarter_second() {
    let authority = Authority::new();
    let mut adapter = adapter();
    let mut link = Link::new(&authority, "tak", adapter.input(), adapter.output());
    let whole = |clear: &[u8]| clear.ends_with(b"</event>");
    // La présentation.
    link.session.receive(whole);
    let mut delays: Vec<Duration> = (0..20_u32)
        .map(|n| {
            let rest = Duration::from_millis(u64::from(20 + n * 97 % 250));
            (0..3_u32)
                .map(|attempt| {
                    thread::sleep(rest);
                    let value = observation("u", n * 3 + attempt);
                    let published = Instant::now();
                    publish(&mut adapter, &value);
                    link.session.receive(whole);
                    published.elapsed()
                })
                .min()
                .expect("trois essais")
        })
        .collect();
    delays.sort();
    assert!(delays[10] < Duration::from_millis(60), "{delays:?}");
}
