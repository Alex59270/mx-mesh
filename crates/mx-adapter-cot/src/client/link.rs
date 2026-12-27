//! La session TLS sur une socket dont les lectures et les écritures expirent.

use std::io::{self, Read, Write};
use std::time::Duration;

use rustls::{CertificateError, ClientConnection};

use super::ClientFailure;

/// Durée totale d'une négociation TLS.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Horloge monotone, depuis une origine quelconque.
pub(super) trait Timer {
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration);
}

/// Négocie, en [`HANDSHAKE`] au plus au total et tant que `stopped` rend faux, à un délai de
/// socket près.
pub(super) fn negotiate<S: Read + Write>(
    tls: &mut ClientConnection,
    socket: &mut S,
    timer: &impl Timer,
    stopped: impl Fn() -> bool,
) -> Result<(), ClientFailure> {
    let deadline = timer.now().saturating_add(HANDSHAKE);
    while tls.is_handshaking() {
        if stopped() {
            return Err(ClientFailure::Io(io::ErrorKind::Interrupted));
        }
        if timer.now() >= deadline {
            return Err(ClientFailure::HandshakeTimeout);
        }
        match advance(tls, socket) {
            Err(error) if !is_pause(&error) => return Err(failure(&error)),
            _ => {}
        }
    }
    Ok(())
}

/// Un pas de négociation : écrit ce qui attend, puis lit une fois et traite ce qui est arrivé.
/// Rend la main à chaque lecture : un serveur qui envoie au compte-gouttes ne retient pas
/// l'appelant.
fn advance<S: Read + Write>(tls: &mut ClientConnection, socket: &mut S) -> io::Result<()> {
    flush(tls, socket)?;
    if tls.read_tls(socket)? == 0 && tls.is_handshaking() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    if let Err(error) = tls.process_new_packets() {
        // L'alerte dit au serveur pourquoi ; qu'elle parte ou non ne change rien ici.
        let _ = flush(tls, socket);
        return Err(io::Error::new(io::ErrorKind::InvalidData, error));
    }
    flush(tls, socket)
}

fn flush<S: Read + Write>(tls: &mut ClientConnection, socket: &mut S) -> io::Result<()> {
    while tls.wants_write() {
        // Une socket qui n'accepte rien ferait tourner la boucle sans fin.
        if tls.write_tls(socket)? == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
    }
    Ok(())
}

/// Vrai si la socket n'a rien pour l'instant.
pub(super) fn is_pause(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted
    )
}

/// La fin de session que dit `error`. Rien de ce que le serveur a présenté n'est gardé.
pub(super) fn failure(error: &io::Error) -> ClientFailure {
    let tls = error
        .get_ref()
        .and_then(|source| source.downcast_ref::<rustls::Error>());
    match tls {
        Some(rustls::Error::InvalidCertificate(certificate)) => match certificate {
            CertificateError::UnknownIssuer => ClientFailure::UnknownAuthority,
            CertificateError::Expired | CertificateError::ExpiredContext { .. } => {
                ClientFailure::Expired
            }
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
                ClientFailure::WrongName
            }
            _ => ClientFailure::BadCertificate,
        },
        Some(rustls::Error::AlertReceived(_)) => ClientFailure::ServerAlert,
        Some(_) => ClientFailure::Tls,
        None if error.kind() == io::ErrorKind::UnexpectedEof => ClientFailure::Closed,
        None => ClientFailure::Io(error.kind()),
    }
}

/// Lit le clair d'une session négociée. `Ok(0)` : le serveur l'a close.
#[derive(Debug)]
pub(super) struct TlsLink<S: Read + Write> {
    pub(super) tls: ClientConnection,
    pub(super) socket: S,
    /// La dernière écriture a expiré : la suivante attend une pause de lecture.
    stalled: bool,
}

impl<S: Read + Write> TlsLink<S> {
    /// `tls` a fini de négocier sur `socket`.
    pub(super) fn new(tls: ClientConnection, socket: S) -> Self {
        Self {
            tls,
            socket,
            stalled: false,
        }
    }

    /// Lit une fois la socket, traite ce qui est arrivé, puis écrit ce qui attend. La lecture
    /// passe devant : un serveur qui ne lit plus n'empêche pas de le lire et, une fois une
    /// écriture expirée, ne coûte plus un délai d'écriture qu'à chaque pause de lecture.
    fn exchange(&mut self) -> io::Result<()> {
        match self.tls.read_tls(&mut self.socket) {
            Err(error) if is_pause(&error) => {
                self.send()?;
                return Err(error);
            }
            read => read?,
        };
        if let Err(error) = self.tls.process_new_packets() {
            // L'alerte dit au serveur pourquoi ; qu'elle parte ou non ne change rien ici.
            let _ = flush(&mut self.tls, &mut self.socket);
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        if !self.stalled {
            self.send()?;
        }
        Ok(())
    }

    /// Écrit ce qui attend. Une écriture qui expire n'est pas une erreur : le reste est gardé.
    fn send(&mut self) -> io::Result<()> {
        self.stalled = match flush(&mut self.tls, &mut self.socket) {
            Err(error) if is_pause(&error) => true,
            sent => {
                sent?;
                false
            }
        };
        Ok(())
    }
}

/// Dit au serveur que la fin est voulue. Une seule écriture, bornée par le délai de la socket :
/// l'arrêt ne l'attend pas davantage, et `close_notify` peut ne pas partir.
impl<S: Read + Write> Drop for TlsLink<S> {
    fn drop(&mut self) {
        self.tls.send_close_notify();
        let _ = self.tls.write_tls(&mut self.socket);
    }
}

impl<S: Read + Write> Read for TlsLink<S> {
    /// Au plus une lecture de la socket : [`io::ErrorKind::WouldBlock`] si elle ne complète
    /// aucun enregistrement, dont le début reste gardé.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.tls.reader().read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            read => return read,
        }
        self.exchange()?;
        self.tls.reader().read(buffer)
    }
}

#[cfg(test)]
mod tests;
