//! Le mode texte branché au nœud : un fil lit l'entrée, un fil écrit la sortie, et la boucle du
//! nœud ne les attend jamais.

use std::io::{self, BufReader, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use matrix::ports::{Store, Transport};
use matrix::{HostTime, Node, Notice};

use crate::cause::Cause;
use crate::headroom::Headroom;
use crate::run::{drive, say, Host, Paths, RunError, Side};
use crate::status::Status;
use crate::text::{journal_origin, LineReader, Reply, TextAdapter, TextHandle};

/// Temps le plus long des dernières lignes à l'arrêt : un programme qui ne lit plus ne le bloque
/// pas.
const LAST_LINES: Duration = Duration::from_secs(5);
/// Intervalle auquel le fil d'entrée, faute de place, regarde si le nœud s'arrête.
const NO_ROOM: Duration = Duration::from_millis(100);

/// Ce que les fils et la boucle se disent.
#[derive(Default)]
struct Shared {
    /// Pourquoi le programme ne fera plus de demandes : entrée fermée ou sortie fermée.
    closed: OnceLock<String>,
    /// La boucle est finie : le fil d'entrée ne prend plus rien, celui de sortie finit.
    ending: AtomicBool,
}

/// Fait tourner le nœud en mode texte : `ready`, puis les demandes lues de `input` et les lignes
/// écrites sur `output` (`README.md`), jusqu'à ce que `host` demande l'arrêt, que `input` finisse
/// ou qu'`output` soit fermée. Les demandes déjà lues sont alors faites, le nœud arrêté et les
/// lignes restantes écrites. Le reste va dans `report`.
///
/// Quand `host` demande l'arrêt, plus aucune demande n'est prise : les lignes encore dans
/// `input`, et celle lue pendant l'arrêt, restent sans réponse (à refaire sous le même nom). La
/// fin d'`input`, elle, fait tout ce qui l'a précédée. L'arrêt dure au plus 5 s de pas, puis 5 s
/// de lignes restantes.
///
/// `text` est la poignée de l'adaptateur de `node`. Les deux fils peuvent survivre au retour,
/// bloqués sur `input` ou `output` : le programme est censé finir.
///
/// `Ok` ne dit pas que `output` a tout pris (elle a 5 s), ni qu'un voisin a reçu quoi que ce
/// soit.
///
/// # Errors
///
/// [`RunError::Storage`] si le stockage échoue : toute demande prise et sans réponse est refusée
/// `storage`, écrite avant le retour si `output` la prend. Les lignes encore dans `input`, ou lues
/// pendant le retour, peuvent ne pas avoir de réponse. [`RunError::Thread`] si le système refuse
/// un fil.
#[expect(
    clippy::too_many_arguments,
    reason = "ceux de run_with_headroom, plus les deux bouts du mode texte"
)]
pub fn run_text<T: Transport, S: Store>(
    node: &mut Node<TextAdapter, T, S>,
    text: &TextHandle,
    ready: Reply,
    input: impl Read + Send + 'static,
    output: impl Write + Send + 'static,
    paths: &Paths<'_>,
    host: &mut impl Host,
    status: &mut Status<'_>,
    headroom: Option<&mut Headroom<'_, S>>,
    report: &mut dyn Write,
) -> Result<(), RunError> {
    let shared = Arc::new(Shared::default());
    // Une place suffit : un réveil déjà en attente vaut pour les suivants.
    let (wake, woken) = sync_channel(1);
    let (room, freed) = sync_channel(1);
    let (ended, done) = channel();
    let refused = |error: io::Error| RunError::Thread(Cause(error.kind()));
    let writer = Writer {
        text: text.clone(),
        shared: Arc::clone(&shared),
        woken,
        room,
    };
    thread::Builder::new()
        .spawn(move || writer.run(&ready, output, ended))
        .map_err(refused)?;
    let reader = Reader {
        text: text.clone(),
        shared: Arc::clone(&shared),
        wake: wake.clone(),
        freed,
    };
    thread::Builder::new()
        .spawn(move || reader.run(input))
        .map_err(refused)?;
    let ran = drive(
        node,
        &mut Text {
            handle: text,
            wake: &wake,
        },
        || {},
        paths,
        &mut Until {
            host,
            shared: &shared,
        },
        status,
        headroom,
        report,
    );
    if let Some(why) = shared.closed.get() {
        say(report, why);
    }
    shared.ending.store(true, Ordering::SeqCst);
    let _ = wake.try_send(());
    // Le fil de sortie ferme `done` en finissant.
    if done.recv_timeout(LAST_LINES) == Err(RecvTimeoutError::Timeout) {
        say(
            report,
            "sortie standard non lue : les dernières lignes sont perdues",
        );
    }
    ran
}

/// L'hôte, qui demande aussi l'arrêt quand le programme est parti.
struct Until<'a, H> {
    host: &'a mut H,
    shared: &'a Shared,
}

impl<H: Host> Host for Until<'_, H> {
    fn now(&mut self) -> HostTime {
        self.host.now()
    }

    fn stop_requested(&mut self) -> bool {
        // L'hôte est toujours consulté.
        self.host.stop_requested() || self.shared.closed.get().is_some()
    }

    fn wait(&mut self, duration: Duration) {
        self.host.wait(duration);
    }
}

