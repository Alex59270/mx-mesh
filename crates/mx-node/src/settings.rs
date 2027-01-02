//! Sections `[transport.encryption]` et `[link]`, jugées sans lire aucun fichier.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use matrix::mx_core::NodeId;
use mx_crypto_link::{KeyId, LinkBudget, Reason, AEAD_OVERHEAD, NOISE_OVERHEAD};
use mx_transport_udp::DEFAULT_PAYLOAD;
use serde::de::value::MapAccessDeserializer;
use serde::de::{Deserializer, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

use crate::hex;
use crate::LinkRank;

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TransportSection {
    encryption: Option<EncryptionSection>,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct EncryptionSection {
    mode: Option<String>,
    key_file: Option<PathBuf>,
    key_id: Option<u8>,
    epoch_file: Option<PathBuf>,
    reason: Option<String>,
}

/// `link`, écrit comme une table `[link]` ou comme des tables `[[link]]`.
pub(crate) enum LinkList {
    Table(LinkSection),
    List(Vec<LinkSection>),
}

// Un `enum` `untagged` perdrait le nom d'une clé inconnue.
impl<'de> Deserialize<'de> for LinkList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(LinkVisitor)
    }
}

struct LinkVisitor;

impl<'de> Visitor<'de> for LinkVisitor {
    type Value = LinkList;

    fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("une table [link] ou des tables [[link]]")
    }

    fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<LinkList, A::Error> {
        LinkSection::deserialize(MapAccessDeserializer::new(map)).map(LinkList::Table)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut list: A) -> Result<LinkList, A::Error> {
        let mut links = Vec::new();
        while let Some(link) = list.next_element()? {
            links.push(link);
        }
        Ok(LinkList::List(links))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, expecting = "une table de lien")]
pub(crate) struct LinkSection {
    neighbor: Option<String>,
    listen: Option<String>,
    remote: Option<String>,
}

/// Réglage de lien refusé. Aucune valeur écrite n'est recopiée.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum LinkSettingError {
    #[error(
        "`transport.encryption.mode` absent : choisir \"noise\" (session chiffrée, clé de lien \
         neuve à chaque démarrage), \"aead_psk\" (clé partagée) ou \"external\" (chiffrement \
         assuré ailleurs, avec `reason`)"
    )]
    NoMode,
    #[error("`transport.encryption.mode` inconnu : \"noise\", \"aead_psk\" ou \"external\"")]
    UnknownMode,
    #[error("réglage `{0}` manquant")]
    Missing(&'static str),
    #[error("réglage `{0}` sans objet dans ce mode")]
    Foreign(&'static str),
    #[error("`transport.encryption.reason` est vide")]
    BlankReason,
    #[error("`transport.encryption.key_id` hors de 0 à 15")]
    KeyId,
    #[error("`link.neighbor` : 64 chiffres hexadécimaux en minuscules sont attendus")]
    Neighbor,
    #[error(
        "`link.neighbor` est tout à zéro : y mettre la clé publique du voisin, que `mx-node \
         check` affiche sur sa machine"
    )]
    ZeroNeighbor,
    #[error(
        "`link.remote` : rien ne peut y être envoyé au voisin (égale à `link.listen`, adresse \
         nulle, de diffusion ou de groupe, ou port 0) : donner l'adresse et le port où le voisin \
         écoute"
    )]
    Remote,
    #[error("`link.neighbor` est la clé de ce nœud : donner celle du voisin")]
    SelfNeighbor,
    #[error("`[[link]]` : aucun lien, il en faut au moins un")]
    NoLink,
    #[error("`link.neighbor` : même voisin que le lien {0}")]
    DuplicateNeighbor(LinkRank),
    #[error("`link.remote` : même adresse que celui du lien {0}")]
    DuplicateRemote(LinkRank),
    #[error("`link.remote` : c'est l'adresse d'écoute du lien {0}")]
    RemoteIsListen(LinkRank),
    #[error(
        "`link.listen` : même port que celui du lien {0} ; un port d'écoute par voisin, une \
         adresse nulle prenant toutes celles de la machine"
    )]
    DuplicateListen(LinkRank),
    #[error("`{0}` : une adresse `IP:port` est attendue")]
    Address(&'static str),
    #[error("`link.listen` et `link.remote` : deux adresses IPv4 ou deux adresses IPv6")]
    Families,
    #[error("`matrix.transport.frame_bytes` dépasse le budget du lien, {} o", .budget.0)]
    FrameBytes { budget: LinkBudget },
}

