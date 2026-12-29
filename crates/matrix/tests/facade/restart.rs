//! Un nœud arrêté puis reconstruit sur le même journal sur disque.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use crate::node::builder;
use matrix::mx_core::{Hlc, Priority};
use matrix::mx_registry;
use matrix::{Action, EngineError, Node, Notice};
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
