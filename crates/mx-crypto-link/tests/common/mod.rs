//! Double du lien interne, que le test garde en main.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use mx_core::{Millis, NodeId};
use mx_crypto_link::{PacedTransport, ReleasedBytes};
use mx_ports::{Destination, Frame, Transport, TransportError};

pub(crate) const A: NodeId = NodeId([0xa1; 32]);
pub(crate) const B: NodeId = NodeId([0xb2; 32]);

#[derive(Debug, Default)]
pub(crate) struct Wire {
    pub(crate) sent: Vec<(Destination, Vec<u8>)>,
    pub(crate) incoming: VecDeque<(NodeId, Vec<u8>)>,
    pub(crate) failing: bool,
    /// Ce que le lien interne dira avoir écoulé au prochain appel.
    pub(crate) drained: usize,
}

/// Lien interne que le test garde en main après l'avoir donné au décorateur.
#[derive(Debug, Clone, Default)]
pub(crate) struct Pipe(pub(crate) Rc<RefCell<Wire>>);

impl Pipe {
    pub(crate) fn take_sent(&self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.0.borrow_mut().sent)
            .into_iter()
            .map(|(_, bytes)| bytes)
            .collect()
    }

    pub(crate) fn deliver(&self, from: NodeId, bytes: &[u8]) {
        self.0
            .borrow_mut()
            .incoming
            .push_back((from, bytes.to_vec()));
    }
}

impl Transport for Pipe {
    fn send(&mut self, to: &Destination, frame: Frame) -> Result<(), TransportError> {
        let mut wire = self.0.borrow_mut();
        wire.sent.push((to.clone(), frame.bytes));
        if wire.failing {
            Err(TransportError::Unreachable)
        } else {
            Ok(())
        }
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        let (from, bytes) = self.0.borrow_mut().incoming.pop_front()?;
        Some((from, Frame { bytes }))
    }

    /// Annonce `drained` au nom d'un voisin quelconque.
    fn poll_released(&mut self, now: Millis) -> Option<(NodeId, ReleasedBytes)> {
        let bytes = self.released(now);
        (bytes.0 > 0).then_some((B, bytes))
    }
}

impl PacedTransport for Pipe {
    fn released(&mut self, _now: Millis) -> ReleasedBytes {
        ReleasedBytes(std::mem::take(&mut self.0.borrow_mut().drained))
    }
}
