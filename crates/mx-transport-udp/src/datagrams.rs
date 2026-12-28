//! Ce que le lien attend d'une socket, et le double qui la remplace dans les tests.

use std::collections::VecDeque;
use std::io;
use std::net::{SocketAddr, UdpSocket};

/// Envoi et réception de datagrammes sans jamais bloquer : une réception sans rien à lire échoue
/// avec [`io::ErrorKind::WouldBlock`].
pub trait Datagrams {
    /// # Errors
    /// L'erreur du système, ou celle que le double simule.
    fn send_to(&mut self, datagram: &[u8], to: SocketAddr) -> io::Result<()>;

    /// Écrit le datagramme au début de `buffer` et rend sa longueur et sa source.
    ///
    /// # Errors
    /// L'erreur du système, ou celle que le double simule.
    fn receive(&mut self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)>;
}

impl Datagrams for UdpSocket {
    fn send_to(&mut self, datagram: &[u8], to: SocketAddr) -> io::Result<()> {
        UdpSocket::send_to(self, datagram, to).map(|_| ())
    }

    fn receive(&mut self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        self.recv_from(buffer)
    }
}

/// Double synchrone sans socket : le test retire les datagrammes émis et livre ceux qu'il veut,
/// dans l'ordre qu'il veut.
#[derive(Debug, Default)]
pub struct MemSocket {
    sent: Vec<(SocketAddr, Vec<u8>)>,
    incoming: VecDeque<io::Result<(SocketAddr, Vec<u8>)>>,
    send_failures: VecDeque<io::ErrorKind>,
}

impl MemSocket {
    /// Rend, dans l'ordre d'émission, les datagrammes émis depuis le dernier appel, avec leur
    /// destination.
    pub fn take_sent(&mut self) -> Vec<(SocketAddr, Vec<u8>)> {
        std::mem::take(&mut self.sent)
    }

    pub fn deliver(&mut self, from: SocketAddr, datagram: &[u8]) {
        self.incoming.push_back(Ok((from, datagram.to_vec())));
    }

    /// La réception qui suit ce qui est déjà en file échoue avec `kind`.
    pub fn fail_receive(&mut self, kind: io::ErrorKind) {
        self.incoming.push_back(Err(kind.into()));
    }

    /// Le prochain envoi sans échec prévu échoue avec `kind` ; son datagramme n'est pas retenu.
    pub fn fail_send(&mut self, kind: io::ErrorKind) {
        self.send_failures.push_back(kind);
    }
}

impl Datagrams for MemSocket {
    fn send_to(&mut self, datagram: &[u8], to: SocketAddr) -> io::Result<()> {
        if let Some(kind) = self.send_failures.pop_front() {
            return Err(kind.into());
        }
        self.sent.push((to, datagram.to_vec()));
        Ok(())
    }

    /// Comme une socket Linux, tronque un datagramme plus long que `buffer`.
    fn receive(&mut self, buffer: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let (from, datagram) = self
            .incoming
            .pop_front()
            .unwrap_or_else(|| Err(io::ErrorKind::WouldBlock.into()))?;
        let len = datagram.len().min(buffer.len());
        for (slot, byte) in buffer.iter_mut().zip(&datagram) {
            *slot = *byte;
        }
        Ok((len, from))
    }
}