/// Ce que la boucle dit à l'adaptateur après chaque pas.
struct Text<'a> {
    handle: &'a TextHandle,
    wake: &'a SyncSender<()>,
}

impl<S: Store> Side<S> for Text<'_> {
    const STOPPING: &'static str = "arrêt demandé : nœud";

    fn stepped(&mut self, store: &S, notices: &[Notice]) {
        self.handle
            .stepped(notices, |entity, hlc| journal_origin(store, entity, hlc));
        let _ = self.wake.try_send(());
    }

    fn step_failed(&mut self, store: &S) {
        self.handle
            .step_failed(|entity, hlc| journal_origin(store, entity, hlc));
        let _ = self.wake.try_send(());
    }

    fn halted(&mut self, store: &S, notices: &[Notice]) {
        self.handle
            .halted(notices, |entity, hlc| journal_origin(store, entity, hlc));
        let _ = self.wake.try_send(());
    }

    fn has_queued(&self) -> bool {
        self.handle.has_queued()
    }

    fn stop_taking(&mut self) {
        self.handle.stop_taking();
    }

    fn closing(&mut self) {
        self.handle.close();
    }
}

struct Reader {
    text: TextHandle,
    shared: Arc<Shared>,
    wake: SyncSender<()>,
    freed: Receiver<()>,
}

impl Reader {
    fn run(self, input: impl Read) {
        let mut lines = LineReader::new(BufReader::new(input));
        let why = loop {
            while !self.text.has_room() {
                if self.shared.ending.load(Ordering::SeqCst) {
                    return;
                }
                let _ = self.freed.recv_timeout(NO_ROOM);
            }
            match lines.read_request() {
                Ok(Some(line)) => {
                    if self.shared.ending.load(Ordering::SeqCst) {
                        return;
                    }
                    // Seul ce fil prend de la place : refusée seulement si l'arrêt vient d'être
                    // demandé, et la ligne reste alors sans réponse.
                    let _ = self.text.accept(line);
                    let _ = self.wake.try_send(());
                }
                Ok(None) => break "entrée standard fermée".to_owned(),
                Err(error) => break format!("entrée standard illisible ({})", error.kind()),
            }
        };
        let _ = self.shared.closed.set(why);
    }
}

struct Writer {
    text: TextHandle,
    shared: Arc<Shared>,
    woken: Receiver<()>,
    room: SyncSender<()>,
}

impl Writer {
    /// `_ended` est fermé au retour.
    fn run(self, ready: &Reply, mut output: impl Write, _ended: Sender<()>) {
        if let Err(error) = self.write(ready, &mut output) {
            let why = format!("sortie standard fermée ({})", error.kind());
            let _ = self.shared.closed.set(why);
        }
    }

    fn write(&self, ready: &Reply, output: &mut impl Write) -> io::Result<()> {
        put(output, ready)?;
        loop {
            // Lu avant de vider : ce qui est mis en file avant la fin sort.
            let last = self.shared.ending.load(Ordering::SeqCst);
            while let Some(line) = self.text.next_line() {
                put(output, &line)?;
                let _ = self.room.try_send(());
            }
            if last || self.woken.recv().is_err() {
                return Ok(());
            }
        }
    }
}

/// Une ligne entière, aussitôt envoyée.
fn put(output: &mut impl Write, reply: &Reply) -> io::Result<()> {
    output.write_all(reply.to_line()?.as_bytes())?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use matrix::mx_core::Hlc;
    use matrix::ports::{Adapter, EntityUpdate};
    use mx_store_mem::MemStore;

    use super::*;

    /// Ce que ni un pas en erreur ni un arrêt à sa borne ne provoquent à volonté sur un nœud.
    #[test]
    fn a_failed_step_and_the_closing_put_their_lines_in_the_queue_and_wake_the_writer() {
        let mut adapter = TextAdapter::new();
        let handle = adapter.handle();
        let (wake, woken) = sync_channel(1);
        let mut side = Text {
            handle: &handle,
            wake: &wake,
        };
        let line: &[u8] =
            b"{\"v\":1,\"op\":\"write\",\"id\":\"q\",\"entity\":\"/t1/c1/obs/pos/a\",\"text\":\"x\"}\n";
        let read = LineReader::new(line).read_request().expect("lecture");
        handle.accept(read.expect("ligne")).expect("place");
        adapter.publish(EntityUpdate {
            entity: "/t1/c1/obs/pos/b".parse().expect("nom"),
            hlc: Hlc::from_raw(1),
            value: vec![1],
        });

        Side::step_failed(&mut side, &MemStore::new());
        assert!(woken.try_recv().is_ok());
        assert!(matches!(handle.next_line(), Some(Reply::Data(_))));

        Side::<MemStore>::closing(&mut side);
        let refused = handle
            .next_line()
            .expect("réponse")
            .to_line()
            .expect("ligne");
        assert!(refused.contains(r#""reason":"stopping""#), "{refused}");
        assert!(!handle.has_queued());
    }
}
