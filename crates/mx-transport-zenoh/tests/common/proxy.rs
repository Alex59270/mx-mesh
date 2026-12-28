//! Relais UDP local : note chaque datagramme qui le traverse.

use std::net::{SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Datagrammes partis du bout qui joint vers celui qui écoute.
pub(crate) type Seen = Arc<Mutex<Vec<Vec<u8>>>>;

/// Rend l'adresse à joindre à la place de `target`. Le premier datagramme de `target` qui porte
/// `lost` se perd. Le relais s'arrête seul après deux minutes.
pub(crate) fn proxy(target: SocketAddr, lost: Option<&'static [u8]>) -> (SocketAddr, Seen) {
    let front = UdpSocket::bind("127.0.0.1:0").expect("port");
    let back = UdpSocket::bind("127.0.0.1:0").expect("port");
    back.connect(target).expect("cible");
    for socket in [&front, &back] {
        socket
            .set_read_timeout(Some(Duration::from_millis(10)))
            .expect("délai");
    }
    let address = front.local_addr().expect("adresse");
    let seen = Seen::default();
    let record = Arc::clone(&seen);
    thread::spawn(move || {
        let mut buffer = vec![0; 65_535];
        let mut dialer = None;
        let mut lost = lost;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(120) {
            if let Ok((len, source)) = front.recv_from(&mut buffer) {
                dialer = Some(source);
                let datagram = buffer[..len].to_vec();
                // Cible pas encore là : le datagramme se perd, comme sur le réseau.
                let _ = back.send(&datagram);
                record.lock().expect("journal").push(datagram);
            }
            if let (Ok(len), Some(dialer)) = (back.recv(&mut buffer), dialer) {
                let datagram = &buffer[..len];
                if lost.is_some_and(|key| datagram.windows(key.len()).any(|w| w == key)) {
                    lost = None;
                } else {
                    let _ = front.send_to(datagram, dialer);
                }
            }
        }
    });
    (address, seen)
}
