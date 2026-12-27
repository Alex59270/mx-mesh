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
//! | 8 | `hae` | `int` ou `null` | centimètres, sur 32 bits signés |
//! | 9 | `ce` | `uint` ou `null` | centimètres, sur 32 bits |
//! | 10 | `le` | `uint` ou `null` | centimètres, sur 32 bits |
//!
//! Un `hae`, `ce` ou `le` absent est le `null` CBOR (`f6`, 1 octet) ; tout entier est une
//! valeur. Latitude et longitude sont toujours présentes. L'attribut `start` de CoT n'est pas
//! conservé. Le contenu fait 179 octets au plus ; un contenu de plus de [`MAX_CONTENT_LEN`]
//! octets est refusé, jamais coupé.
//!
//! # Réception
//!
//! [`CotAdapter`] juge chaque observation offerte à [`CotInput::offer`] quand le nœud appelle
//! `poll_write`, et la refuse (compteurs [`Refusals`]) :
//!
//! - si son type commence par `t-x-` (message de service TAK), avant toute autre règle ;
//! - si `stale` est antérieur ou égal à l'heure de l'adaptateur ;
//! - si `time` la dépasse de plus de 10 minutes ;
//! - si l'observation présente sous ce nom porte un autre UID ;
//! - si `time` est antérieur ou égal à la référence, le `time` de l'observation présente. Une
//!   référence à plus de 10 minutes dans le futur ne compte pas ;
//! - si l'UID est nouveau et la borne d'UID atteinte. Aucun UID n'est oublié.
//!
//! La référence ne change que par `publish` : une écriture que le moteur refuse ne la fait pas
//! avancer. Une écriture faite mais supplantée par une observation au HLC plus récent ne publie
//! rien, et ne la change pas non plus. Elle suit l'observation présente même si son `time` est
//! plus ancien. Un contenu publié illisible laisse la dernière référence lisible.
//!
//! Une observation présente de type `t-x-…`, venue d'un voisin ou du magasin, sert de référence
//! comme les autres.
//!
//! La relecture du magasin ne consulte pas le registre, et le nœud ne prévient pas l'adaptateur
//! d'un retrait après révocation : l'observation d'un auteur révoqué peut servir de référence.
//!
//! Le moteur refuse un contenu de plus de 102 octets sur des trames de 200 octets avec un nom de
//! 40 octets : le nœud le rend dans ses avis (`WriteRejected`).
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

mod adapter;
mod content;
mod name;
mod reference;

pub use adapter::{CotAdapter, CotInput, CotLimits, QueueFull, Refusals};
pub use content::{
    Altitude, ConnectionId, CotObservation, CotType, DecodeError, Field, FieldError, Latitude,
    Longitude, Precision, MAX_CONTENT_LEN,
};
pub use name::{AreaError, EntityArea, Uid};
