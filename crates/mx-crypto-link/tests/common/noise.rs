//! Deux liens `noise` reliés par un fil que le test conduit, à temps simulé.

use std::cell::Cell;
use std::rc::Rc;

use mx_core::{Millis, NodeId};
use mx_crypto::Ed25519Signer;
use mx_crypto_link::{
    Entropy, EntropyError, HandshakeTiming, LinkBudget, LinkEvent, LinkKey, NoiseIdentity,
    NoiseLink, SessionId,
};
use mx_ports::{Destination, Frame, Signer, Transport, TransportError};

use crate::common::Pipe;

/// Temps simulé d'un tour.
pub(crate) const STEP: u64 = 100;
/// Appels de `poll_recv` par tour.
pub(crate) const READS_PER_TURN: usize = 32;
/// Longueur d'un message 1, et d'un message 3.
pub(crate) const MESSAGE_1_LEN: usize = 33;
pub(crate) const MESSAGE_LEN: usize = 193;

/// Aléa d'essai qui ne se répète pas, et qu'on peut couper.
#[derive(Debug, Clone, Default)]
pub(crate) struct Draws {
    pub(crate) next: u64,
    pub(crate) failing: Rc<Cell<bool>>,
}

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        if self.failing.get() {
            return Err(EntropyError);
        }
        for (slot, byte) in dest
            .iter_mut()
            .zip(self.next.to_le_bytes().into_iter().cycle())
        {
            *slot = byte;
        }
        self.next += 1;
        Ok(())
    }
}

fn seed(side: usize) -> u8 {
    [0x0a, 0x0b][side]
}

pub(crate) fn id(side: usize) -> NodeId {
    NodeId(Ed25519Signer::from_seed([seed(side); 32]).public_key().0)
}

/// L'indice du nœud au plus petit `NodeId`.
pub(crate) fn smaller() -> usize {
    usize::from(id(1).0 < id(0).0)
}

pub(crate) fn identity(side: usize) -> NoiseIdentity {
    let signer = Ed25519Signer::from_seed([seed(side); 32]);
    NoiseIdentity::new(LinkKey::new([seed(side) + 0x40; 32]), &signer).unwrap()
}

/// Une trame de données bien formée qu'aucune session n'authentifie.
pub(crate) fn garbage(mark: u8) -> Vec<u8> {
    let mut frame = vec![mark; 40];
    frame[0] = 4;
    frame
}

pub(crate) struct Side {
    pub(crate) link: NoiseLink<Pipe, Draws>,
    pub(crate) pipe: Pipe,
    pub(crate) failing: Rc<Cell<bool>>,
    /// Ce que le lien a rendu, dans l'ordre.
    pub(crate) events: Vec<LinkEvent>,
    pub(crate) frames: Vec<Vec<u8>>,
    /// Tout ce que le nœud a remis au lien interne.
    pub(crate) wire: Vec<Vec<u8>>,
}

impl Side {
    pub(crate) fn new(index: usize, instance: u64) -> Self {
        Self::with_timing(index, instance, HandshakeTiming::default())
    }

    pub(crate) fn with_timing(index: usize, instance: u64, timing: HandshakeTiming) -> Self {
        let draws = Draws {
            next: (instance << 32) + (u64::from(seed(index)) << 16),
            failing: Rc::default(),
        };
        let failing = Rc::clone(&draws.failing);
        let pipe = Pipe::default();
        let link = NoiseLink::open(
            pipe.clone(),
            identity(index),
            id(1 - index),
            timing,
            draws,
            LinkBudget(1_232),
        )
        .unwrap();
        Self {
            link,
            pipe,
            failing,
            events: Vec::new(),
            frames: Vec::new(),
            wire: Vec::new(),
        }
    }

    /// La lecture d'un tour : [`READS_PER_TURN`] appels de `poll_recv` au plus, les événements
    /// étant retirés au fur et à mesure.
    pub(crate) fn read(&mut self) {
        for _ in 0..READS_PER_TURN {
            self.take_events();
            if let Some((_, frame)) = self.link.poll_recv() {
                self.frames.push(frame.bytes);
            } else if let Some(event) = self.link.poll_event() {
                self.events.push(event);
            } else if !self.link.more_to_read() {
                break;
            }
        }
        self.take_events();
    }

    fn take_events(&mut self) {
        while let Some(event) = self.link.poll_event() {
            self.events.push(event);
        }
    }

    pub(crate) fn session(&self) -> Option<SessionId> {
        self.link.session()
    }
}

