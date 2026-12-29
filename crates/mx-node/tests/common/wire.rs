//! Transport en mémoire entre deux nœuds d'un même fil.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use matrix::mx_core::NodeId;
use matrix::ports::{Destination, Frame, Transport, TransportError};

pub(crate) type Queue = Rc<RefCell<VecDeque<(NodeId, Frame)>>>;

#[derive(Debug)]
pub(crate) struct Wire {
    pub(crate) me: NodeId,
    pub(crate) inbox: Queue,
    pub(crate) outbox: Queue,
}

impl Transport for Wire {
    fn send(&mut self, _to: &Destination, frame: Frame) -> Result<(), TransportError> {
        self.outbox.borrow_mut().push_back((self.me, frame));
        Ok(())
    }

    fn poll_recv(&mut self) -> Option<(NodeId, Frame)> {
        self.inbox.borrow_mut().pop_front()
    }
}
