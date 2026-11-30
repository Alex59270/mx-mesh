use mx_core::{Hlc, OpId, Operation, Priority, PublicKey};
use mx_crypto::Ed25519Signer;
use mx_ports::Signer;

pub(crate) const SEED: [u8; 32] = [0x07; 32];

/// 2026-01-01T00:00:00Z, compteur 0.
const HLC_2026: u64 = 1_767_225_600_000 << 16;

const CONTENT_BYTE: u8 = 0x22;

pub(crate) const CONTENT_LENS: [usize; 3] = [32, 64, 256];
pub(crate) const BATCH_SIZES: [usize; 3] = [1, 10, 50];

pub(crate) const FRAME_BUDGET: usize = 200;
pub(crate) const FRAME_TAG_RESERVE: usize = 4;

/// Octets d'enveloppe au plus : le budget de trame moins la réserve d'étiquette.
pub(crate) const fn threshold() -> usize {
    FRAME_BUDGET.saturating_sub(FRAME_TAG_RESERVE)
}

pub(crate) const fn tient(envelope_len: usize) -> bool {
    envelope_len <= threshold()
}

pub(crate) fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed(SEED)
}

fn author() -> PublicKey {
    signer().public_key()
}

/// Opération `obs` de rang `index` : seul le compteur de l'HLC change, la taille reste celle
/// de l'opération de référence.
fn obs_at(content_len: usize, index: u64) -> Operation {
    Operation::new(
        "/t1/c42/obs/track/7f3a".parse().expect("nom de référence"),
        Vec::new(),
        Hlc::from_raw(HLC_2026 + index),
        author(),
        Priority::Routine,
        vec![CONTENT_BYTE; content_len],
    )
    .expect("obs sans parent")
}

fn state_at(content_len: usize, index: u64) -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a"
            .parse()
            .expect("nom de référence"),
        vec![OpId([0x33; 32])],
        Hlc::from_raw(HLC_2026 + index),
        author(),
        Priority::Immediate,
        vec![CONTENT_BYTE; content_len],
    )
    .expect("state à un parent")
}

pub(crate) fn obs(content_len: usize) -> Operation {
    obs_at(content_len, 0)
}

pub(crate) fn state(content_len: usize) -> Operation {
    state_at(content_len, 0)
}

/// `n` opérations `obs` d'`OpId` distincts, la première étant [`obs`].
pub(crate) fn batch_obs(content_len: usize, n: usize) -> Vec<Operation> {
    (0..n)
        .zip(0u64..)
        .map(|(_, index)| obs_at(content_len, index))
        .collect()
}

pub(crate) fn batch_state(content_len: usize, n: usize) -> Vec<Operation> {
    (0..n)
        .zip(0u64..)
        .map(|(_, index)| state_at(content_len, index))
        .collect()
}
