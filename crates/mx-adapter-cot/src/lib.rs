//! Adaptateur Cursor-on-Target : nom d'entité tiré d'un UID et contenu des observations.
//! Ni réseau ni XML.
//!
//! # Nom
//!
//! `/theatre/cell/obs/cot/{id}`, 40 octets au plus : `id` est la base32 (RFC 4648, minuscule,
//! sans bourrage) des 15 premiers octets de SHA-256(UID), soit 24 caractères.
//!
//! # Contenu
//!
//! Un tableau CBOR canonique (FORMAT §2.1) de 11 éléments, sans flottant :
//!
//! | # | Champ | Type CBOR | Règle |
//! |---|---|---|---|
//! | 0 | version | `uint` | 1 |
//! | 1 | UID | `tstr` | 1 à 64 octets UTF-8 |
//! | 2 | connexion | `tstr` | 1 à 32 octets |
//! | 3 | type | `tstr` | 1 à 32 octets |
//! | 4 | `time` | `uint` | millisecondes Unix |
//! | 5 | `stale` | `uint` | millisecondes Unix |
//! | 6 | latitude | `int` | degrés ×10⁷, de -90° à 90° |
//! | 7 | longitude | `int` | degrés ×10⁷, de -180° à 180° |
//! | 8 | `hae` | `int` | centimètres, sur 32 bits signés |
//! | 9 | `ce` | `uint` | centimètres, sur 32 bits |
//! | 10 | `le` | `uint` | centimètres, sur 32 bits |
//!
//! Pour `hae`, `ce` et `le`, 999999 veut dire « absent » : une valeur réelle de 9999,99 m n'est
//! donc pas représentable et se refuse à la construction. Latitude et longitude sont toujours
//! présentes. L'attribut `start` de CoT n'est pas conservé. Le contenu fait 179 octets au
//! plus ; un contenu de plus de [`MAX_CONTENT_LEN`] octets est refusé, jamais coupé.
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

mod content;
mod name;

pub use content::{
    Altitude, ConnectionId, CotObservation, CotType, DecodeError, Field, FieldError, Latitude,
    Longitude, Precision, MAX_CONTENT_LEN,
};
pub use name::{EntityArea, Uid};
