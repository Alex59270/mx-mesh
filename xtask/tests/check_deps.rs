//! `check-deps` jugé sur son code de sortie, contre le vrai workspace et contre des
//! workspaces d'essai qui violent chacun une règle (D-035).

use std::process::{Command, Output};

/// Lance `xtask check-deps` avec les arguments donnés.
fn check_deps(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_xtask"))
        .arg("check-deps")
        .args(args)
        .output()
        .expect("lancement de xtask")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn current_workspace_passes() {
    let output = check_deps(&[]);
    assert!(output.status.success(), "{}", stderr(&output));
}
