//! Un nœud arrêté puis reconstruit sur le même journal sur disque.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use crate::node::{builder, run};
use matrix::mx_core::{EntityName, Hlc, Millis, OpId, Operation, Priority, UnixMillis, VerifiedOp};
use matrix::mx_crypto::{open, seal, Ed25519Signer};
use matrix::mx_registry;
use matrix::ports::Store;
use matrix::{Action, EngineError, HostTime, Node, Notice};
use mx_custody::StaticPolicy;
use mx_engine::{encode_envelope_frame, Engine, EngineConfig, Event, LinkId, Uncommitted};
use mx_store_redb::{RedbStore, ResetReport};

/// Dossier propre à un test, supprimé à la fin.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static DIRS: AtomicUsize = AtomicUsize::new(0);
        let number = DIRS.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("restart-{}-{number}", std::process::id()));
        std::fs::create_dir_all(&path).expect("dossier");
        Self(path)
    }

    fn path(&self) -> PathBuf {
        self.0.join("journal.redb")
    }

    fn journal(&self) -> RedbStore {
        RedbStore::open(self.path(), "t1", key(1)).expect("journal")
    }

    /// Change un bit à chaque endroit du fichier qui porte `content`, et vérifie que le journal
    /// est refusé comme abîmé.
    fn damage(&self, content: &[u8]) {
        let mut bytes = std::fs::read(self.path()).expect("journal");
        let held: Vec<usize> = (0..bytes.len())
            .filter(|at| bytes[*at..].starts_with(content))
            .collect();
        assert!(!held.is_empty());
        for at in held {
            bytes[at] ^= 1;
        }
        std::fs::write(self.path(), bytes).expect("journal abîmé");
        let refused = RedbStore::open(self.path(), "t1", key(1));
        assert!(refused.is_err_and(|error| error.is_damaged()));
    }

    fn reset(&self) -> (RedbStore, ResetReport) {
        RedbStore::reset(self.path(), "t1", key(1)).expect("remise à zéro")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Contenu canonique d'une écriture `state` « poser » d'un octet : `[0, h'xx']` en CBOR.
fn set(value: u8) -> [u8; 4] {
    [0x82, 0x00, 0x41, value]
}

fn refuses_its_own_writes(node: &mut Node<Host, Wire, RedbStore>, host: &Host, now: u64) -> bool {
    host.push(write("/t1/c42/obs/track/a", Priority::Routine, b"ici"));
    let notices = node.step(at(now)).expect("pas");
    matches!(
        notices.as_slice(),
        [Notice::WriteRejected {
            error: EngineError::AccessDenied { .. },
            ..
        }]
    )
}

/// Au retour de `step`, ce qui y a été écrit ou reçu est dans le fichier : le nœud détruit sans
/// `shutdown` ne perd rien.
#[test]
fn what_a_step_wrote_or_received_is_on_disk_when_it_returns() {
    let (local, remote) = ("/t1/c42/obs/track/a", "/t1/c42/obs/track/b");
    let scratch = Scratch::new();
    let (wire_peer, wire) = Wire::pair(2, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(2, &host_peer, &wire_peer)
        .neighbor(neighbor(1))
        .build()
        .expect("voisin");
    {
        let mut node = builder(1, &host, &wire)
            .neighbor(neighbor(2))
            .store(scratch.journal())
            .build()
            .expect("nœud");
        let now = run(&mut node, &mut peer, 0, 5);
        host.push(write(local, Priority::Flash, b"ici"));
        host_peer.push(write(remote, Priority::Flash, b"recue"));
        peer.step(at(now)).expect("voisin");
        node.step(at(now)).expect("pas");
    }

    let journal = scratch.journal();
    for (entity, payload) in [(local, b"ici".as_slice()), (remote, b"recue")] {
        let held = journal
            .latest_obs(&entity.parse().expect("nom"))
            .expect("lecture")
            .expect("obs");
        assert_eq!(held.op().payload(), payload);
    }
}

/// Le nœud de graine 1 écrit un `state`, reçoit sa propre révocation, puis s'arrête : elle n'est
/// plus que dans son journal.
fn revoked_then_stopped(scratch: &Scratch) {
    let (wire_admin, wire) = Wire::pair(0xad, 1);
    let (host_admin, host) = (Host::default(), Host::default());
    let mut admin = builder(0xad, &host_admin, &wire_admin)
        .neighbor(neighbor(1))
        .build()
        .expect("administrateur");
    let mut node = builder(1, &host, &wire)
        .neighbor(neighbor(0xad))
        .store(scratch.journal())
        .build()
        .expect("nœud");
    let mut now = 0;
    for _ in 0..5 {
        admin.step(at(now)).expect("pas");
        node.step(at(now)).expect("pas");
        now += 100;
    }
    assert!(!refuses_its_own_writes(&mut node, &host, now));
    host.push(write(
        "/t1/c42/state/track/a",
        Priority::Routine,
        &set(b'a'),
    ));
    let (entity, payload) =
        mx_registry::revocation("t1", &key(1), Hlc::from_raw(0)).expect("révocation");
    host_admin.push(matrix::ports::LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    });
    for _ in 0..10 {
        admin.step(at(now)).expect("pas");
        node.step(at(now)).expect("pas");
        now += 100;
    }
    assert!(
        refuses_its_own_writes(&mut node, &host, now),
        "révocation reçue"
    );
}

#[test]
fn a_revocation_received_before_a_restart_still_applies_after_it() {
    let scratch = Scratch::new();
    revoked_then_stopped(&scratch);

    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .store(scratch.journal())
        .build()
        .expect("nœud relancé");
    assert!(refuses_its_own_writes(&mut node, &host, 5_000));
}

#[test]
fn a_state_written_again_after_starting_over_is_reported_as_an_equivocation_by_a_peer() {
    let scratch = Scratch::new();
    let (wire_peer, wire) = Wire::pair(2, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(2, &host_peer, &wire_peer)
        .neighbor(neighbor(1))
        .build()
        .expect("pair");
    let mut now = 0;
    {
        let mut node = builder(1, &host, &wire)
            .neighbor(neighbor(2))
            .store(scratch.journal())
            .build()
            .expect("nœud");
        for _ in 0..5 {
            node.step(at(now)).expect("pas");
            peer.step(at(now)).expect("pas");
            now += 100;
        }
        host.push(write(
            "/t1/c42/state/track/a",
            Priority::Routine,
            &set(b'a'),
        ));
        for _ in 0..10 {
            node.step(at(now)).expect("pas");
            peer.step(at(now)).expect("pas");
            now += 100;
        }
        assert_eq!(host_peer.published().len(), 1, "première écriture reçue");
    }
    scratch.damage(&set(b'a'));
    let (journal, report) = scratch.reset();
    assert_eq!(report.recovered, 0);

    let mut node = builder(1, &host, &wire)
        .neighbor(neighbor(2))
        .store(journal)
        .build()
        .expect("nœud reparti de zéro");
    // Écrite avant le premier pas, donc avant tout contact.
    host.push(write(
        "/t1/c42/state/track/a",
        Priority::Routine,
        &set(b'b'),
    ));
    let mut equivocations = 0;
    for _ in 0..20 {
        let own = node.step(at(now)).expect("pas");
        assert!(
            !own.iter()
                .any(|notice| matches!(notice, Notice::WriteRejected { .. })),
            "{own:?}"
        );
        for notice in peer.step(at(now)).expect("pas") {
            if let Notice::Action(Action::Equivocation(proof)) = notice {
                assert_eq!(proof.op_a().author(), key(1));
                equivocations += 1;
            }
        }
        now += 100;
    }
    assert_eq!(equivocations, 1);
}

#[test]
fn a_revocation_taken_back_from_a_damaged_journal_still_applies() {
    let scratch = Scratch::new();
    revoked_then_stopped(&scratch);
    // Le contenu du `state` écrit par le nœud : la révocation a enlevé son `obs`.
    scratch.damage(&set(b'a'));

    let (journal, report) = scratch.reset();
    assert_eq!(report.recovered, 1);
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .store(journal)
        .build()
        .expect("nœud reparti de zéro");
    host.push(write("/t1/c42/obs/track/a", Priority::Routine, b"apres"));
    let notices = node.step(at(5_000)).expect("pas");
    assert!(
        matches!(
            notices.as_slice(),
            [Notice::WriteRejected {
                error: EngineError::AccessDenied { .. },
                ..
            }]
        ),
        "la clé révoquée reste refusée, sans `RevocationIneffective` : {notices:?}"
    );
}

fn sealed_by(seed: u8, entity: &str, payload: &[u8], hlc: Hlc) -> VerifiedOp {
    let op = Operation::new(
        entity.parse().expect("nom"),
        Vec::new(),
        hlc,
        key(seed),
        Priority::Flash,
        payload.to_vec(),
    )
    .expect("opération");
    open(seal(&op, &signer(seed)).expect("scellement")).expect("ouverture")
}

/// Journal coupé entre la révocation de la clé 2 rangée et le retrait de son `obs` : le nœud
/// relancé l'enlève, range l'`obs` plus ancienne d'un voisin, et la garde au redémarrage suivant.
#[test]
fn a_node_cut_before_the_removal_stores_the_older_observation_and_keeps_it_on_disk() {
    let entity = "/t1/c42/obs/track/a";
    let scratch = Scratch::new();
    let mut journal = scratch.journal();
    let later = Hlc::from_raw((START + 10_000) << 16);
    journal
        .insert(sealed_by(2, entity, b"retiree", later))
        .expect("obs");
    let (name, payload) =
        mx_registry::revocation("t1", &key(2), Hlc::from_raw(0)).expect("révocation");
    journal
        .insert(sealed_by(
            0xad,
            name.as_str(),
            &payload,
            Hlc::from_raw(2_000),
        ))
        .expect("révocation rangée");
    journal.commit().expect("validation");
    drop(journal);
    let name = entity.parse().expect("nom");
    assert!(
        scratch
            .journal()
            .latest_obs(&name)
            .expect("lecture")
            .is_some(),
        "l'`obs` à retirer est dans le fichier"
    );

    let (wire_peer, wire) = Wire::pair(3, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(3, &host_peer, &wire_peer)
        .registry(registry(&[1, 2, 3]))
        .neighbor(neighbor(1))
        .build()
        .expect("voisin");
    {
        let mut node = builder(1, &host, &wire)
            .registry(registry(&[1, 2, 3]))
            .neighbor(neighbor(3))
            .store(scratch.journal())
            .build()
            .expect("nœud relancé");
        node.step(at(0)).expect("premier pas");
        host_peer.push(write(entity, Priority::Flash, b"ici"));
        run(&mut node, &mut peer, 100, 10);
        assert_eq!(host.published(), vec![(entity.to_owned(), b"ici".to_vec())]);
    }

    let journal = scratch.journal();
    let held = journal
        .latest_obs(&entity.parse().expect("nom"))
        .expect("journal")
        .expect("obs");
    assert_eq!(held.op().payload(), b"ici");
}

fn held(journal: &RedbStore, entity: &str) -> Option<Vec<u8>> {
    let held = journal
        .latest_obs(&entity.parse().expect("nom"))
        .expect("lecture");
    held.map(|op| op.op().payload().to_vec())
}

/// Arrêt brutal juste après un tour : les alertes, écrite ici ou reçue, sont au journal ; une
/// `obs` `Routine` écrite au tour suivant n'y est pas.
#[test]
fn an_alert_survives_a_node_killed_after_its_turn_where_a_later_observation_does_not() {
    let entities = ["a", "b", "c"].map(|n| format!("/t1/c42/obs/track/{n}"));
    let [local, remote, later] = &entities;
    let scratch = Scratch::new();
    let (wire_peer, wire) = Wire::pair(2, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(2, &host_peer, &wire_peer)
        .neighbor(neighbor(1))
        .build()
        .expect("voisin");
    {
        let mut node = builder(1, &host, &wire)
            .neighbor(neighbor(2))
            .store(scratch.journal())
            .build()
            .expect("nœud");
        let now = run(&mut node, &mut peer, 0, 5);
        host.push(write(local, Priority::Flash, b"ici"));
        host_peer.push(write(remote, Priority::Flash, b"recue"));
        peer.step(at(now)).expect("voisin");
        node.step(at(now)).expect("pas");
        host.push(write(later, Priority::Routine, b"apres"));
        node.step(at(now + 100)).expect("pas");
    }

    let journal = scratch.journal();
    assert_eq!(held(&journal, local), Some(b"ici".to_vec()));
    assert_eq!(held(&journal, remote), Some(b"recue".to_vec()));
    assert_eq!(held(&journal, later), None);
}

/// La révocation et le retrait de l'`obs` qu'elle écarte partent dans la même validation.
#[test]
fn a_revocation_and_the_removal_it_causes_are_on_disk_after_their_turn() {
    let entity = "/t1/c42/obs/track/a";
    let scratch = Scratch::new();
    let (wire_peer, wire) = Wire::pair(2, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(2, &host_peer, &wire_peer)
        .neighbor(neighbor(1))
        .build()
        .expect("voisin");
    let (name, payload) =
        mx_registry::revocation("t1", &key(2), Hlc::from_raw(0)).expect("révocation");
    {
        let mut node = builder(1, &host, &wire)
            .neighbor(neighbor(2))
            .store(scratch.journal())
            .build()
            .expect("nœud");
        let now = run(&mut node, &mut peer, 0, 5);
        host_peer.push(write(entity, Priority::Flash, b"de 2"));
        peer.step(at(now)).expect("voisin");
        node.step(at(now)).expect("pas");
        let revocation = Operation::new(
            name.clone(),
            Vec::new(),
            Hlc::from_raw((START + now) << 16),
            key(0xad),
            Priority::Flash,
            payload,
        )
        .expect("opération");
        let envelope = seal(&revocation, &signer(0xad)).expect("scellement");
        let frame = encode_envelope_frame(&envelope, 400).expect("tient");
        wire.inbox.borrow_mut().push_back((neighbor(2), frame));
        node.step(at(now + 100)).expect("pas");
    }

    let journal = scratch.journal();
    assert_eq!(held(&journal, entity), None);
    assert_eq!(journal.entity_ops(&name).expect("lecture").len(), 1);
}

/// Une coupure qui perd une `obs` déjà envoyée fait reculer l'horloge locale quand celle de l'hôte
/// retarde : le voisin ignore la valeur écrite avant d'avoir rattrapé. Une `obs` `Flash`, elle au
/// journal, garde l'horloge devant.
fn a_cut_node_with_a_late_clock(priority: Priority, ignored: bool) {
    let entity = "/t1/c42/obs/track/a";
    let scratch = Scratch::new();
    let (wire_peer, wire) = Wire::pair(2, 1);
    let (host_peer, host) = (Host::default(), Host::default());
    let mut peer = builder(2, &host_peer, &wire_peer)
        .neighbor(neighbor(1))
        .build()
        .expect("voisin");
    let start = |journal| {
        builder(1, &host, &wire)
            .neighbor(neighbor(2))
            .store(journal)
            .build()
            .expect("nœud")
    };
    let mut now = {
        let mut node = start(scratch.journal());
        let now = run(&mut node, &mut peer, 0, 5);
        host.push(write(entity, priority, b"avant"));
        run(&mut node, &mut peer, now, 10)
    };
    let last = |host: &Host| host.published().pop().map(|p| p.1);
    assert_eq!(last(&host_peer), Some(b"avant".to_vec()));

    // L'hôte redémarre avec 10 s de retard.
    let late = |ms: u64| HostTime::new(UnixMillis(START + ms - 10_000), Millis(ms));
    let mut node = start(scratch.journal());
    host.push(write(entity, Priority::Flash, b"apres"));
    for _ in 0..5 {
        node.step(late(now)).expect("pas");
        peer.step(at(now)).expect("voisin");
        now += 100;
    }
    let expected: &[u8] = if ignored { b"avant" } else { b"apres" };
    assert_eq!(last(&host_peer), Some(expected.to_vec()), "{priority:?}");
    // Deux périodes de réconciliation, sans rien écrire : le voisin rend au nœud ce qu'il a
    // perdu, qui remplace alors la valeur écrite depuis.
    for _ in 0..70 {
        node.step(late(now)).expect("pas");
        peer.step(at(now)).expect("voisin");
        now += 1_000;
    }
    assert_eq!(last(&host), Some(expected.to_vec()), "{priority:?}");
    host.push(write(entity, Priority::Flash, b"ensuite"));
    for _ in 0..5 {
        node.step(late(now)).expect("pas");
        peer.step(at(now)).expect("voisin");
        now += 100;
    }
    assert_eq!(last(&host_peer), Some(b"ensuite".to_vec()), "{priority:?}");
}

#[test]
fn a_cut_node_with_a_late_clock_is_ignored_until_its_neighbor_gives_back_what_it_lost() {
    a_cut_node_with_a_late_clock(Priority::Routine, true);
}

#[test]
fn a_cut_node_with_a_late_clock_is_heard_at_once_when_the_lost_write_was_flash() {
    a_cut_node_with_a_late_clock(Priority::Flash, false);
}

/// Un moteur sur le journal de `scratch`, à qui l'on livre des trames sans jamais valider à sa
/// place.
struct Receiver(Engine<RedbStore, Ed25519Signer>);

impl Receiver {
    fn new(scratch: &Scratch) -> Self {
        Self(Engine::new(
            scratch.journal(),
            signer(1),
            registry(&[1, 2, 3]),
            EngineConfig::default(),
            StaticPolicy::unsecured(),
        ))
    }

    /// Reçoit l'écriture de `seed` sur `entity`, datée `START + offset`, et rend son identifiant.
    fn take(
        &mut self,
        seed: u8,
        entity: EntityName,
        offset: u64,
        parents: &[OpId],
        payload: Vec<u8>,
    ) -> OpId {
        let op = Operation::new(
            entity,
            parents.to_vec(),
            Hlc::from_raw((START << 16) + offset),
            key(seed),
            // Une révocation n'est admise qu'en `Flash`.
            Priority::Flash,
            payload,
        )
        .expect("opération");
        let envelope = seal(&op, &signer(seed)).expect("scellement");
        let id = open(seal(&op, &signer(seed)).expect("scellement"))
            .expect("ouverture")
            .id();
        let frame = encode_envelope_frame(&envelope, 400).expect("tient");
        self.0
            .handle(Event::FrameReceived {
                from: LinkId(1),
                peer: neighbor(2),
                frame,
                now: at(0),
            })
            .expect("réception");
        id
    }
}

/// Contenu canonique d'un ajout d'un octet à un ensemble : `[1, h'xx']` en CBOR.
fn add(element: u8) -> Vec<u8> {
    vec![0x82, 0x01, 0x41, element]
}

/// `V` et la révocation de la clé 3 validées, puis `X`, d'une clé honnête, sur une écriture
/// retirée `W` : rend le nœud avant sa validation, et `(W, X)`.
fn a_cut_parent_received_and_not_yet_committed(scratch: &Scratch) -> (Receiver, OpId, OpId) {
    let entity: EntityName = "/t1/c42/state/set-track/a".parse().expect("nom");
    let mut receiver = Receiver::new(scratch);
    let valid = receiver.take(2, entity.clone(), 10, &[], add(b'v'));
    let horizon = Hlc::from_raw((START << 16) + 50);
    let (revoked, payload) = mx_registry::revocation("t1", &key(3), horizon).expect("révocation");
    receiver.take(0xad, revoked, 60, &[], payload);
    receiver.0.commit().expect("validation");

    let cut_payload = add(b'w');
    let cut = Operation::new(
        entity.clone(),
        vec![valid],
        Hlc::from_raw((START << 16) + 100),
        key(3),
        Priority::Flash,
        cut_payload.clone(),
    )
    .expect("opération");
    let cut_id = open(seal(&cut, &signer(3)).expect("scellement"))
        .expect("ouverture")
        .id();
    let above = receiver.take(2, entity.clone(), 900, &[cut_id], add(b'x'));
    receiver.take(3, entity, 100, &[valid], cut_payload);
    (receiver, cut_id, above)
}

fn holds(journal: &RedbStore, id: &OpId) -> bool {
    journal.get(id).expect("lecture").is_some()
}

#[test]
fn a_node_cut_before_the_commit_keeps_neither_the_cut_write_nor_its_child() {
    let scratch = Scratch::new();
    let (receiver, cut, above) = a_cut_parent_received_and_not_yet_committed(&scratch);
    // Rien n'est à envoyer avant cette validation.
    assert_eq!(receiver.0.uncommitted(), Uncommitted::State);
    drop(receiver);

    let journal = scratch.journal();
    assert!(!holds(&journal, &cut) && !holds(&journal, &above));
}

#[test]
fn a_stored_cut_write_is_on_disk_with_its_child_and_never_published_after_a_restart() {
    let scratch = Scratch::new();
    let (mut receiver, cut, above) = a_cut_parent_received_and_not_yet_committed(&scratch);
    receiver.0.commit().expect("validation");
    drop(receiver);
    {
        let journal = scratch.journal();
        assert!(holds(&journal, &cut) && holds(&journal, &above));
    }

    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .registry(registry(&[1, 2, 3]))
        .store(scratch.journal())
        .build()
        .expect("nœud relancé");
    node.step(at(1_000)).expect("pas");

    // L'ensemble `{v, x}` : `w`, rangée au journal, n'y est pas.
    assert_eq!(
        host.published(),
        [(
            "/t1/c42/state/set-track/a".to_owned(),
            vec![0x82, 0x41, b'v', 0x41, b'x']
        )]
    );
}

/// L'hôte lit le nombre d'opérations et la taille du fichier sans arrêter le nœud.
#[test]
fn the_host_reads_the_journal_of_a_running_node() {
    let scratch = Scratch::new();
    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .store(scratch.journal())
        .build()
        .expect("nœud");
    node.step(at(0)).expect("pas");
    let before = node.store().len();

    host.push(write(
        "/t1/c42/state/track/a",
        Priority::Routine,
        &set(b'a'),
    ));
    node.step(at(100)).expect("pas");

    assert_eq!(node.store().len(), before + 1);
    let on_disk = std::fs::metadata(scratch.path()).expect("fichier").len();
    assert_eq!(node.store().file_size().expect("taille").0, on_disk);
}
