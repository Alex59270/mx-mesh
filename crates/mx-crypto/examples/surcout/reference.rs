use mx_core::{Hlc, OpId, Operation, Priority, PublicKey};
use mx_crypto::Ed25519Signer;
use mx_ports::Signer;

pub(crate) const SEED: [u8; 32] = [0x07; 32];

/// 2026-01-01T00:00:00Z, compteur 0.
const HLC_2026: u64 = 1_767_225_600_000 << 16;

const CONTENT_BYTE: u8 = 0x22;

pub(crate) fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed(SEED)
}

fn author() -> PublicKey {
    signer().public_key()
}

/// Observation de référence, sans parent, de `content_len` octets de contenu.
pub(crate) fn obs(content_len: usize) -> Operation {
    Operation::new(
        "/t1/c42/obs/track/7f3a".parse().expect("nom de référence"),
        Vec::new(),
        Hlc::from_raw(HLC_2026),
        author(),
        Priority::Routine,
        vec![CONTENT_BYTE; content_len],
    )
    .expect("obs sans parent")
}

/// État de référence, à un parent fixe, de `content_len` octets de contenu.
pub(crate) fn state(content_len: usize) -> Operation {
    Operation::new(
        "/t1/c42/state/track/7f3a"
            .parse()
            .expect("nom de référence"),
        vec![OpId([0x33; 32])],
        Hlc::from_raw(HLC_2026),
        author(),
        Priority::Immediate,
        vec![CONTENT_BYTE; content_len],
    )
    .expect("state à un parent")
}
