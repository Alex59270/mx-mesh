//! Les features Zenoh résolues pour ce crate, telles que Cargo les compile.

use std::process::Command;

#[test]
fn only_the_udp_transport_is_compiled_and_no_multilink() {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "--locked", "-p", env!("CARGO_PKG_NAME")])
        .args(["-e", "features", "-i", "zenoh-transport"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let tree = String::from_utf8(output.stdout).expect("UTF-8");
    let transports: std::collections::BTreeSet<&str> = tree
        .lines()
        .filter_map(|line| line.split_once("zenoh-transport feature \"transport_"))
        .filter_map(|(_, rest)| rest.split_once('"'))
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        transports.into_iter().collect::<Vec<_>>(),
        ["udp"],
        "{tree}"
    );
}
