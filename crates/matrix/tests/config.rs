//! `NodeConfig` : ce que le fichier TOML accepte et refuse.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

use matrix::{ConfigError, NodeConfig};

fn parse(text: &str) -> Result<NodeConfig, ConfigError> {
    static FILES: AtomicUsize = AtomicUsize::new(0);
    let file = FILES.fetch_add(1, Ordering::Relaxed);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("config-{}-{file}.toml", std::process::id()));
    std::fs::write(&path, text).expect("écriture");
    NodeConfig::from_file(&path)
}

#[test]
fn an_empty_file_and_every_wired_key_are_accepted() {
    assert_eq!(parse(""), Ok(NodeConfig::default()));
    let full = parse("[node]\nidentity = \"/k\"\n[transport]\nframe_bytes = 300\n")
        .expect("toutes les clés branchées");
    assert_ne!(full, NodeConfig::default());
}

#[test]
fn an_unknown_key_or_table_is_an_error() {
    for text in [
        "[node]\ntheatre = \"t1\"\n",
        "[node]\nmax_clock_drift_ms = 1\n",
        "[transport]\nrate_bps = 1200\n",
        "[store]\nbackend = \"memory\"\n",
        "surprise = 1\n",
    ] {
        assert!(matches!(parse(text), Err(ConfigError::Toml(_))), "{text}");
    }
}

#[test]
fn frame_bytes_must_lie_between_200_and_65535() {
    let frame = |value: u64| parse(&format!("[transport]\nframe_bytes = {value}\n"));
    assert!(frame(200).is_ok());
    assert!(frame(65_535).is_ok());
    for value in [199, 65_536] {
        assert_eq!(
            frame(value),
            Err(ConfigError::FrameBytesOutOfBounds(matrix::FrameBudget(
                usize::try_from(value).expect("petit entier")
            )))
        );
    }
}

#[test]
fn a_missing_file_is_reported() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("absent.toml");
    assert_eq!(
        NodeConfig::from_file(&path),
        Err(ConfigError::Read {
            path,
            kind: std::io::ErrorKind::NotFound
        })
    );
}
