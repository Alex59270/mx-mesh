//! Une configuration désignée par un chemin relatif, puis un changement de dossier courant. Seul
//! test de ce binaire : le dossier courant est celui du processus.

#[expect(dead_code, reason = "ce binaire ne prend qu'une partie des aides")]
mod common;

use std::io;
use std::net::UdpSocket;

use common::{empty_dir, trial};
use mx_node::Config;

#[test]
fn relative_paths_are_resolved_once_when_the_configuration_is_read() {
    let dir = trial().join("a");
    let elsewhere = empty_dir();
    std::env::set_current_dir(&dir).expect("dossier");
    let config = Config::from_file("node.toml").expect("configuration");
    std::env::set_current_dir(&elsewhere).expect("dossier");
    let socket = UdpSocket::bind("127.0.0.1:0").expect("socket");
    let link = config.open_link_on(socket, &mut io::sink()).expect("lien");
    config.open_journal(&link).expect("journal");
    for name in ["link.epoch", "journal.redb"] {
        assert!(dir.join(name).exists(), "{name}");
        assert!(!elsewhere.join(name).exists(), "{name}");
    }
}
