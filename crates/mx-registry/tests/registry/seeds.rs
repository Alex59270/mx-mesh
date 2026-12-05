//! Les graines de `fuzz/seeds/registry_content` doivent atteindre la branche « admis » de la
//! cible de fuzz, sinon l'aller-retour et le merge qu'elle contrôle restent inexplorés.

use std::path::Path;

use super::support::Draft;
use super::support::{enrolment, registry, ADMIN_A, NODE};

#[test]
fn some_fuzz_seeds_are_admitted_and_some_are_refused() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fuzz/seeds/registry_content");
    let (mut admitted, mut refused) = (0, 0);
    for entry in std::fs::read_dir(dir).expect("dossier de graines") {
        let payload = std::fs::read(entry.expect("entrée").path()).expect("graine");
        let op = Draft {
            payload,
            ..enrolment(NODE)
        }
        .signed_by(ADMIN_A);
        match registry().admit(&op) {
            Ok(()) => admitted += 1,
            Err(_) => refused += 1,
        }
    }
    assert!(admitted >= 3, "{admitted} graines admises");
    assert!(refused >= 3, "{refused} graines refusées");
}
