//! Adaptateur Cursor-on-Target : client TLS d'un serveur CoT, lecture d'un flux d'événements XML,
//! nom d'entité tiré d'un UID, contenu des observations, réception par le nœud et, sur réglage,
//! publication vers le serveur (voir « Publication »).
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
//! - Le silence ne regarde que ce qui est reçu : un client qui publie vers un serveur qui ne
//!   renvoie rien se reconnecte aussi à chaque délai, et renvoie alors tous ses objets à publier
//!   non expirés.
//! - Pendant l'absence d'une telle coupure, un événement émis par le serveur est perdu s'il ne le
//!   renvoie pas à la connexion. Côté publication, les valeurs intermédiaires et les objets qui
//!   expirent pendant l'absence ne partent pas ; la dernière valeur des autres part au retour.
//! - Quand le client ferme (arrêt, flux refusé, silence), il tente une fois d'envoyer
//!   `close_notify`.
//! - Après un essai raté ou une connexion finie, nouvel essai après 1 s, puis le double à chaque
//!   fois, 60 s au plus. Seuls ramènent à 1 s un événement lisible et une fin par silence
//!   ([`ClientFailure::Silent`]), qui n'arrive qu'après la négociation ; la connexion seule n'y
//!   suffit pas.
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
//!   pas, l'événement est gardé et réessayé à la première pause de la réception, ou au bout d'une
//!   seconde si les données arrivent sans pause. Rien ne dit à l'hôte qu'il est parti.
//!
//! # Publication
//!
//! Désactivée par défaut. Pour l'activer, la sortie de l'adaptateur se donne au client, après la
//! présentation : `config.with_presentation(nom)?.with_publication(adapter.output())?`. Sans
//! présentation, [`ConfigError::PublicationWithoutPresentation`]. Plusieurs clients peuvent
//! prendre la sortie d'un même adaptateur : chacun garde son état d'envoi.
//!
//! **Identifiant de connexion.** Il désigne le serveur, et non le nœud : tous les nœuds reliés
//! au même serveur lui donnent le même [`ConnectionId`], deux serveurs différents en ont deux
//! différents. mx ne détecte pas une erreur de ce réglage : deux serveurs au même identifiant ne
//! s'échangent rien, un serveur sous deux identifiants reçoit des doublons.
//!
//! **Ce qui part.** La dernière valeur de tout objet CoT lisible de l'espace, reçu par ce nœud
//! ou par un autre, publié sous le nom de son UID, sauf :
//!
//! - l'objet laissé de côté à la borne d'UID suivis ([`CotLimits::tracked_uids`]) ;
//! - l'objet retiré par [`CotOutput::retract`], jusqu'à sa valeur suivante ;
//! - l'objet dont la connexion d'origine est celle du client ;
//! - un type autre qu'une position ou un repère (`a-…`, `b-m-p`, `b-m-p-…`) ;
//! - un `stale` atteint, ou un `time` à plus de 10 minutes dans le futur, jugés à l'envoi avec
//!   l'heure du système, et non celle de l'adaptateur ;
//! - un UID ou un type avec un caractère que XML interdit.
//!
//! Un objet écarté à l'envoi, par exemple pour un `time` trop en avance, n'est rejugé qu'à sa
//! mise à jour suivante ou à la connexion suivante.
//!
//! **Contenu à l'UID d'un autre objet.** Un contenu publié sous un nom que son UID ne donne pas
//! est ignoré : la dernière valeur à publier sous ce nom reste, et part encore à chaque connexion
//! jusqu'à son `stale`. Elle reste même si son auteur est ensuite révoqué, ou perd son droit
//! d'écriture, tant que le contenu ignoré couvre le nom : le nœud ne rend alors aucun `Retract`.
//!
//! **Retrait.** Après une révocation, un objet peut n'avoir plus de valeur. Le nœud le dit à
//! l'hôte par `Action::Retract`, pas à l'adaptateur : l'hôte qui publie **doit** appeler
//! [`CotOutput::retract`] à chacun, y compris ceux que portent `NodeError::Storage` et
//! `Node::shutdown`. Sans cet appel, l'objet est renvoyé à chaque connexion jusqu'à son `stale`.
//! Le nœud ne rend un `Retract` que si le nom est encore sans valeur à la fin du pas.
//!
//! ```no_run
//! use matrix::{Action, HostTime, Node, NodeError, Notice};
//! use matrix::ports::{Store, Transport};
//! use mx_adapter_cot::{CotAdapter, CotOutput};
//! # use matrix::mx_core::UnixMillis;
//!
//! fn step<T: Transport, S: Store>(
//!     node: &mut Node<CotAdapter<fn() -> UnixMillis>, T, S>,
//!     output: &CotOutput,
//!     now: HostTime,
//! ) -> Result<(), NodeError> {
//!     for notice in node.step(now)? {
//!         if let Notice::Action(Action::Retract(name)) = &notice {
//!             output.retract(name);
//!         }
//!         // Le reste des avis, comme d'habitude.
//!     }
//!     Ok(())
//! }
//! ```
//!
//! **Boucles.** Pour chaque UID, le client retient le plus grand `time` reçu de son serveur, dès
//! la lecture et même si l'observation est ensuite refusée ou perdue, ou envoyé à ce serveur, et
//! ne publie qu'un `time` strictement plus grand. Un `time` reçu à plus de 10 minutes dans le
//! futur ne compte pas. Cette mémoire vaut pour la connexion en cours ; elle retient au plus
//! [`CotLimits::tracked_uids`] UID, et oublie à la borne celui dont le `stale` est le plus
//! ancien.
//!
//! **Connexion.** La présentation part la première, puis la dernière valeur de chaque objet à
//! publier non expiré, dans l'ordre des noms, puis les changements. Pendant une coupure, seule la
//! dernière valeur de chaque objet est gardée. L'événement en cours à la coupure est perdu ; la
//! connexion suivante renvoie la valeur alors présente.
//!
//! **Événement émis.** `version` 2.0, `uid`, `type`, `time` d'origine, repris dans `start`,
//! `stale` d'origine, `how="h-g-i-g-o"`, `<point>` et `<contact callsign>` égal à l'UID. Les
//! nombres sont écrits en décimal exact ; un `hae`, `ce` ou `le` absent vaut `9999999.0`, et la
//! valeur égale à cette marque s'écrit `9999998.999`, relue exacte.
//!
//! **Écriture.** Un événement à la fois, et une écriture sur la socket par lecture au plus. Au
//! calme, un objet publié part dans les 20 ms environ : sur une session ouverte sans rien à
//! écrire, le fil d'un client qui publie se réveille toutes les 20 ms, et non toutes les 250 ms.
//! Après une écriture qui n'a pas tout pris, la suivante attend une pause de la réception, ou
//! une seconde. Un serveur qui ne lit pas ne retient ni la réception, ni le nœud ; l'arrêt
//! attend au plus l'essai en cours, puis l'annonce de fermeture.
//!
//! **Compteurs.** [`ClientStatus::publication`] ([`PublicationCounts`]). « Publié » veut dire
//! écrit sur la socket, pas reçu.
//!
//! **Limites.** Un doublon, même UID et même `time`, peut atteindre le serveur après un
//! redémarrage, une reconnexion, une coupure du réseau mx, quand deux nœuds publient vers le
//! même serveur, ou quand la mémoire déborde. Il peut remplacer sur la carte l'indicatif et les
//! détails par l'UID, jusqu'à l'événement suivant de la source. Un nœud resté coupé peut envoyer
//! une position plus ancienne que celle du serveur. mx n'envoie pas de suppression : un serveur
//! qui a déjà reçu un objet, retiré ensuite de mx, le garde affiché jusqu'à son `stale`, et un
//! objet supprimé dans TAK reste ailleurs de même. L'effet de ces cas sur un ATAK réel n'est pas
//! connu.
//!
//! **Après un redémarrage du nœud.** [`CotAdapter::new`] ne tire du journal que les références
//! de la réception : aucun objet ne part avant le premier `Node::step`. Ce pas republie chaque
//! valeur du journal que le registre admet, donc sans celles qu'une révocation, un retrait du
//! droit d'écriture ou l'expiration d'un enrôlement écarte, et ce sont elles qui partent. Avec
//! `Engine`, de même à la première sortie réussie, dont l'hôte passe les `Action::Publish` à
//! `Adapter::publish`. La borne des références ([`CotLimits::tracked_uids`], 1 024 par défaut)
//! compte aussi les objets écartés, donc un objet admis peut manquer à ce démarrage (limite
//! antérieure à #591) : après une révocation, le nœud ayant enlevé leurs observations de son
//! journal (retrait qui ne compte qu'une fois validé sur disque), il part au démarrage suivant si
//! la place suffit alors ; sous un retrait du droit d'écriture ou une expiration d'enrôlement,
//! elles y restent, et il peut manquer encore jusqu'à leur `stale`.
//!
//! **Objet absent après un redémarrage.** Le journal ne garde qu'une observation par objet. Une
//! observation valide, plus ancienne qu'une autre écartée et reçue après elle, n'y entre pas tant
//! que l'écartée y reste. Sous un retrait du droit d'écriture ou une expiration d'enrôlement,
//! reçue une fois l'autre écartée, elle est publiée mais ne vit qu'en mémoire, et se perd au
//! redémarrage ; reçue avant, elle n'a été ni publiée ni gardée. Sous une révocation, le nœud
//! enlève l'écartée de son journal : la plus ancienne, reçue avant cela, ne revient que d'un
//! voisin qui l'a encore. D'après ce que le nœud sait alors, rien d'écarté ne part, mais l'objet
//! reste absent jusqu'à sa prochaine observation.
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
//! - si la référence de ce nom porte un autre UID, ce qui demande deux UID de même empreinte
//!   ([`Refusals::uid_collision`]) ;
//! - si `time` est antérieur ou égal à la référence, le `time` de l'observation présente. Une
//!   référence à plus de 10 minutes dans le futur ne compte pas ;
//! - si l'UID est nouveau et la borne d'UID atteinte sans référence expirée.
//!
//! Un appel de `poll_write` juge au plus les observations en file à son début : `None` peut
//! vouloir dire que des observations arrivées pendant l'appel attendent encore.
//!
//! Un contenu dont l'UID ne donne pas le nom sous lequel il est publié est ignoré : il ne devient
//! pas la référence, n'efface pas celle qui est suivie, ne prend ni ne libère de place, et compte
//! dans [`Refusals::other_uid`]. L'événement suivant de l'objet est accepté, et son écriture
//! remplace ce contenu chez les voisins.
//!
//! Après un redémarrage, la référence d'avant ce contenu ne revient que si le journal garde
//! encore son observation. `MemStore` et `redb` ne gardent que la dernière `obs` de chaque
//! entité : quand ce contenu est la dernière, il n'y a plus de référence, le premier événement non
//! expiré est accepté, même plus ancien, et rien n'est à publier sous ce nom jusque-là.
//!
//! Une référence expire comme un événement, à son `stale`. Sous la borne, rien n'est oublié : elle
//! continue de compter. À la borne, un nouvel UID, au `publish` (écrit ici ou venu d'un voisin)
//! comme à la relecture du magasin, prend la place de la référence expirée au `stale` le plus
//! ancien, puis au premier nom. Une observation elle-même expirée ne prend la place de personne.
//! L'UID qui a perdu sa place est traité comme inconnu : un de ses événements plus anciens mais
//! non expirés passe.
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
//! [`CotOutput::retract`] ne touche que la publication.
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
pub use event::{date_time, unix_millis, Attribute, EventError};
pub use name::{AreaError, EntityArea, Uid};
pub use output::{CotOutput, PublicationCounts};
pub use stream::{CotStream, Refusal, StreamError, MAX_EVENT_LEN};