pub(crate) struct Net {
    pub(crate) sides: [Side; 2],
    pub(crate) now: u64,
}

impl Net {
    pub(crate) fn new() -> Self {
        Self::with_entropy(0)
    }

    /// `instance` distingue les tirages, donc les sessions, de deux fils entre les mêmes nœuds.
    pub(crate) fn with_entropy(instance: u64) -> Self {
        Self {
            sides: [Side::new(0, instance), Side::new(1, instance)],
            now: 0,
        }
    }

    /// Les deux liens sur une même session, sans rien en vol ni événement gardé.
    pub(crate) fn opened() -> Self {
        Self::opened_with(0)
    }

    pub(crate) fn opened_with(instance: u64) -> Self {
        Self::with_entropy(instance).open()
    }

    pub(crate) fn opened_as(timing: HandshakeTiming) -> Self {
        let sides = [0, 1].map(|side| Side::with_timing(side, 0, timing));
        Self { sides, now: 0 }.open()
    }

    fn open(self) -> Self {
        let mut net = self;
        net.run(20);
        assert!(net.agreed(), "pas de session commune");
        for side in &mut net.sides {
            side.events.clear();
            side.wire.clear();
        }
        net
    }

    pub(crate) fn agreed(&self) -> bool {
        let [a, b] = &self.sides;
        a.session().is_some() && a.session() == b.session()
    }

    /// Ce que `from` a remis au lien interne, à porter par le test.
    pub(crate) fn take(&mut self, from: usize) -> Vec<Vec<u8>> {
        let sent = self.sides[from].pipe.take_sent();
        self.sides[from].wire.extend(sent.iter().cloned());
        sent
    }

    pub(crate) fn deliver(&mut self, to: usize, bytes: &[u8]) {
        self.sides[to].pipe.deliver(id(1 - to), bytes);
    }

    /// Un tour : chacun lit puis sonde, et ce qui n'est pas perdu arrive au tour suivant.
    pub(crate) fn turn(&mut self, mut lost: impl FnMut(usize, &[u8]) -> bool) {
        for side in &mut self.sides {
            if self.now > 0 {
                side.read();
            }
            side.link.poll(Millis(self.now)).unwrap();
        }
        for from in 0..2 {
            for bytes in self.take(from) {
                if !lost(from, &bytes) {
                    self.deliver(1 - from, &bytes);
                }
            }
        }
        self.now += STEP;
    }

    pub(crate) fn run(&mut self, turns: usize) {
        for _ in 0..turns {
            self.turn(|_, _| false);
        }
    }

    pub(crate) fn run_lossy(&mut self, turns: usize, mut lost: impl FnMut(usize, &[u8]) -> bool) {
        for _ in 0..turns {
            self.turn(&mut lost);
        }
    }

    pub(crate) fn send(&mut self, from: usize, value: &[u8]) -> Result<(), TransportError> {
        let frame = Frame {
            bytes: value.to_vec(),
        };
        self.sides[from]
            .link
            .send(&Destination::Peer(id(1 - from)), frame)
    }

    /// La trame que `from` émet pour `value`, retirée du fil.
    pub(crate) fn sealed(&mut self, from: usize, value: &[u8]) -> Vec<u8> {
        self.send(from, value).unwrap();
        let mut sent = self.take(from);
        assert_eq!(sent.len(), 1);
        sent.remove(0)
    }

    /// Remet `bytes` à `to`, à l'heure courante, et lit.
    pub(crate) fn receive(&mut self, to: usize, bytes: &[u8]) {
        self.deliver(to, bytes);
        self.sides[to].read();
    }

    /// Avance l'heure sans rien porter.
    pub(crate) fn sleep(&mut self, millis: u64) {
        self.now += millis;
        for side in &mut self.sides {
            side.link.poll(Millis(self.now)).unwrap();
        }
    }

    /// `asking` rouvre pour une trame illisible après 30 s de silence, et la session est
    /// remplacée des deux côtés. `lost` désigne ce qui se perd.
    pub(crate) fn renew_lossy(&mut self, asking: usize, lost: impl FnMut(usize, &[u8]) -> bool) {
        self.sleep(31_000);
        self.deliver(asking, &garbage(0x5a));
        self.run_lossy(20, lost);
    }

    pub(crate) fn renew(&mut self, asking: usize) {
        let before = self.sides[0].session();
        self.renew_lossy(asking, |_, _| false);
        assert!(
            self.agreed() && self.sides[0].session() != before,
            "pas de remplacement"
        );
    }
}
