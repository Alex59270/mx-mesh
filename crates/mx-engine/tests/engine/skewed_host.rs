use mx_core::{Millis, UnixMillis};
use mx_crypto::Ed25519Signer;
use mx_engine::{Engine, Event, HostTime, Output};
use mx_ports::AllowAll;
use mx_store_mem::MemStore;

pub(crate) type SimEngine = Engine<MemStore, Ed25519Signer, AllowAll>;

/// Hôte simulé : horloge murale brute = temps monotone + décalage, que `jump` fait sauter. Il
/// dort jusqu'à `next_deadline` lu dans son horloge murale, puis envoie un `Tick`.
pub(crate) struct SkewedHost {
    mono: u64,
    skew: i64,
    pub(crate) ticks: usize,
}

impl SkewedHost {
    pub(crate) fn starting_at(mono: u64) -> Self {
        Self {
            mono,
            skew: 0,
            ticks: 0,
        }
    }

    pub(crate) fn wall(&self) -> UnixMillis {
        UnixMillis(self.mono.saturating_add_signed(self.skew))
    }

    pub(crate) fn now(&self) -> HostTime {
        HostTime::new(self.wall(), Millis(self.mono))
    }

    pub(crate) fn mono(&self) -> u64 {
        self.mono
    }

    pub(crate) fn advance(&mut self, ms: u64) {
        self.mono = self.mono.saturating_add(ms);
    }

    pub(crate) fn jump(&mut self, delta: i64) {
        self.skew = self.skew.saturating_add(delta);
    }

    pub(crate) fn tick(&mut self, engine: &mut SimEngine) -> Output {
        self.ticks += 1;
        engine
            .handle(Event::Tick { now: self.now() })
            .expect("Tick")
    }

    pub(crate) fn sleep_until(&mut self, deadline: UnixMillis) {
        self.mono = self
            .mono
            .saturating_add(deadline.0.saturating_sub(self.wall().0));
    }

    /// Dort jusqu'à `next_deadline`, envoie un `Tick`, et recommence jusqu'à ce que `done` valide
    /// la sortie : rend le temps monotone de ce réveil, ou `None` après `max` `Tick`.
    pub(crate) fn serve(
        &mut self,
        engine: &mut SimEngine,
        max: usize,
        mut done: impl FnMut(&SimEngine, &Output) -> bool,
    ) -> Option<u64> {
        for _ in 0..max {
            let deadline = engine.next_deadline()?;
            self.sleep_until(deadline);
            let output = self.tick(engine);
            if done(engine, &output) {
                return Some(self.mono);
            }
        }
        None
    }
}
