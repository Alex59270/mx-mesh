use std::env;
use std::fs;
use std::path::PathBuf;

const DEFAULT_HEAP_BYTES: usize = 224 * 1024;

fn main() {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR"));
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));

    let memory_x = manifest_dir.join("memory.x");
    fs::copy(&memory_x, out_dir.join("memory.x")).expect("copie memory.x");
    println!("cargo:rustc-link-search={}", out_dir.display());
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rerun-if-changed={}", memory_x.display());

    reglages_de_taille();

    println!("cargo:rerun-if-env-changed=MX_CORPUS_PATH");
    println!("cargo:rerun-if-env-changed=MX_HEAP_BYTES");

    let corpus_dst = out_dir.join("corpus.bin");
    if let Some(corpus_path) = env::var_os("MX_CORPUS_PATH") {
        let path = PathBuf::from(&corpus_path);
        println!("cargo:rerun-if-changed={}", path.display());
        fs::copy(&path, &corpus_dst).expect("copie du corpus pré-signé");
    } else {
        fs::write(&corpus_dst, []).expect("écriture corpus vide");
    }

    let heap_bytes: usize = env::var("MX_HEAP_BYTES")
        .ok()
        .and_then(|raw| raw.parse().ok())
        .unwrap_or(DEFAULT_HEAP_BYTES);

    let config_rs = format!("pub(crate) const HEAP_BYTES: usize = {heap_bytes};\n");
    fs::write(out_dir.join("build_config.rs"), config_rs).expect("écriture build_config.rs");
}

/// Pose la fusion des fonctions identiques et refuse une construction sans `sha2` compact.
/// `MX_SANS` ("sha2", "icf" ou "sha2,icf") retire un réglage pour mesurer la ligne de base.
fn reglages_de_taille() {
    println!("cargo:rerun-if-env-changed=MX_SANS");
    let sans = env::var("MX_SANS").unwrap_or_default();
    let (mut sha2_compact, mut icf) = (true, true);
    for reglage in sans.split(',').filter(|r| !r.is_empty()) {
        match reglage {
            "sha2" => sha2_compact = false,
            "icf" => icf = false,
            autre => panic!("MX_SANS : réglage inconnu « {autre} »"),
        }
    }

    // `--cfg` doit atteindre la dépendance `sha2` : ce script ne peut que le vérifier.
    let pose = env::var("CARGO_CFG_SHA2_BACKEND_SOFT").is_ok_and(|v| v == "compact");
    assert!(
        pose == sha2_compact,
        "sha2 compact attendu={sha2_compact}, posé={pose}. Attendu : construire depuis \
         tools/mesure-mcu/firmware sans RUSTFLAGS (qui remplace celles de .cargo/config.toml), \
         ou ajouter --cfg sha2_backend_soft=\"compact\" à RUSTFLAGS. Non attendu (MX_SANS) : \
         RUSTFLAGS=\"\"."
    );

    if icf {
        println!("cargo:rustc-link-arg=--icf=all");
    }
}
