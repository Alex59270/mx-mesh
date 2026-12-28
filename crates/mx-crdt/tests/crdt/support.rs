use std::cell::Cell;
use std::collections::BTreeMap;
use std::convert::Infallible;

use mx_core::{EntityName, Hlc, OpId, PublicKey};
use mx_crdt::{Causality, Entry};

pub(crate) const OBS: &str = "/t1/c42/obs/track/7f3a";
pub(crate) const STATE: &str = "/t1/c42/state/track/7f3a";
pub(crate) const SET: &str = "/t1/c42/state/set-tags/7f3a";
pub(crate) const MAP: &str = "/t1/c42/state/map-attrs/7f3a";
pub(crate) const MAPSET: &str = "/t1/c42/state/mapset-attrs/7f3a";

pub(crate) fn name(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

pub(crate) fn id(byte: u8) -> OpId {
    OpId([byte; 32])
}

pub(crate) fn author(byte: u8) -> PublicKey {
    PublicKey([byte; 32])
}

/// Journal de test : les parents de chaque opération connue.
#[derive(Debug, Default, Clone)]
pub(crate) struct MemDag {
    parents: BTreeMap<OpId, Vec<OpId>>,
}

impl MemDag {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn record(&mut self, id: OpId, parents: &[OpId]) {
        self.parents.insert(id, parents.to_vec());
    }
}

impl Causality for MemDag {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        Ok(self.parents.get(id).cloned())
    }
}

/// Journal de test qui compte les lectures de parents.
pub(crate) struct CountingDag {
    inner: MemDag,
    calls: Cell<usize>,
}

impl CountingDag {
    pub(crate) fn new(inner: MemDag) -> Self {
        Self {
            inner,
            calls: Cell::new(0),
        }
    }

    pub(crate) fn calls(&self) -> usize {
        self.calls.get()
    }
}

impl Causality for CountingDag {
    type Error = Infallible;

    fn parents(&self, id: &OpId) -> Result<Option<Vec<OpId>>, Infallible> {
        self.calls.set(self.calls.get() + 1);
        self.inner.parents(id)
    }
}

pub(crate) fn entry<'a>(
    id: OpId,
    parents: &'a [OpId],
    hlc: u64,
    author: PublicKey,
    payload: &'a [u8],
) -> Entry<'a> {
    Entry {
        id,
        parents,
        hlc: Hlc::from_raw(hlc),
        author,
        payload,
    }
}
