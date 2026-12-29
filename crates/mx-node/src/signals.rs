//! L'hôte réel de la boucle : horloges du système et signaux d'arrêt.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use matrix::HostTime;
use signal_hook::consts::{SIGINT, SIGTERM};

use crate::cause::Cause;
use crate::clock::{boot_time, wall_time};
use crate::run::Host;
use crate::start::StartError;

/// Horloges du système, arrêt demandé par `SIGINT` (Ctrl+C) ou `SIGTERM`.
#[derive(Debug)]
pub struct SystemHost {
    stop: Arc<AtomicBool>,
}

impl SystemHost {
    /// Capte les deux signaux pour toute la vie du processus : ils ne le tuent plus, même après
    /// la destruction de la valeur rendue.
    ///
    /// # Errors
    ///
    /// [`StartError::Signals`] si le système refuse.
    pub fn new() -> Result<Self, StartError> {
        let stop = Arc::new(AtomicBool::new(false));
        for signal in [SIGINT, SIGTERM] {
            signal_hook::flag::register(signal, Arc::clone(&stop))
                .map_err(|error: io::Error| StartError::Signals(Cause(error.kind())))?;
        }
        Ok(Self { stop })
    }
}

impl Host for SystemHost {
    fn now(&mut self) -> HostTime {
        HostTime::new(wall_time(), boot_time())
    }

    fn stop_requested(&mut self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn wait(&mut self, duration: Duration) {
        thread::sleep(duration);
    }
}
