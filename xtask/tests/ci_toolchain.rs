//! Une seule version de `rustc` pour le dépôt et la CI : la taille Flash en dépend.

use std::fs;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

fn channel() -> String {
    let text = fs::read_to_string(repository().join("rust-toolchain.toml")).expect("toolchain");
    text.lines()
        .find_map(|line| line.strip_prefix("channel = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("channel")
        .to_owned()
}

/// Lignes d'un workflow qui choisissent une autre version que `channel`.
fn divergences(workflow: &str, channel: &str) -> Vec<String> {
    workflow
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter(|line| {
            let action = line
                .trim_start_matches("- ")
                .strip_prefix("uses:")
                .filter(|used| used.contains("toolchain"));
            if let Some(used) = action {
                return used.trim() != format!("dtolnay/rust-toolchain@{channel}");
            }
            [
                "toolchain:",
                "toolchain install",
                "rustup default",
                "rustup override",
                "rustup update",
                "RUSTUP_TOOLCHAIN",
                "cargo +",
                "rustc +",
                "image: rust",
                "container: rust",
            ]
            .iter()
            .any(|forbidden| line.contains(forbidden))
        })
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_channel_is_an_exact_version() {
    let channel = channel();
    let parts: Vec<&str> = channel.split('.').collect();
    assert_eq!(parts.len(), 3, "{channel}");
    assert!(parts.iter().all(|p| p.parse::<u32>().is_ok()), "{channel}");
}

#[test]
fn every_workflow_installs_the_channel_and_nothing_else() {
    let directory = repository().join(".github/workflows");
    let channel = channel();
    let mut read = 0;
    for entry in fs::read_dir(&directory).expect("workflows") {
        let path = entry.expect("entrée").path();
        let text = fs::read_to_string(&path).expect("workflow");
        assert_eq!(
            divergences(&text, &channel),
            Vec::<String>::new(),
            "{}",
            path.display()
        );
        read += 1;
    }
    assert!(read >= 3, "{read} workflows lus");
}

#[test]
fn a_later_job_with_another_version_is_reported() {
    for line in [
        "      - uses: dtolnay/rust-toolchain@stable",
        "      - uses: dtolnay/rust-toolchain@1.100.0",
        "      - uses: dtolnay/rust-toolchain@master",
        "        uses: actions-rs/toolchain@v1",
        "          toolchain: nightly",
        "      - run: rustup toolchain install stable",
        "      - run: rustup default stable",
        "      - run: cargo +stable build",
        "          RUSTUP_TOOLCHAIN: stable",
        "    container: rust:latest",
    ] {
        assert_eq!(divergences(line, "1.101.0"), [line.trim()], "{line}");
    }
    let accepted = "      - uses: dtolnay/rust-toolchain@1.101.0\n# toolchain: nightly";
    assert_eq!(divergences(accepted, "1.101.0"), Vec::<String>::new());
}

fn toolchain_files(directory: &Path, found: &mut Vec<String>) {
    for entry in fs::read_dir(directory).expect("répertoire").flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "target" && name != ".git" {
                toolchain_files(&path, found);
            }
        } else if name == "rust-toolchain" || name == "rust-toolchain.toml" {
            found.push(path.display().to_string());
        }
    }
}

#[test]
fn no_out_of_workspace_manifest_overrides_the_root_toolchain() {
    let mut found = Vec::new();
    toolchain_files(&repository(), &mut found);
    assert_eq!(found.len(), 1, "{found:?}");
}