/// Mode de chiffrement choisi.
#[derive(Debug)]
pub(crate) enum Choice {
    Noise,
    AeadPsk {
        key_file: PathBuf,
        key_id: KeyId,
        epoch_file: PathBuf,
    },
    External {
        reason: Reason,
    },
}

impl Choice {
    /// Octets d'une trame mx sur un lien ouvert dans ce mode.
    pub(crate) fn budget(&self) -> usize {
        match self {
            Self::Noise => DEFAULT_PAYLOAD - NOISE_OVERHEAD.0,
            Self::AeadPsk { .. } => DEFAULT_PAYLOAD - AEAD_OVERHEAD.0,
            Self::External { .. } => DEFAULT_PAYLOAD,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Addresses {
    pub(crate) neighbor: NodeId,
    pub(crate) listen: SocketAddr,
    pub(crate) remote: SocketAddr,
}

const KEY_FILE: &str = "transport.encryption.key_file";
const KEY_ID: &str = "transport.encryption.key_id";
const EPOCH_FILE: &str = "transport.encryption.epoch_file";
const REASON: &str = "transport.encryption.reason";

/// Refuse le premier des réglages donnés.
fn without(settings: &[(bool, &'static str)]) -> Result<(), LinkSettingError> {
    match settings.iter().find(|(given, _)| *given) {
        Some((_, field)) => Err(LinkSettingError::Foreign(field)),
        None => Ok(()),
    }
}

fn required<T>(value: Option<T>, field: &'static str) -> Result<T, LinkSettingError> {
    value.ok_or(LinkSettingError::Missing(field))
}

pub(crate) fn choice(transport: TransportSection) -> Result<Choice, LinkSettingError> {
    let section = transport.encryption.unwrap_or_default();
    match section.mode.as_deref() {
        None => Err(LinkSettingError::NoMode),
        Some("noise") => {
            without(&[
                (section.key_file.is_some(), KEY_FILE),
                (section.key_id.is_some(), KEY_ID),
                (section.epoch_file.is_some(), EPOCH_FILE),
                (section.reason.is_some(), REASON),
            ])?;
            Ok(Choice::Noise)
        }
        Some("aead_psk") => {
            without(&[(section.reason.is_some(), REASON)])?;
            let key_id = required(section.key_id, KEY_ID)?;
            Ok(Choice::AeadPsk {
                key_file: required(section.key_file, KEY_FILE)?,
                key_id: KeyId::try_from(key_id).map_err(|_| LinkSettingError::KeyId)?,
                epoch_file: required(section.epoch_file, EPOCH_FILE)?,
            })
        }
        Some("external") => {
            without(&[
                (section.key_file.is_some(), KEY_FILE),
                (section.key_id.is_some(), KEY_ID),
                (section.epoch_file.is_some(), EPOCH_FILE),
            ])?;
            let reason = required(section.reason, REASON)?;
            Ok(Choice::External {
                reason: Reason::parse(&reason).map_err(|_| LinkSettingError::BlankReason)?,
            })
        }
        Some(_) => Err(LinkSettingError::UnknownMode),
    }
}

fn address(value: Option<String>, field: &'static str) -> Result<SocketAddr, LinkSettingError> {
    required(value, field)?
        .parse()
        .map_err(|_| LinkSettingError::Address(field))
}

/// Une IPv4 écrite en IPv6 est comparée à son IPv4.
fn canonical(address: SocketAddr) -> (IpAddr, u16) {
    (address.ip().to_canonical(), address.port())
}

/// Vrai si aucun voisin ne peut recevoir à `remote`. La diffusion d'un sous-réseau, qui demande
/// son masque, n'est pas vue.
fn cannot_reach(listen: SocketAddr, remote: SocketAddr) -> bool {
    let (ip, port) = canonical(remote);
    let broadcast = matches!(ip, IpAddr::V4(ip) if ip.is_broadcast());
    canonical(listen) == (ip, port)
        || port == 0
        || ip.is_unspecified()
        || ip.is_multicast()
        || broadcast
}

/// Vrai si les deux écoutes ne peuvent pas être ouvertes ensemble : même port, le port 0 à part,
/// sur la même adresse ou sur une adresse nulle.
fn same_port(one: SocketAddr, other: SocketAddr) -> bool {
    let ((one, port), (other, its_port)) = (canonical(one), canonical(other));
    port != 0
        && port == its_port
        && (one == other || one.is_unspecified() || other.is_unspecified())
}

fn one_link(link: LinkSection) -> Result<Addresses, LinkSettingError> {
    let neighbor = required(link.neighbor, "link.neighbor")?;
    let neighbor = hex::decode(&neighbor)
        .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
        .ok_or(LinkSettingError::Neighbor)?;
    if neighbor == [0; 32] {
        return Err(LinkSettingError::ZeroNeighbor);
    }
    let listen = address(link.listen, "link.listen")?;
    let remote = address(link.remote, "link.remote")?;
    if cannot_reach(listen, remote) {
        return Err(LinkSettingError::Remote);
    }
    if listen.is_ipv4() != remote.is_ipv4() {
        return Err(LinkSettingError::Families);
    }
    Ok(Addresses {
        neighbor: NodeId(neighbor),
        listen,
        remote,
    })
}

fn against_earlier(earlier: &[Addresses], link: &Addresses) -> Result<(), LinkSettingError> {
    for (other, rank) in earlier.iter().zip(1..) {
        let rank = LinkRank(rank);
        if other.neighbor == link.neighbor {
            return Err(LinkSettingError::DuplicateNeighbor(rank));
        }
        if canonical(other.remote) == canonical(link.remote) {
            return Err(LinkSettingError::DuplicateRemote(rank));
        }
        if same_port(other.listen, link.listen) {
            return Err(LinkSettingError::DuplicateListen(rank));
        }
    }
    Ok(())
}

/// Les liens lus, au moins un, et comment ils étaient écrits.
pub(crate) struct Links {
    pub(crate) addresses: Vec<Addresses>,
    listed: bool,
}

/// Un refus, avec le rang du lien quand ils sont écrits en liste.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Refused {
    pub(crate) rank: Option<LinkRank>,
    pub(crate) fault: LinkSettingError,
}

impl Links {
    /// `fault` au lien `index`, à partir de 0.
    pub(crate) fn refused(&self, index: usize, fault: LinkSettingError) -> Refused {
        Refused {
            rank: self.listed.then_some(LinkRank(index.saturating_add(1))),
            fault,
        }
    }
}

pub(crate) fn links(link: Option<LinkList>) -> Result<Links, Refused> {
    let whole = |fault| Refused { rank: None, fault };
    let link = required(link, "link.neighbor").map_err(whole)?;
    let (sections, listed) = match link {
        LinkList::Table(section) => (vec![section], false),
        LinkList::List(sections) => (sections, true),
    };
    if sections.is_empty() {
        return Err(whole(LinkSettingError::NoLink));
    }
    let mut links = Links {
        addresses: Vec::with_capacity(sections.len()),
        listed,
    };
    for (index, section) in sections.into_iter().enumerate() {
        let link = one_link(section)
            .and_then(|link| against_earlier(&links.addresses, &link).map(|()| link))
            .map_err(|fault| links.refused(index, fault))?;
        links.addresses.push(link);
    }
    // Contre toutes les écoutes, des liens écrits après compris ; la sienne est déjà refusée.
    for (index, link) in links.addresses.iter().enumerate() {
        let listening = links
            .addresses
            .iter()
            .position(|other| canonical(other.listen) == canonical(link.remote));
        if let Some(other) = listening {
            let fault = LinkSettingError::RemoteIsListen(LinkRank(other.saturating_add(1)));
            return Err(links.refused(index, fault));
        }
    }
    Ok(links)
}
