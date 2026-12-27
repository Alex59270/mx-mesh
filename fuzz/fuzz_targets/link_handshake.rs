#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use mx_core::{Millis, NodeId};
use mx_crypto::Ed25519Signer;
use mx_crypto_link::{
    Action, Entropy, EntropyError, Handshake, HandshakeTiming, LinkKey, NoiseIdentity,
};
use mx_ports::Signer;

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

fn node(seed: u8, neighbor: u8) -> Option<Handshake<Counter>> {
    let identity = IDENTITIES.get(usize::from(seed - 1))?.clone()?;
    let neighbor = *NEIGHBORS.get(usize::from(neighbor - 1))?;
    Some(Handshake::new(
        identity,
        neighbor,
        HandshakeTiming::default(),
        Counter(u64::from(seed) << 32),
    ))
}

// Chaque pas lit un octet de commande puis, au besoin, ses arguments : avancer l'heure et
// sonder, remettre le dernier message émis (entier, tronqué ou altéré), ou remettre des octets
// quelconques. Aucun nœud ne doit ouvrir deux fois la même session de lien.
fuzz_target!(|data: &[u8]| {
    let (Some(a), Some(b)) = (node(1, 2), node(2, 1)) else {
        return;
    };
    let mut nodes = [a, b];
    let mut last = [Vec::new(), Vec::new()];
    let mut opened = [Vec::new(), Vec::new()];
    let mut now = 0_u64;
    let mut input = data.iter().copied();
    while let Some(command) = input.next() {
        let to = usize::from(command & 1);
        let actions = match (command >> 1) % 4 {
            0 => {
                now = now.saturating_add(u64::from(input.next().unwrap_or(0)) * 100);
                nodes[to].poll(Millis(now))
            }
            1 => nodes[to].receive(Millis(now), &last[1 - to]),
            2 => {
                let mut message = last[1 - to].clone();
                let at = usize::from(input.next().unwrap_or(0));
                match message.get_mut(at) {
                    Some(byte) => *byte ^= input.next().unwrap_or(0),
                    None => message.truncate(at),
                }
                nodes[to].receive(Millis(now), &message)
            }
            _ => {
                let len = usize::from(input.next().unwrap_or(0));
                let bytes: Vec<u8> = input.by_ref().take(len).collect();
                nodes[to].receive(Millis(now), &bytes)
            }
        };
        for action in actions.into_iter().flatten() {
            match action {
                Action::Send(message) => last[to] = message,
                Action::Established(id) => {
                    assert!(!opened[to].contains(&id.0));
                    opened[to].push(id.0);
                }
                _ => {}
            }
        }
    }
});
