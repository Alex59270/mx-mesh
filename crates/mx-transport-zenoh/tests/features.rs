//! Les features Zenoh résolues pour ce crate, telles que Cargo les compile.

use std::process::Command;

#[test]
fn zenoh_is_compiled_with_udp_tcp_and_quic_and_nothing_else() {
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
    assert_eq!(unexpected(&tree), Vec::<&str>::new(), "{tree}");
    for transport in ["transport_udp", "transport_tcp", "transport_quic"] {
        let wanted = format!("zenoh-transport feature \"{transport}\"");
        assert!(tree.contains(&wanted), "{transport} : {tree}");
    }
}

/// Les features de `zenoh-transport` que l'arbre nomme hors de la liste attendue.
fn unexpected(tree: &str) -> Vec<&str> {
    tree.lines()
        .filter_map(|line| line.split_once("zenoh-transport feature \""))
        .filter_map(|(_, rest)| rest.split_once('"'))
        .map(|(name, _)| name)
        .filter(|name| {
            ![
                "transport_quic",
                "transport_tcp",
                "transport_udp",
                "unstable",
            ]
            .contains(name)
        })
        .collect()
}

#[test]
fn any_other_zenoh_transport_feature_is_refused() {
    let tree = "\
├── zenoh-transport feature \"auth_pubkey\"
├── zenoh-transport feature \"auth_usrpwd\"
├── zenoh-transport feature \"shared-memory\"
├── zenoh-transport feature \"transport_multilink\"
├── zenoh-transport feature \"transport_quic\"
├── zenoh-transport feature \"transport_quic_datagram\"
├── zenoh-transport feature \"transport_tcp\"
├── zenoh-transport feature \"transport_tls\"
├── zenoh-transport feature \"transport_ws\"
├── zenoh-transport feature \"transport_udp\"
└── zenoh-transport feature \"unstable\"
";
    assert_eq!(
        unexpected(tree),
        [
            "auth_pubkey",
            "auth_usrpwd",
            "shared-memory",
            "transport_multilink",
            "transport_quic_datagram",
            "transport_tls",
            "transport_ws"
        ]
    );
}
