//! Ports UDP pris sous la plage que le système distribue : entre le moment où un test rend un
//! port et celui où il est repris, une socket liée au port 0 ne peut pas le prendre. Chaque
//! processus verrouille sa plage jusqu'à sa fin : aucun autre essai ne peut l'y prendre non plus.

use std::fs::File;
use std::net::UdpSocket;
use std::ops::Range;
use std::sync::Mutex;

/// Ports d'une plage.
const PER_RANGE: u16 = 128;
/// Plages de [`PER_RANGE`] ports depuis 20 000, toutes sous 32 768.
const RANGES: u32 = 99;

/// La première plage que personne ne tient, en partant du rang `wanted`. Elle est à l'appelant
/// tant que le fichier rendu reste ouvert.
pub(crate) fn claim(wanted: u32) -> (File, Range<u16>) {
    (0..RANGES)
        .find_map(|step| {
            let rank = u16::try_from((wanted % RANGES + step) % RANGES).expect("sous 99");
            let path = std::env::temp_dir().join(format!("mx-node-ports-{rank}.lock"));
            // En écriture : Windows refuse de verrouiller un fichier ouvert en ajout seul.
            let file = File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)
                .ok()?;
            file.try_lock().ok()?;
            let first = 20_000 + rank * PER_RANGE;
            Some((file, first..first + PER_RANGE))
        })
        .expect("plage de ports libre")
}

/// Un port libre d'une plage de ce processus, qui ne le reçoit pas deux fois.
pub(crate) fn free_port() -> u16 {
    static HELD: Mutex<Vec<(File, Range<u16>)>> = Mutex::new(Vec::new());
    let mut held = HELD.lock().expect("plages");
    loop {
        let port = held.last_mut().and_then(|(_, ports)| {
            ports.find(|&port| UdpSocket::bind(("127.0.0.1", port)).is_ok())
        });
        if let Some(port) = port {
            return port;
        }
        held.push(claim(std::process::id()));
    }
}
