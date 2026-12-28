#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::NodeId;
use mx_crypto_link::{
    AeadPskLink, Entropy, EntropyError, Epoch, EpochError, EpochStore, KeyId, LinkBudget,
    LinkPeers, Psk, XChaChaPskLink,
};
use mx_ports::{Destination, Frame, Transport, TransportError};

const LOCAL: NodeId = NodeId([1; 32]);
const NEIGHBOR: NodeId = NodeId([2; 32]);

/// Rend les trames données, comme venant du voisin.
struct Feed<'a>(core::slice::Split<'a, u8, fn(&u8) -> bool>);

impl Transport for Feed<'_> {
    fn send(&mut self, _to: &Destination, _frame: Frame) -> Result<(), TransportError> {
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let bytes = self.0.next()?.to_vec();
        Some((NEIGHBOR, Frame { bytes }))
    }
}

struct First;

impl EpochStore for First {
    fn next_epoch(&mut self) -> Result<Epoch, EpochError> {
        Ok(Epoch(1))
    }
}

struct Zeros;

impl Entropy for Zeros {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        dest.fill(0);
        Ok(())
    }
}

fn separator(byte: &u8) -> bool {
    *byte == 0xfe
}

fuzz_target!(|data: &[u8]| {
    // Le premier octet choisit le mode et deux ou trois clés ; les trames suivent.
    let Some((&choice, frames)) = data.split_first() else {
        return;
    };
    let Ok(key) = KeyId::try_from(0) else { return };
    let feed = Feed(frames.split(separator));
    let peers = LinkPeers {
        local: LOCAL,
        neighbor: NEIGHBOR,
    };
    let (psk, budget) = (Psk::new([0; 32]), LinkBudget(1_232));
    let more = 1 + choice % 2;
    if choice & 2 == 0 {
        let Ok(mut link) = AeadPskLink::open(feed, peers, key, &psk, budget, &mut First) else {
            return;
        };
        for number in 1..=more {
            let Ok(id) = KeyId::try_from(number) else {
                return;
            };
            if link.add_key(id, &Psk::new([number; 32])).is_err() {
                return;
            }
        }
        while link.poll_recv().is_some() {}
    } else {
        let Ok(mut link) = XChaChaPskLink::open(feed, peers, key, &psk, budget, &mut Zeros) else {
            return;
        };
        for number in 1..=more {
            let Ok(id) = KeyId::try_from(number) else {
                return;
            };
            if link.add_key(id, &Psk::new([number; 32])).is_err() {
                return;
            }
        }
        while link.poll_recv().is_some() {}
    }
});
