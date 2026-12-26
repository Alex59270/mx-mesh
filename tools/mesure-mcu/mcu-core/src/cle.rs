//! Banc isolé du contrôle d'une clé publique : instructions émulées du contrôle seul et d'une
//! ouverture complète (identifiant, contrôle de la clé, signature).

use alloc::vec;
use alloc::vec::Vec;
use core::hint::black_box;

use mx_core::{Envelope, Hlc, Operation, Priority};
use mx_crypto::{open, seal, Ed25519Signer, UsableKey};
use mx_ports::Signer;

use crate::Probe;

pub const KEYS: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyReport {
    /// Clés acceptées et enveloppes ouvertes : `2 * KEYS` quand tout réussit.
    pub succeeded: u32,
    /// Instructions des `KEYS` contrôles ; `None` sans compteur émulé.
    pub check_insns: Option<u64>,
    /// Instructions des `KEYS` ouvertures ; `None` sans compteur émulé.
    pub open_insns: Option<u64>,
}

/// `None` si une enveloppe du banc ne se construit pas.
pub fn run_key_check(probe: &mut impl Probe) -> Option<KeyReport> {
    let name: mx_core::EntityName = "/t1/c42/state/track/7f3a".parse().ok()?;
    let mut keys = Vec::new();
    let mut envelopes: Vec<Envelope> = Vec::new();
    for seed in 0..KEYS {
        let signer = Ed25519Signer::from_seed([seed; 32]);
        let op = Operation::new(
            name.clone(),
            Vec::new(),
            Hlc::from_raw(1),
            signer.public_key(),
            Priority::Routine,
            vec![0x22; 32],
        )
        .ok()?;
        keys.push(signer.public_key());
        envelopes.push(seal(&op, &signer).ok()?);
    }

    let mut succeeded = 0u32;
    let start = probe.read_instructions();
    for key in &keys {
        let usable = black_box(UsableKey::try_from(black_box(*key)));
        succeeded = succeeded.saturating_add(u32::from(usable.is_ok()));
    }
    let middle = probe.read_instructions();
    for envelope in envelopes {
        let opened = black_box(open(black_box(envelope)));
        succeeded = succeeded.saturating_add(u32::from(opened.is_ok()));
    }
    let end = probe.read_instructions();

    Some(KeyReport {
        succeeded,
        check_insns: middle.zip(start).map(|(b, a)| b.saturating_sub(a)),
        open_insns: end.zip(middle).map(|(b, a)| b.saturating_sub(a)),
    })
}
