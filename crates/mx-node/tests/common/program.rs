//! Le programme `mx-node run` lancé, sa sortie d'erreur lue au fil de l'eau. Chaque attente est
//! bornée, et un processus encore vivant est tué avec sa poignée.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rustix::process::{kill_process, Pid, Signal};

const LIMIT: Duration = Duration::from_secs(10);

pub(crate) struct Program {
    child: Child,
    said: Arc<Mutex<String>>,
    readers: Vec<JoinHandle<()>>,
}

/// Ce qu'un programme fini a rendu.
pub(crate) struct Ended {
    /// `None` pour une mort par signal.
    pub(crate) code: Option<i32>,
    /// Les deux sorties.
    pub(crate) said: String,
    pub(crate) took: Duration,
}

impl Program {
    pub(crate) fn run(configuration: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mx-node"))
            .arg("run")
            .arg(configuration)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("lancement");
        let said = Arc::new(Mutex::new(String::new()));
        let outputs: [Box<dyn Read + Send>; 2] = [
            Box::new(child.stdout.take().expect("sortie")),
            Box::new(child.stderr.take().expect("sortie d'erreur")),
        ];
        let readers = outputs
            .into_iter()
            .map(|output| {
                let said = Arc::clone(&said);
                thread::spawn(move || {
                    for line in BufReader::new(output).lines() {
                        let line = line.expect("UTF-8");
                        let mut said = said.lock().expect("sortie");
                        said.push_str(&line);
                        said.push('\n');
                    }
                })
            })
            .collect();
        Self {
            child,
            said,
            readers,
        }
    }

    /// Lance avec la sortie d'erreur `errors`, que [`Program::said`] ne voit pas.
    pub(crate) fn with_errors_to(configuration: &Path, errors: impl Into<Stdio>) -> Self {
        let child = Command::new(env!("CARGO_BIN_EXE_mx-node"))
            .arg("run")
            .arg(configuration)
            .stdout(Stdio::null())
            .stderr(errors)
            .spawn()
            .expect("lancement");
        Self {
            child,
            said: Arc::default(),
            readers: Vec::new(),
        }
    }

    pub(crate) fn said(&self) -> String {
        self.said.lock().expect("sortie").clone()
    }

    /// Attend que les sorties contiennent `text`.
    pub(crate) fn wait_for(&mut self, text: &str) {
        let deadline = Instant::now() + LIMIT;
        while !self.said().contains(text) {
            let ended = self.child.try_wait().expect("état");
            assert!(
                ended.is_none() && Instant::now() < deadline,
                "{text:?} jamais dit ({ended:?}) : {}",
                self.said()
            );
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// Envoie `signal` et attend la fin.
    pub(crate) fn stop(self, signal: Signal) -> Ended {
        kill_process(Pid::from_child(&self.child), signal).expect("signal");
        self.end()
    }

    /// Attend la fin.
    pub(crate) fn end(mut self) -> Ended {
        let started = Instant::now();
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("état") {
                break status;
            }
            assert!(started.elapsed() < LIMIT, "ne finit pas : {}", self.said());
            thread::sleep(Duration::from_millis(1));
        };
        let took = started.elapsed();
        for reader in self.readers.drain(..) {
            reader.join().expect("lecteur");
        }
        Ended {
            code: status.code(),
            said: self.said(),
            took,
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // Sans effet sur un processus déjà attendu.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
