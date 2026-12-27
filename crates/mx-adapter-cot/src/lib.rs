//! Adaptateur Cursor-on-Target : client TLS d'un serveur CoT, lecture d'un flux d'événements XML,
//! nom d'entité tiré d'un UID, contenu des observations et réception par le nœud. Il reçoit : les
//! objets de mx ne sont pas envoyés au serveur, qui ne reçoit, sur réglage, qu'un événement de
//! présentation (voir « Présentation »).
//!
//! # Client
//!
//! [`CotClient`] se connecte dans son propre fil, lit les événements et les offre à [`CotInput`].
//! Un hôte qui a son propre transport passe à [`CotInput`] les observations que [`CotStream`]
//! lui rend.
//!
//! - TLS 1.2 ou 1.3, avec `rustls` et `ring`. Aucune fonction ni option Cargo ne donne le TCP en
//!   clair ni ne désactive la vérification.
//! - Le serveur doit porter le nom donné à [`CotClientConfig::new`], sous une des autorités qui
//!   y sont données, jamais celles du système. Aucune liste de révocation n'est consultée.
//! - mTLS facultatif, avec une clé non chiffrée.
//! - Connexion TCP : 10 s au plus par adresse résolue. Négociation : 10 s au plus au total, à
//!   une seconde près.
//! - Une fois connecté, 5 minutes sans donnée déchiffrée
//!   ([`CotClientConfig::with_silence_limit`]) ferment la connexion : un serveur éteint ou un
//!   réseau coupé sans fermeture du TCP ne se voient pas autrement. Seul le clair compte : un
//!   enregistrement TLS incomplet ne repousse pas l'échéance. Un serveur en marche mais
//!   calme subit donc une reconnexion périodique ; les événements qu'il renvoie sont écartés par
//!   l'ordre des `time`.
//! - Quand le client ferme (arrêt, flux refusé, silence), il tente une fois d'envoyer
//!   `close_notify`.
//! - Après un essai raté ou une connexion finie, nouvel essai après 1 s, puis le double à chaque
//!   fois, 60 s au plus. Seul un événement lisible ramène à 1 s, pas la connexion.
//! - Chaque connexion a un [`CotStream`] neuf : un événement coupé est jeté. Les événements que
//!   le serveur renvoie sont écartés par l'ordre des `time` (voir « Réception »).
//! - La file de [`CotInput`] est bornée : pleine, l'observation est perdue et comptée, et la
//!   lecture continue (voir « Rafale »).
//! - [`ClientStatus::events_since_connected`] à 0 sur une connexion établie : aucun événement
//!   lisible n'a encore été reçu sur celle-ci. Ceux qui sont refusés à la lecture n'y comptent
//!   pas : voir [`ClientStatus::rejected_events`].
//! - Arrêter le client ([`CotClient::stop`]) avant `Node::shutdown` : celui-ci vide la file de
//!   l'adaptateur jusqu'à ce que `poll_write` rende `None`, et demande que l'hôte ne produise
//!   plus.
//!
//! # Présentation
//!
//! Certains serveurs n'envoient rien à un client qui ne s'est pas nommé : OpenTAKServer 1.8.4
//! laisse le client connecté sans rien recevoir, `taky` 0.10 n'en a pas besoin.
//! [`CotClientConfig::with_presentation`] fait envoyer un événement à chaque connexion, une fois
//! le serveur authentifié. Sans ce réglage, aucun événement n'est envoyé.
//!
//! - Message de service `t-x-takp-q`, et non une unité : à 0°, 0°, altitude et précisions
//!   inconnues, daté de l'heure murale, périmé une minute plus tard. Le nom choisi est son `uid`
//!   et le `callsign` de son `<contact>`. Il ne porte ni position réelle ni donnée de mx.
//! - Le serveur le transmet à ses autres clients, qui reçoivent donc ce nom ; l'effet sur un
//!   ATAK réel n'est pas connu. Deux clients au même nom peuvent être confondus par le serveur.
//!   S'il nous est renvoyé, l'adaptateur l'écarte comme tout message de service.
//! - En TLS 1.3, un serveur peut refuser le certificat client après la négociation : la
//!   présentation part quand même, vers un serveur authentifié.
//! - La réception et l'arrêt n'attendent pas que l'événement parte, au plus l'essai d'écriture
//!   en cours ; chaque écriture sur la socket expire après 250 ms. Envers un serveur qui ne lit
//!   pas, l'événement est gardé et réessayé après chaque pause de la réception : tant que les
//!   données arrivent sans pause, il attend. Rien ne dit à l'hôte qu'il est parti.
//!
//! # Serveurs
//!
//! OpenTAKServer : l'autorité à donner est `ca.pem`, et non `ca-trusted.pem`, et le certificat du
//! serveur doit porter en SAN le nom donné à [`CotClientConfig::new`]. N'ont pas été essayés : un
//! ATAK réel et le TAK Server officiel.
//!
//! # Rafale
//!
//! Au-delà de la file, 256 observations par défaut, une rafale perd des objets, comptés dans
//! [`Refusals::queue_full`]. Chaque `poll_write` rend au plus une écriture, et chaque
//! `Node::step` en prend 64 au plus : pendant une rafale, l'hôte doit rappeler `step` sans tarder
//! (`Node::next_deadline` le demande). La file se règle par [`CotLimits::queued`]. La borne d'UID
//! suivis ([`CotLimits::tracked_uids`], 1 024 par défaut) refuse de même les objets en trop. Avec
//! les deux à 8 192 et un hôte appelé toutes les 20 ms, 5 000 objets sur 5 000 ont été reçus.
//!
//! # Flux
//!
//! [`CotStream`] reçoit les octets d'une connexion, coupés n'importe où, et rend une
//! [`CotObservation`] par événement. Un [`Refusal::Event`] écarte un événement, un
//! [`Refusal::Stream`] tout ce qui suit.
//!
//! - Entre deux événements : blancs et déclaration `<?xml …?>` en UTF-8. Un événement et une
//!   déclaration font [`MAX_EVENT_LEN`] octets au plus : un événement plus grand est sauté avec
//!   un seul refus, sans que les noms de ses balises soient comparés, et une déclaration plus
//!   grande ferme le flux. Une DTD ferme le flux.
//! - Lus : `version` (`2.0`), `uid`, `type`, `time` et `stale` de `<event>`, et `lat`, `lon`,
//!   `hae`, `ce`, `le` de son unique enfant `<point>`. Le reste, dont `<detail>`, est ignoré,
//!   mais un défaut de forme y refuse aussi l'événement. Les valeurs suivent la normalisation
//!   des attributs XML, sans normalisation Unicode.
//! - Nombres : décimaux, exposant admis, arrondis au plus proche, la moitié en s'éloignant de
//!   zéro : degrés ×10⁷, mètres au centimètre. Les bornes de position valent avant l'arrondi.
//!   Un `hae`, `ce` ou `le` absent ou égal à 9999999 est inconnu.
//! - Dates : `AAAA-MM-JJTHH:MM:SS[.f…]` suivi de `Z` ou `±HH:MM` (14 h au plus), à partir de
//!   1970, tronquées à la milliseconde.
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
//! Un objet supprimé dans TAK reste jusqu'à son `stale` : le message de suppression est un
//! message de service, écarté.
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
//! - si l'UID est nouveau et la borne d'UID atteinte sans référence expirée.
//!
//! Un appel de `poll_write` juge au plus les observations en file à son début : `None` peut
//! vouloir dire que des observations arrivées pendant l'appel attendent encore.
//!
//! Une référence expire comme un événement, à son `stale`. Sous la borne, rien n'est oublié : elle
//! continue de compter. À la borne, un nouvel UID, au `publish` (écrit ici ou venu d'un voisin)
//! comme à la relecture du magasin, prend la place de la référence expirée au `stale` le plus
//! ancien, puis au premier nom. Une observation elle-même expirée ne prend la place de personne.
//! L'UID qui a perdu sa place est traité comme inconnu : un de ses événements plus anciens mais
//! non expirés passe, et le contrôle « autre UID » ne porte plus sur lui.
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
mod backoff;
mod client;
mod content;
mod event;
mod name;
mod output;
mod reference;
mod stream;

pub use adapter::{CotAdapter, CotInput, CotLimits, QueueFull, Refusals};
pub use client::{
    ClientFailure, ClientIdentity, ClientStatus, ConfigError, ConnectionState, CotClient,
    CotClientConfig,
};
pub use content::{
    Altitude, ConnectionId, CotObservation, CotType, DecodeError, Field, FieldError, Latitude,
    Longitude, Precision, MAX_CONTENT_LEN,
};
pub use event::{Attribute, EventError};
pub use name::{AreaError, EntityArea, Uid};
pub use output::{CotOutput, PublicationCounts};
pub use stream::{CotStream, Refusal, StreamError, MAX_EVENT_LEN};
