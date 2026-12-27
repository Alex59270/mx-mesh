//! Un nœud arrêté puis reconstruit sur le même journal sur disque.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::common::*;
use crate::node::builder;
use matrix::mx_core::{Hlc, Priority};
use matrix::mx_registry;
use matrix::{EngineError, Node, Notice};
use mx_store_redb::RedbStore;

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

    fn journal(&self) -> RedbStore {
        RedbStore::open(self.0.join("journal.redb"), "t1", key(1)).expect("journal")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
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

#[test]
fn a_revocation_received_before_a_restart_still_applies_after_it() {
    let scratch = Scratch::new();
    {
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

    let host = Host::default();
    let mut node = builder(1, &host, &Wire::alone(1))
        .store(scratch.journal())
        .build()
        .expect("nœud relancé");
    assert!(refuses_its_own_writes(&mut node, &host, 5_000));
    assert!(host.published().is_empty());
}
