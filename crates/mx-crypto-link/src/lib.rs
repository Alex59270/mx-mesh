//! Décorateurs de [`Transport`](mx_ports::Transport) qui chiffrent un lien, ou déclarent qu'ils
//! ne le font pas.
//!
//! [`AeadPskLink`] chiffre chaque trame en AES-256-GCM avec l'une de ses clés partagées, trois au
//! plus.
//! [`XChaChaPskLink`] fait de même en XChaCha20-Poly1305, sans compteur à conserver d'un démarrage
//! à l'autre.
//! [`ExternalLink`] laisse passer les trames et garde la raison donnée par l'intégrateur.
//! [`NoiseLink`] chiffre chaque trame sous les clés d'une session de lien ouverte par la poignée
//! de main `Noise_XX` du mode `noise`, que [`Handshake`] mène sans entrées-sorties.
#![no_std]
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::todo,
        clippy::unimplemented,
        clippy::unreachable,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions
    )
)]

extern crate alloc;

mod budget;
mod cipher;
mod credit;
mod epoch;
mod external;
mod frame;
mod handshake;
mod keys;
mod link;
mod noise;
mod noise_link;
mod openings;
mod pace;
mod psk;
mod psk_link;
mod window;
mod xchacha;

pub use budget::{BudgetTooSmall, LinkBudget, Overhead, MIN_BUDGET};
pub use epoch::{Epoch, EpochError, EpochStore};
pub use external::{BlankReason, ExternalLink, Reason};
pub use handshake::{Action, DelayMillis, Handshake, HandshakeError, HandshakeTiming, SessionId};
pub use keys::KeyError;
pub use link::{
    AeadPskLink, LinkPeers, LinkStats, OpenError, AEAD_OVERHEAD, MAX_DISCARDS_PER_POLL,
};
pub use mx_ports::ReleasedBytes;
pub use noise::{Entropy, EntropyError, LinkKey, NoiseIdentity};
pub use noise_link::{LinkEvent, NoiseLink, MAX_OPENINGS_PER_POLL, NOISE_OVERHEAD};
pub use pace::PacedTransport;
pub use psk::{KeyId, KeyIdOutOfRange, Psk};
pub use xchacha::{XChaChaPskLink, XCHACHA_OVERHEAD};
