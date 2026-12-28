//! Relais locaux réglables : UDP (datagrammes, pertes au choix) et TCP (comptage, blocage).

#![allow(
    dead_code,
    reason = "chaque binaire de test n'emploie qu'une partie de ce module"
)]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

/// Les relais s'arrêtent seuls après ce délai.
const LIFE: Duration = Duration::from_secs(120);
const PAUSE: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// Du bout qui joint vers celui qui écoute.
    Up,
    Down,
}

/// Relais UDP : rend l'adresse à joindre à la place de `target`. Un datagramme passe si `keep`
/// le dit.
pub(crate) fn udp(
    target: SocketAddr,
    mut keep: impl FnMut(Way, &[u8]) -> bool + Send + 'static,
) -> SocketAddr {
    let front = UdpSocket::bind("127.0.0.1:0").expect("port");
    let back = UdpSocket::bind("127.0.0.1:0").expect("port");
    back.connect(target).expect("cible");
    for socket in [&front, &back] {
        socket.set_read_timeout(Some(PAUSE)).expect("délai");
    }
    let address = front.local_addr().expect("adresse");
    thread::spawn(move || {
        let mut buffer = vec![0; 65_535];
        let mut dialer = None;
        let start = Instant::now();
        while start.elapsed() < LIFE {
            if let Ok((len, source)) = front.recv_from(&mut buffer) {
                dialer = Some(source);
                if keep(Way::Up, &buffer[..len]) {
                    // Cible pas encore là : le datagramme se perd, comme sur le réseau.
                    let _ = back.send(&buffer[..len]);
                }
            }
            if let (Ok(len), Some(dialer)) = (back.recv(&mut buffer), dialer) {
                if keep(Way::Down, &buffer[..len]) {
                    let _ = front.send_to(&buffer[..len], dialer);
                }
            }
        }
    });
    address
}

/// Octets passés du bout qui joint vers celui qui écoute, et blocage de ce sens.
#[derive(Debug, Default)]
pub(crate) struct Flow {
    pub(crate) up: AtomicU64,
    /// Le relais ne lit plus ce sens : les tampons de l'émetteur se remplissent.
    pub(crate) stalled: AtomicBool,
}

/// Relais TCP : rend l'adresse à joindre à la place de `target`.
pub(crate) fn tcp(target: SocketAddr) -> (SocketAddr, Arc<Flow>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("port");
    listener.set_nonblocking(true).expect("réglage");
    let address = listener.local_addr().expect("adresse");
    let flow = Arc::new(Flow::default());
    let shared = Arc::clone(&flow);
    thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < LIFE {
            let Ok((front, _)) = listener.accept() else {
                thread::sleep(PAUSE);
                continue;
            };
            let Ok(back) = TcpStream::connect(target) else {
                continue;
            };
            front.set_nonblocking(false).expect("réglage");
            let (Ok(front_again), Ok(back_again)) = (front.try_clone(), back.try_clone()) else {
                continue;
            };
            let up = Arc::clone(&shared);
            thread::spawn(move || copy(front, back, Some(&up), start));
            thread::spawn(move || copy(back_again, front_again, None, start));
        }
    });
    (address, flow)
}

fn copy(mut from: TcpStream, mut to: TcpStream, flow: Option<&Flow>, start: Instant) {
    from.set_read_timeout(Some(PAUSE)).expect("délai");
    let mut buffer = vec![0; 65_536];
    while start.elapsed() < LIFE {
        if flow.is_some_and(|flow| flow.stalled.load(Ordering::Relaxed)) {
            thread::sleep(PAUSE);
            continue;
        }
        match from.read(&mut buffer) {
            Ok(0) => break,
            Ok(len) => {
                // Compté avant d'être transmis : le destinataire ne devance pas le compte.
                if let Some(flow) = flow {
                    flow.up.fetch_add(len as u64, Ordering::SeqCst);
                }
                if to.write_all(&buffer[..len]).is_err() {
                    break;
                }
            }
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    let _ = to.shutdown(std::net::Shutdown::Write);
}
