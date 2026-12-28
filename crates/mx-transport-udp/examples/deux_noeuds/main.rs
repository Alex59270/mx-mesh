//! Deux nœuds dans deux terminaux : `deux_noeuds a` et `deux_noeuds b`, avec en option l'adresse
//! locale puis l'adresse distante.

mod node;

use std::net::{SocketAddr, UdpSocket};
use std::thread;
use std::time::{Duration, Instant};

use node::{AppResult, Node, Role};

const USAGE: &str = "usage : deux_noeuds <a|b> [<adresse locale> <adresse distante>]";

fn main() -> AppResult<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (nom, adresses) = args.split_first().ok_or(USAGE)?;
    let (role, local, distant) = match nom.as_str() {
        "a" => (Role::A, "127.0.0.1:47001", "127.0.0.1:47002"),
        "b" => (Role::B, "127.0.0.1:47002", "127.0.0.1:47001"),
        _ => return Err(USAGE.into()),
    };
    let (local, distant) = match adresses {
        [] => (local, distant),
        [local, distant] => (local.as_str(), distant.as_str()),
        _ => return Err(USAGE.into()),
    };
    let distant: SocketAddr = distant.parse()?;
    let mut node = Node::open(role, UdpSocket::bind(local)?, distant)?;
    println!("nœud {nom} sur {local}, voisin {distant} ; Ctrl+C pour arrêter");

    let entity = format!("/t1/c42/obs/track/{nom}");
    let mut written = Instant::now();
    let mut count = 0_u64;
    loop {
        if written.elapsed() >= Duration::from_secs(2) {
            written = Instant::now();
            count = count.saturating_add(1);
            node.write(&entity, format!("{nom} {count}").as_bytes())?;
        }
        for update in node.step()? {
            println!(
                "publié {} = {}",
                update.entity.as_str(),
                String::from_utf8_lossy(&update.value)
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}
