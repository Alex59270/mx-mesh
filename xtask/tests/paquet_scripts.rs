//! `paquet.sh`, `verifier-paquet.sh` et `verifier-glibc.sh`, lancés dans des arbres jetables.
//! Les archives refusées sont écrites ici octet par octet : `tar` ne fabrique pas partout un lien
//! ou un chemin sortant.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const TARGET: &str = "x86_64-unknown-linux-gnu";
const NAME: &str = "mx-node-9.8.7-x86_64-unknown-linux-gnu";
const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

const FAKE_OBJDUMP: &str = r#"#!/usr/bin/env sh
cat "$2"
"#;

struct Outcome {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn write(dir: &Path, path: &str, content: impl AsRef<[u8]>) {
    let path = dir.join(path);
    fs::create_dir_all(path.parent().expect("parent")).expect("répertoire");
    fs::write(path, content).expect("écriture");
}

/// Arbre qui contient les scripts, la version 9.8.7, un faux programme et de faux textes.
fn tree(name: &str) -> PathBuf {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("paquet-{name}"));
    if root.exists() {
        fs::remove_dir_all(&root).expect("nettoyage");
    }
    for script in ["paquet.sh", "verifier-paquet.sh", "verifier-glibc.sh"] {
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../scripts")
            .join(script);
        let text = fs::read_to_string(source).expect(script);
        write(&root, &format!("scripts/{script}"), text);
    }
    write(
        &root,
        "Cargo.toml",
        "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"9.8.7\"\n",
    );
    write(&root, "LICENSE", "licence du depot\n");
    write(&root, "tiers.txt", "licences des tiers\n");
    write(&root, "mx-node", "programme\n");
    write(&root, "bin/objdump", FAKE_OBJDUMP);
    root
}

