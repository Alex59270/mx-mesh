//! `xtask claim` jugé par le binaire : validation des arguments CLI.

use std::process::Command;

#[test]
fn claim_rejects_missing_zero_non_numeric_or_extra_arguments() {
    for args in [
        &["claim"][..],
        &["claim", "0"],
        &["claim", "-1"],
        &["claim", "#146"],
        &["claim", "abc"],
        &["claim", "146", "extra"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(args)
            .output()
            .expect("lancement de xtask");
        assert_eq!(output.status.code(), Some(2), "args {args:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("claim <n>"),
            "usage attendu pour {args:?}, reçu : {stderr}"
        );
    }
}
