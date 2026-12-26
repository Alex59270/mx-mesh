//! Nombre borné de tâches simultanées.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

#[derive(Debug, Clone)]
pub(crate) struct Slots {
    taken: Arc<Mutex<usize>>,
    max: usize,
}

/// Place occupée, rendue à la destruction, y compris par une panique.
#[derive(Debug)]
pub(crate) struct Slot(Arc<Mutex<usize>>);

impl Slots {
    pub(crate) fn new(max: usize) -> Self {
        Self {
            taken: Arc::default(),
            max,
        }
    }

    pub(crate) fn take(&self) -> Option<Slot> {
        let mut taken = count(&self.taken);
        (*taken < self.max).then(|| {
            *taken += 1;
            Slot(Arc::clone(&self.taken))
        })
    }
}

fn count(taken: &Mutex<usize>) -> MutexGuard<'_, usize> {
    taken.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Drop for Slot {
    fn drop(&mut self) {
        *count(&self.0) -= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_gives_its_slot_back() {
        let slots = Slots::new(1);
        let held = slots.clone();
        let panicked = std::thread::spawn(move || {
            let _slot = held.take().expect("place libre");
            panic!("panique pendant la tâche");
        })
        .join();
        assert!(panicked.is_err());
        assert!(slots.take().is_some());
    }

    #[test]
    fn no_more_than_the_maximum_are_taken_at_once() {
        let slots = Slots::new(2);
        let first = slots.take();
        let second = slots.take();
        assert!(first.is_some() && second.is_some());
        assert!(slots.take().is_none());
        drop(first);
        assert!(slots.take().is_some());
    }
}
