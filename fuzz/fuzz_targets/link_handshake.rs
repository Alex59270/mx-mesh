#![no_main]

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use mx_core::{Millis, NodeId};
use mx_crypto::Ed25519Signer;
use mx_crypto_link::{
    DelayMillis, Entropy, EntropyError, HandshakeTiming, LinkBudget, LinkEvent, LinkKey,
    NoiseIdentity, NoiseLink,
};
use mx_ports::{Destination, Frame, Signer, Transport, TransportError};

/// Un aléa qui ne se répète pas, comme le doit celui de l'hôte.
struct Counter(u64);

impl Entropy for Counter {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        for (slot, byte) in dest
            .iter_mut()
            .zip(self.0.to_le_bytes().into_iter().cycle())
        {
            *slot = byte;
        }
        self.0 = self.0.wrapping_add(1);
        Ok(())
    }
}

#[derive(Default)]
struct Wire {
    sent: Vec<Vec<u8>>,
    incoming: VecDeque<(NodeId, Vec<u8>)>,
}

#[derive(Clone, Default)]
struct Pipe(Rc<RefCell<Wire>>);

impl Transport for Pipe {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.0.borrow_mut().sent.push(frame.bytes);
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, bytes) = self.0.borrow_mut().incoming.pop_front()?;
        Some((from, Frame { bytes }))
    }
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

/// L'identité, calculée une fois : sa signature coûterait sinon à chaque entrée.
fn identity(seed: u8) -> Option<NoiseIdentity> {
    NoiseIdentity::new(LinkKey::new([seed; 32]), &signer(seed))
}

static NEIGHBORS: LazyLock<[NodeId; 2]> =
    LazyLock::new(|| [1, 2].map(|seed| NodeId(signer(seed).public_key().0)));

static IDENTITIES: LazyLock<[Option<NoiseIdentity>; 2]> =
    LazyLock::new(|| [identity(1), identity(2)]);

struct Side {
    link: NoiseLink<Pipe, Counter>,
    pipe: Pipe,
    /// Sessions de lien annoncées.
    opened: Vec<[u8; 32]>,
    /// Trames mx rendues.
    read: Vec<Vec<u8>>,
}

fn side(seed: u8, neighbor: u8) -> Option<Side> {
    let identity = IDENTITIES.get(usize::from(seed - 1))?.clone()?;
    let neighbor = *NEIGHBORS.get(usize::from(neighbor - 1))?;
    let pipe = Pipe::default();
    // Une heure au lieu de 24 : les pas d'une entrée n'atteindraient pas le renouvellement.
    let mut timing = HandshakeTiming::default();
    timing.renew_after = DelayMillis(3_600_000);
    let link = NoiseLink::open(
        pipe.clone(),
        identity,
        neighbor,
        timing,
        Counter(u64::from(seed) << 32),
        LinkBudget(1_232),
    )
    .ok()?;
    Some(Side {
        link,
        pipe,
        opened: Vec::new(),
        read: Vec::new(),
    })
}

impl Side {
    fn take_events(&mut self) {
        while let Some(event) = self.link.poll_event() {
            let session = match event {
                LinkEvent::Opened(session) => session,
                LinkEvent::Replaced { session, .. } => session,
                LinkEvent::Renewed { session, .. } => session,
                _ => continue,
            };
            assert!(!self.opened.contains(&session.0));
            self.opened.push(session.0);
        }
    }

    fn read_all(&mut self) {
        loop {
            self.take_events();
            match self.link.poll_recv() {
                Some((_, frame)) => {
                    assert!(!self.read.contains(&frame.bytes), "trame lue deux fois");
                    self.read.push(frame.bytes);
                }
                None => {
                    self.take_events();
                    let waiting = !self.pipe.0.borrow().incoming.is_empty();
                    if !waiting && !self.link.more_to_read() {
                        return;
                    }
                }
            }
        }
    }
}

// Chaque pas lit un octet de commande puis, au besoin, ses arguments : avancer l'heure et
// sonder, émettre une trame mx, ou remettre au voisin une trame déjà émise (entière, tronquée ou
// altérée) ou des octets quelconques. Aucun nœud ne doit annoncer deux fois la même session de
// lien, ni rendre deux fois la même trame mx.
fuzz_target!(|data: &[u8]| {
    let (Some(a), Some(b)) = (side(1, 2), side(2, 1)) else {
        return;
    };
    let mut sides = [a, b];
    let mut now = 0_u64;
    let mut values = 0_u32;
    let mut input = data.iter().copied();
    for side in &mut sides {
        assert!(side.link.poll(Millis(now)).is_ok());
    }
    while let Some(command) = input.next() {
        let to = usize::from(command & 1);
        let from = 1 - to;
        let peer = NEIGHBORS.get(from).copied();
        let delivered = match (command >> 1) % 5 {
            0 => {
                now = now.saturating_add(u64::from(input.next().unwrap_or(0)) * 100);
                assert!(sides[to].link.poll(Millis(now)).is_ok());
                None
            }
            1 => {
                values += 1;
                let frame = Frame {
                    bytes: values.to_be_bytes().to_vec(),
                };
                if let Some(peer) = NEIGHBORS.get(to).copied() {
                    let _ = sides[from].link.send(&Destination::Peer(peer), frame);
                }
                None
            }
            kind @ (2 | 3) => {
                let back = usize::from(input.next().unwrap_or(0));
                let sent = sides[from].pipe.0.borrow().sent.clone();
                let message = sent.iter().rev().nth(back).cloned();
                message.map(|mut message| {
                    if kind == 3 {
                        let at = usize::from(input.next().unwrap_or(0));
                        match message.get_mut(at) {
                            Some(byte) => *byte ^= input.next().unwrap_or(0),
                            None => message.truncate(at),
                        }
                    }
                    message
                })
            }
            _ => {
                let len = usize::from(input.next().unwrap_or(0));
                Some(input.by_ref().take(len).collect())
            }
        };
        if let (Some(bytes), Some(peer)) = (delivered, peer) {
            sides[to]
                .pipe
                .0
                .borrow_mut()
                .incoming
                .push_back((peer, bytes));
            sides[to].read_all();
        }
    }
});
