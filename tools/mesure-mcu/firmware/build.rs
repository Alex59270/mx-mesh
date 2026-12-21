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
