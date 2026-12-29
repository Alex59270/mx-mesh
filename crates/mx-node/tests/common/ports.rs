//! Ports UDP pris sous la plage que le système distribue : entre le moment où un test rend un
//! port et celui où il est repris, une socket liée au port 0 ne peut pas le prendre.

use std::net::UdpSocket;
use std::sync::atomic::{AtomicU16, Ordering};

/// Ports réservés à un processus, plus que ce qu'un binaire de tests en demande.
const PER_PROCESS: u16 = 64;
/// Plages de [`PER_PROCESS`] ports depuis 20 000, toutes sous 32 768.
const SLOTS: u32 = 190;

/// Un port libre pris dans la plage de ce processus, qui ne le reçoit pas deux fois.
pub(crate) fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(0);
    let slot = u16::try_from(std::process::id() % SLOTS).expect("sous 190");
    let first = 20_000 + slot * PER_PROCESS;
    std::iter::from_fn(|| Some(first + NEXT.fetch_add(1, Ordering::Relaxed)))
        .find(|&port| UdpSocket::bind(("127.0.0.1", port)).is_ok())
        .expect("port")
}
