//! La sortie d'erreur de `run` : en direct au démarrage, puis par un fil.

use std::io::{self, Write};
use std::mem;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, Sender, SyncSender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

/// Attente la plus longue des dernières lignes à la fin.
const LAST_LINES: Duration = Duration::from_secs(1);
/// Lignes en attente d'écriture au plus.
const QUEUE: usize = 64;

/// Une sortie qui écrit en direct, en bloquant, jusqu'à [`Report::detach`].
pub struct Report(Way);

enum Way {
    Direct(Box<dyn Write + Send>),
    Detached(Relay),
}

struct Relay {
    /// La ligne pas encore finie.
    partial: Vec<u8>,
    lines: SyncSender<Vec<u8>>,
    /// Lignes refusées par la file pleine, pas encore dites.
    lost: Arc<AtomicU64>,
    /// Fermé quand le fil finit.
    done: Receiver<()>,
}

impl std::fmt::Debug for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Report").finish_non_exhaustive()
    }
}

impl Report {
    #[must_use]
    pub fn new(out: impl Write + Send + 'static) -> Self {
        Self(Way::Direct(Box::new(out)))
    }

    /// Confie la sortie à un fil : ensuite, écrire ne bloque plus et rend toujours `Ok`, ligne
    /// par ligne. `Ok` ne dit pas que la ligne sortira. Au-delà de 64 lignes en attente, elle est
    /// perdue et comptée, et le nombre est écrit dès que l'écriture reprend. Une ligne que la
    /// sortie refuse (tube fermé) est perdue sans être comptée ; une ligne sans fin de ligne
    /// n'est pas écrite.
    ///
    /// # Errors
    ///
    /// Si le système refuse le fil : la sortie reste alors directe.
    pub fn detach(&mut self) -> io::Result<()> {
        if let Way::Direct(out) = &mut self.0 {
            let (relay, hand) = Relay::start()?;
            // Le fil attend ce seul envoi.
            let _ = hand.send(mem::replace(out, Box::new(io::sink())));
            self.0 = Way::Detached(relay);
        }
        Ok(())
    }

    /// Attend au plus une seconde que le fil ait écrit ce qui reste.
    pub fn finish(self) {
        if let Way::Detached(Relay { lines, done, .. }) = self.0 {
            drop(lines);
            let _ = done.recv_timeout(LAST_LINES);
        }
    }
}

impl Relay {
    /// Lance le fil, qui attend la sortie sur le canal rendu.
    fn start() -> io::Result<(Self, Sender<Box<dyn Write + Send>>)> {
        let (hand, handed) = channel::<Box<dyn Write + Send>>();
        let (lines, queued) = sync_channel::<Vec<u8>>(QUEUE);
        let (ended, done): (Sender<()>, _) = channel();
        let lost = Arc::new(AtomicU64::new(0));
        let unsaid = Arc::clone(&lost);
        thread::Builder::new().spawn(move || {
            let Ok(mut out) = handed.recv() else { return };
            for line in queued {
                put(&mut out, &line);
                let lost = unsaid.swap(0, Ordering::SeqCst);
                if lost > 0 {
                    let count =
                        format!("mx-node : sortie d'erreur pleine, lignes perdues : {lost}\n");
                    put(&mut out, count.as_bytes());
                }
            }
            drop(ended);
        })?;
        let relay = Self {
            partial: Vec::new(),
            lines,
            lost,
            done,
        };
        Ok((relay, hand))
    }
}

/// Une sortie fermée n'arrête pas le fil.
fn put(out: &mut dyn Write, line: &[u8]) {
    let _ = out.write_all(line).and_then(|()| out.flush());
}

impl Write for Report {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match &mut self.0 {
            Way::Direct(out) => out.write(bytes),
            Way::Detached(relay) => {
                relay.partial.extend_from_slice(bytes);
                while let Some(end) = relay.partial.iter().position(|byte| *byte == b'\n') {
                    let line = relay.partial.drain(..=end).collect();
                    if relay.lines.try_send(line).is_err() {
                        relay.lost.fetch_add(1, Ordering::SeqCst);
                    }
                }
                Ok(bytes.len())
            }
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.0 {
            Way::Direct(out) => out.flush(),
            Way::Detached(_) => Ok(()),
        }
    }
}
