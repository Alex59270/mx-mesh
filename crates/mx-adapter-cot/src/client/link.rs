//! La session TLS sur une socket dont les lectures et les écritures expirent.

use std::io::{self, Read, Write};
use std::time::{Duration, SystemTime};

use mx_core::UnixMillis;
use rustls::{CertificateError, ClientConnection};

use super::presentation::wall_millis;
use super::ClientFailure;

/// Attente d'une lecture quand quelque chose peut être écrit.
const BRIEF: Duration = Duration::from_millis(1);

/// Attente d'une lecture au repos quand le client publie : la cadence visée pour le pas du nœud,
/// au lieu de laisser un objet publié patienter jusqu'à [`super::WAKE`].
const PUBLISH_WAIT: Duration = Duration::from_millis(20);

/// Une écriture qui n'a pas tout pris est retentée après ce délai, sans pause de lecture.
const RETRY: Duration = Duration::from_secs(1);

/// Durée totale d'une négociation TLS.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// Horloge monotone, depuis une origine quelconque.
pub(super) trait Timer {
    fn now(&self) -> Duration;
    fn sleep(&self, duration: Duration);
    /// L'heure murale, contre laquelle `stale` et `time` sont jugés.
    fn wall(&self) -> UnixMillis {
        wall_millis(SystemTime::now())
    }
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

/// Ce que le fil du client fait d'une liaison, en plus de la lire.
pub(super) trait Link: Read {
    /// L'heure monotone, à donner avant chaque lecture.
    fn at(&mut self, _now: Duration) {}

    /// Plus rien n'attend d'être écrit.
    fn is_idle(&self) -> bool {
        true
    }

    /// Met `event` dans ce qui attend : la lecture le fait partir. À n'appeler que si la liaison
    /// est [`Link::is_idle`].
    fn queue(&mut self, _event: &[u8]) -> io::Result<()> {
        Ok(())
    }
}

/// Une socket dont les lectures expirent.
pub(super) trait Socket: Read + Write {
    /// Borne l'attente des prochaines lectures.
    fn wait_at_most(&mut self, _wait: Duration) {}
}

impl Socket for std::net::TcpStream {
    fn wait_at_most(&mut self, wait: Duration) {
        // Sans effet sur ce qui part ou arrive : en cas d'échec, l'attente précédente reste.
        let _ = self.set_read_timeout(Some(wait));
    }
}

/// Lit le clair d'une session négociée. `Ok(0)` : le serveur l'a close.
#[derive(Debug)]
pub(super) struct TlsLink<S: Socket> {
    pub(super) tls: ClientConnection,
    pub(super) socket: S,
    now: Duration,
    /// Depuis quand la dernière écriture n'a pas tout pris.
    stalled: Option<Duration>,
    /// Une écriture a échoué : à rendre quand le clair déjà lu l'aura été.
    broken: Option<io::Error>,
    /// Un objet à publier peut arriver à tout moment : l'attente au repos est [`PUBLISH_WAIT`].
    publishes: bool,
}

impl<S: Socket> TlsLink<S> {
    /// `tls` a fini de négocier sur `socket`.
    pub(super) fn new(tls: ClientConnection, socket: S) -> Self {
        Self {
            tls,
            socket,
            now: Duration::ZERO,
            stalled: None,
            broken: None,
            publishes: false,
        }
    }

    /// La même liaison, pour un client qui publie.
    pub(super) fn publishing(mut self) -> Self {
        self.publishes = true;
        self
    }

    /// Lit une fois la socket, traite ce qui est arrivé, puis écrit une fois au plus. La lecture
    /// passe devant : après une écriture qui n'a pas tout pris, la suivante attend une pause de
    /// lecture, ou [`RETRY`].
    fn exchange(&mut self) -> io::Result<()> {
        let wait = match (self.tls.wants_write(), self.stalled) {
            (true, None) => BRIEF,
            (false, _) if self.publishes => PUBLISH_WAIT,
            _ => super::WAKE,
        };
        self.socket.wait_at_most(wait);
        match self.tls.read_tls(&mut self.socket) {
            Err(error) if is_pause(&error) => {
                self.send()?;
                return Err(error);
            }
            read => read?,
        };
        if let Err(error) = self.tls.process_new_packets() {
            // L'alerte dit au serveur pourquoi ; qu'elle parte ou non ne change rien ici.
            let _ = self.tls.write_tls(&mut self.socket);
            return Err(io::Error::new(io::ErrorKind::InvalidData, error));
        }
        let due = self
            .stalled
            .is_none_or(|since| self.now.saturating_sub(since) >= RETRY);
        if due {
            self.broken = self.send().err();
        }
        Ok(())
    }

    /// Écrit une fois ce qui attend. Une écriture qui expire n'est pas une erreur : le reste est
    /// gardé.
    fn send(&mut self) -> io::Result<()> {
        if !self.tls.wants_write() {
            self.stalled = None;
            return Ok(());
        }
        match self.tls.write_tls(&mut self.socket) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(_) => self.stalled = self.tls.wants_write().then_some(self.now),
            Err(error) if is_pause(&error) => self.stalled = Some(self.now),
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// Dit au serveur que la fin est voulue. Une seule écriture, bornée par le délai de la socket :
/// l'arrêt ne l'attend pas davantage, et `close_notify` peut ne pas partir.
impl<S: Socket> Drop for TlsLink<S> {
    fn drop(&mut self) {
        self.tls.send_close_notify();
        let _ = self.tls.write_tls(&mut self.socket);
    }
}

impl<S: Socket> Read for TlsLink<S> {
    /// Au plus une lecture de la socket : [`io::ErrorKind::WouldBlock`] si elle ne complète
    /// aucun enregistrement, dont le début reste gardé. Une écriture qui échoue après la lecture
    /// n'est rendue qu'après le clair.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self.tls.reader().read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            read => return read,
        }
        if let Some(error) = self.broken.take() {
            return Err(error);
        }
        self.exchange()?;
        match self.tls.reader().read(buffer) {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                Err(self.broken.take().unwrap_or(error))
            }
            read => read,
        }
    }
}

impl<S: Socket> Link for TlsLink<S> {
    fn at(&mut self, now: Duration) {
        self.now = now;
    }

    fn is_idle(&self) -> bool {
        !self.tls.wants_write()
    }

    fn queue(&mut self, event: &[u8]) -> io::Result<()> {
        self.tls.writer().write_all(event)
    }
}

#[cfg(test)]
mod tests;
