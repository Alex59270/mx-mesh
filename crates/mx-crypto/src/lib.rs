//! Identité et intégrité : signataire Ed25519 (port `Signer`), `OpId` = SHA-256 séparé par
//! domaine, [`key_fingerprint`], vérification stricte, arbre de Merkle RFC 9162 avec preuves,
//! formes canoniques (unitaire, lot entier, lot avec preuve) et formes compressées sur le fil
//! (3 à 5) avec [`NameDictionary`], et attestation de la clé d'un lien chiffré.
//!
//! La vérification et le hachage sont des fonctions pures, appelées par le moteur ; ce ne sont
//! pas des ports. Aucune entrée-sortie.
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

mod batch;
mod compressed;
mod compressed_batch;
mod custody;
mod equivocation;
mod hash;
mod link;
mod merkle;
mod names;
mod signer;

pub use batch::{open_batch, open_proof, seal_batch, seal_batch_proof};
pub use compressed::recognise_compressed;
pub use compressed::{
    author_fingerprint, compress, compress_short, name_short_id, open_compressed, CompressError,
    ResolveError, MAX_RESOLUTION_TRIES,
};
pub use compressed_batch::recognise_compressed_proof;
pub use compressed_batch::{
    compress_batch, compress_batch_short, compress_proof, compress_proof_short,
    open_compressed_batch, open_compressed_proof, BatchResolveError, UnresolvedEntry,
};
pub use custody::{custody_ack_message, sign_custody_ack, verify_custody_ack, CustodyVerifyError};
pub use equivocation::{verify_equivocation, EquivocationVerifyError, VerifyEquivocation};
pub use hash::{
    envelope_digest, key_fingerprint, registry_fingerprint, EnvelopeDigest, KeyFingerprint,
};
pub use link::{
    attest_link_key, verify_link_attestation, LinkAttestationError, LinkPublicKey,
    LINK_ATTESTATION_LEN,
};
pub use names::{Learned, NameDictionary};
pub use signer::Ed25519Signer;
mod unit;
mod wire;

pub use unit::{
    op_id, open, open_all, seal, seal_verified, KeyError, OpenError, SealError, UsableKey,
};
pub use wire::{open_wire, open_wire_limited, MissingRefs, WireOpenError, WireOpened};
