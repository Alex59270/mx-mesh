//! Garde-fous sur le texte des sources du workspace, pour ce que le compilateur ne voit pas :
//! noms disparus et documentation du contrat figé.

use std::fs;
use std::path::{Path, PathBuf};

fn crates_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("dossier crates/")
        .to_path_buf()
}

/// Tous les fichiers `.rs` sous `dir`, sauf celui-ci.
fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("dossier lisible") {
        let path = entry.expect("entrée lisible").path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with("vocabulary.rs") {
            out.push(path);
        }
    }
}

fn files_containing(needle: &str) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    rust_sources(&crates_dir(), &mut sources);
    assert!(!sources.is_empty());
    sources.retain(|p| {
        fs::read_to_string(p)
            .expect("source UTF-8")
            .contains(needle)
    });
    sources
}

#[test]
fn removed_names_are_gone() {
    for needle in [
        "SignedOp",
        "fn node_id",
        ".node_id()",
        "parents_by_prefix",
        "fn scan_keys",
        "mx_dag::entity_ops",
    ] {
        assert_eq!(files_containing(needle), Vec::<PathBuf>::new(), "{needle}");
    }
}

#[test]
fn payload_is_not_described_as_deterministic_cbor() {
    assert_eq!(files_containing("CBOR déterministe"), Vec::<PathBuf>::new());
}

#[test]
fn access_policy_is_documented_as_a_write_only_port() {
    let sources = files_containing("pub trait AccessPolicy");
    assert_eq!(sources.len(), 1);
    let text = fs::read_to_string(&sources[0]).expect("source UTF-8");
    for needle in [
        "pub trait AccessPolicy",
        "fn can_write",
        "écriture seule",
        "garde",
        "relais",
        "AllowAll",
        "StaticAccessPolicy",
    ] {
        assert!(text.contains(needle), "{needle}");
    }
}
