#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::NodeId;
use mx_crypto_link::{
    AeadPskLink, Epoch, EpochError, EpochStore, KeyId, LinkBudget, LinkPeers, Psk,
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

fn separator(byte: &u8) -> bool {
    *byte == 0xfe
}

fuzz_target!(|data: &[u8]| {
    // Le premier octet choisit deux ou trois clés ; les trames suivent.
    let Some((&count, frames)) = data.split_first() else {
        return;
    };
    let Ok(key) = KeyId::try_from(0) else { return };
    let feed = Feed(frames.split(separator));
    let peers = LinkPeers {
        local: LOCAL,
        neighbor: NEIGHBOR,
    };
    let Ok(mut link) = AeadPskLink::open(
        feed,
        peers,
        key,
        &Psk::new([0; 32]),
        LinkBudget(1_232),
        &mut First,
    ) else {
        return;
    };
    for number in 1..=1 + count % 2 {
        let Ok(id) = KeyId::try_from(number) else { return };
        if link.add_key(id, &Psk::new([number; 32])).is_err() {
            return;
        }
    }
    while link.poll_recv().is_some() {}
});