fn bash(root: &Path, command: &str, args: &[&str]) -> Outcome {
    let output = Command::new("bash")
        .current_dir(root)
        // Sous Windows, un `PATH` donné fait chercher `bash` dans `PATH`, donc pas celui de WSL.
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("MX_COMMIT", COMMIT)
        .env("SOURCE_DATE_EPOCH", "1700000000")
        .arg("-c")
        .arg(command)
        .args(args)
        .output()
        .expect("lancement de bash");
    Outcome {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn succeed(root: &Path, command: &str) -> String {
    let outcome = bash(root, command, &[]);
    assert_eq!(outcome.code, Some(0), "{command} : {}", outcome.stderr);
    outcome.stdout
}

fn package(root: &Path, out: &str) -> String {
    succeed(
        root,
        &format!("sh scripts/paquet.sh mx-node {TARGET} tiers.txt {out}"),
    );
    format!("{out}/{NAME}.tar.gz")
}

fn verify(root: &Path, args: &[&str]) -> Outcome {
    bash(root, r#"sh scripts/verifier-paquet.sh "$0" "$@""#, args)
}

struct Entry {
    name: String,
    mode: u32,
    kind: u8,
    link: &'static str,
    data: Vec<u8>,
}

fn file(name: &str, mode: u32, data: &str) -> Entry {
    Entry {
        name: format!("{NAME}/{name}"),
        mode,
        kind: b'0',
        link: "",
        data: data.as_bytes().to_vec(),
    }
}

/// Les quatre fichiers d'un paquet conforme.
fn conforming() -> Vec<Entry> {
    vec![
        file("LICENSE", 0o644, "licence\n"),
        file("LICENCES-TIERS.txt", 0o644, "tiers\n"),
        file("LISEZMOI", 0o644, "notice\n"),
        file("mx-node", 0o755, "programme\n"),
    ]
}

fn header(entry: &Entry) -> [u8; 512] {
    let mut block = [0_u8; 512];
    let mut put = |at: usize, bytes: &[u8]| block[at..at + bytes.len()].copy_from_slice(bytes);
    put(0, entry.name.as_bytes());
    put(100, format!("{:07o}", entry.mode).as_bytes());
    put(108, b"0000000");
    put(116, b"0000000");
    put(124, format!("{:011o}", entry.data.len()).as_bytes());
    put(136, b"00000000000");
    put(148, b"        ");
    put(156, &[entry.kind]);
    put(157, entry.link.as_bytes());
    put(257, b"ustar\x0000");
    let sum: u32 = block.iter().map(|&byte| u32::from(byte)).sum();
    block[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    block
}

fn archive(root: &Path, entries: &[Entry]) -> String {
    let mut tar = Vec::new();
    for entry in entries {
        tar.extend_from_slice(&header(entry));
        tar.extend_from_slice(&entry.data);
        tar.resize(tar.len().next_multiple_of(512), 0);
    }
    tar.resize(tar.len() + 1024, 0);
    write(root, "essai.tar", tar);
    succeed(root, "gzip -n -f essai.tar");
    "essai.tar.gz".to_owned()
}

#[track_caller]
fn refused(root: &Path, entries: &[Entry], named: &str) {
    let path = archive(root, entries);
    let outcome = verify(root, &[&path]);
    assert_eq!(
        outcome.code,
        Some(1),
        "{} {}",
        outcome.stdout,
        outcome.stderr
    );
    assert!(
        outcome.stderr.contains(named),
        "{named} : {}",
        outcome.stderr
    );
}

#[test]
fn le_paquet_contient_exactement_les_quatre_fichiers_avec_leurs_modes() {
    let root = tree("contenu");
    let path = package(&root, "out");
    let listing = succeed(&root, &format!("tar -tvzf {path} --numeric-owner"));
    let entries: Vec<(&str, &str, &str)> = listing
        .lines()
        .map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            (words[0], words[1], words[words.len() - 1])
        })
        .collect();
    let named = |name: &str| format!("{NAME}/{name}");
    assert_eq!(
        entries,
        [
            ("-rw-r--r--", "0/0", named("LICENCES-TIERS.txt").as_str()),
            ("-rw-r--r--", "0/0", named("LICENSE").as_str()),
            ("-rw-r--r--", "0/0", named("LISEZMOI").as_str()),
            ("-rwxr-xr-x", "0/0", named("mx-node").as_str()),
        ]
    );
    let extract = |name: &str| succeed(&root, &format!("tar -xOzf {path} {NAME}/{name}"));
    assert_eq!(extract("mx-node"), "programme\n");
    assert_eq!(extract("LICENSE"), "licence du depot\n");
    assert_eq!(extract("LICENCES-TIERS.txt"), "licences des tiers\n");
    let readme = extract("LISEZMOI");
    for wanted in [
        "9.8.7",
        COMMIT,
        "version d'essai",
        &format!("https://github.com/Alex59270/mx-mesh/tree/{COMMIT}/crates/mx-node"),
    ] {
        assert!(readme.contains(wanted), "{wanted} : {readme}");
    }
    let outcome = verify(&root, &[&path]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
}

#[test]
fn un_commit_qui_n_est_pas_hexadecimal_est_dit_inconnu() {
    let root = tree("commit");
    succeed(
        &root,
        &format!("MX_COMMIT=pas-un-commit sh scripts/paquet.sh mx-node {TARGET} tiers.txt out"),
    );
    let readme = succeed(
        &root,
        &format!("tar -xOzf out/{NAME}.tar.gz {NAME}/LISEZMOI"),
    );
    assert!(readme.contains("Commit : inconnu"), "{readme}");
    assert!(!readme.contains("pas-un-commit"), "{readme}");
}

#[test]
fn deux_paquets_du_meme_programme_ont_la_meme_somme() {
    let root = tree("identiques");
    let first = package(&root, "un");
    // Dates et mode des sources changés : ni l'un ni l'autre ne doit passer dans le paquet.
    succeed(
        &root,
        "touch -d 2001-01-01 mx-node LICENSE tiers.txt && chmod 600 tiers.txt",
    );
    let second = package(&root, "deux");
    assert_eq!(
        fs::read(root.join(first)).expect("un"),
        fs::read(root.join(second)).expect("deux")
    );
}

#[test]
fn un_octet_change_fait_echouer_la_somme() {
    let root = tree("somme");
    let path = root.join(package(&root, "out"));
    succeed(&root, "cd out && sha256sum -c SHA256SUMS");
    let mut bytes = fs::read(&path).expect("paquet");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 1;
    fs::write(&path, bytes).expect("écriture");
    let outcome = bash(&root, "cd out && sha256sum -c SHA256SUMS", &[]);
    assert_eq!(outcome.code, Some(1), "{}", outcome.stdout);
}

#[test]
fn le_paquet_refuse_ses_arguments_manquants_ou_absents() {
    let root = tree("arguments");
    for (args, code) in [
        ("mx-node x86_64 tiers.txt", 2),
        ("absent x86_64 tiers.txt out", 1),
        ("mx-node x86_64 absent out", 1),
        ("mx-node ../ailleurs tiers.txt out", 2),
    ] {
        let outcome = bash(&root, &format!("sh scripts/paquet.sh {args}"), &[]);
        assert_eq!(outcome.code, Some(code), "{args} : {}", outcome.stderr);
    }
    assert!(!root.join("out").exists());
}

#[test]
fn l_archive_ecrite_par_ces_essais_est_acceptee() {
    let root = tree("conforme");
    let path = archive(&root, &conforming());
    let outcome = verify(&root, &[&path]);
    assert_eq!(outcome.code, Some(0), "{}", outcome.stderr);
}

#[test]
fn un_fichier_de_trop_manquant_ou_double_est_refuse() {
    let root = tree("liste");
    for extra in ["identity.key", "inconnu", "node.toml", "a.redb"] {
        let mut entries = conforming();
        entries.push(file(extra, 0o644, "x\n"));
        refused(&root, &entries, extra);
    }
    let mut missing = conforming();
    missing.remove(0);
    refused(&root, &missing, "LICENSE");
    let mut double = conforming();
    double.push(file("LISEZMOI", 0o644, "autre\n"));
    refused(&root, &double, "LISEZMOI");
}

#[test]
fn un_certificat_ou_une_cle_privee_est_refuse() {
    let root = tree("pem");
    for (index, header) in [
        (2, "-----BEGIN CERTIFICATE-----"),
        (2, "-----BEGIN PRIVATE KEY-----"),
        (3, "-----BEGIN EC PRIVATE KEY-----"),
        (1, "-----BEGIN ENCRYPTED PRIVATE KEY-----"),
    ] {
        let mut entries = conforming();
        entries[index].data = format!("avant\n{header}\nAAAA\n").into_bytes();
        let name = entries[index].name.clone();
        refused(&root, &entries, &name);
    }
}

#[test]
fn un_lien_est_refuse() {
    let root = tree("lien");
    for kind in *b"21" {
        let mut entries = conforming();
        entries[0].kind = kind;
        entries[0].link = "/etc/passwd";
        entries[0].data.clear();
        refused(&root, &entries, "LICENSE");
    }
}

#[test]
fn un_chemin_qui_sort_du_dossier_est_refuse() {
    let root = tree("sortie");
    for name in [
        format!("{NAME}/../dehors"),
        "../dehors".to_owned(),
        "/tmp/dehors".to_owned(),
    ] {
        let mut entries = conforming();
        entries.push(Entry {
            name,
            ..file("x", 0o644, "x\n")
        });
        refused(&root, &entries, "dehors");
    }
    let mut elsewhere = conforming();
    for entry in &mut elsewhere {
        entry.name = entry.name.replace(NAME, "..");
    }
    refused(&root, &elsewhere, "dossier");
    assert!(!root.join("dehors").exists());
}

#[test]
fn un_mode_inattendu_est_refuse() {
    let root = tree("mode");
    for (index, mode) in [(3, 0o644), (0, 0o755), (3, 0o4755)] {
        let mut entries = conforming();
        entries[index].mode = mode;
        let name = entries[index].name.clone();
        refused(&root, &entries, &name);
    }
}

#[test]
fn un_chemin_de_la_machine_de_compilation_dans_le_programme_est_refuse() {
    let root = tree("chemin");
    for path in ["/home/quelquun/x.rs", "/root/x.rs", "/Users/quelquun/x.rs"] {
        let mut entries = conforming();
        entries[3].data = format!("\0{path}\0").into_bytes();
        refused(&root, &entries, "machine de compilation");
    }
    let mut entries = conforming();
    entries[3].data = b"\0/sources/a/moi/x.rs\0".to_vec();
    let path = archive(&root, &entries);
    assert_eq!(verify(&root, &[&path]).code, Some(0));
    let outcome = verify(&root, &[&path, "/sources/a/moi"]);
    assert_eq!(outcome.code, Some(1), "{}", outcome.stdout);
    assert!(
        outcome.stderr.contains("/sources/a/moi"),
        "{}",
        outcome.stderr
    );
    // Le dossier personnel de qui contrôle est cherché sans être demandé.
    let home = bash(
        &root,
        r#"HOME=/sources/a sh scripts/verifier-paquet.sh "$0""#,
        &[&path],
    );
    assert_eq!(home.code, Some(1), "{}", home.stdout);
}

#[test]
fn un_fichier_qui_n_est_pas_une_archive_est_refuse() {
    let root = tree("illisible");
    write(&root, "faux.tar.gz", "pas une archive");
    let outcome = verify(&root, &["faux.tar.gz"]);
    assert_eq!(outcome.code, Some(1), "{}", outcome.stderr);
    assert_eq!(verify(&root, &["absent.tar.gz"]).code, Some(1));
}

fn glibc(root: &Path, symbols: &str) -> Outcome {
    write(root, "programme", symbols);
    bash(
        root,
        r#"chmod +x bin/*; PATH="$PWD/bin:$PATH"; export PATH; sh scripts/verifier-glibc.sh programme"#,
        &[],
    )
}

#[test]
fn le_plancher_de_glibc_est_2_35() {
    let root = tree("glibc");
    let line = |version: &str| format!("0 DF *UND* 0 (GLIBC_{version}) symbole\n");
    for below in ["2.2.5", "2.34", "2.35"] {
        let outcome = glibc(&root, &(line("2.17") + &line(below)));
        assert_eq!(outcome.code, Some(0), "{below} : {}", outcome.stderr);
    }
    for above in ["2.35.1", "2.36", "2.100", "3.0"] {
        let outcome = glibc(&root, &(line(above) + &line("2.17")));
        assert_eq!(outcome.code, Some(1), "{above} : {}", outcome.stdout);
        assert!(outcome.stderr.contains(above), "{}", outcome.stderr);
    }
    let none = glibc(&root, "aucun symbole\n");
    assert_eq!(none.code, Some(1), "{}", none.stdout);
}
