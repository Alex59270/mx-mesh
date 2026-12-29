//! Sections `[transport.encryption]` et `[link]`, jugées sans lire aucun fichier.

use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;

use matrix::mx_core::NodeId;
use mx_crypto_link::{KeyId, LinkBudget, Reason, AEAD_OVERHEAD};
use mx_transport_udp::DEFAULT_PAYLOAD;
use serde::Deserialize;

use crate::hex;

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

#[derive(Deserialize)]
#[serde(
    deny_unknown_fields,
    expecting = "une seule table [link], un seul voisin"
)]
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
        "`transport.encryption.mode` absent : choisir \"aead_psk\" (clé partagée) ou \
         \"external\" (chiffrement assuré ailleurs, avec `reason`)"
    )]
    NoMode,
    #[error("`transport.encryption.mode` : \"noise\" n'est pas encore proposé par `mx-node`")]
    NoiseNotShipped,
    #[error("`transport.encryption.mode` inconnu : \"aead_psk\" ou \"external\"")]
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

fn required<T>(value: Option<T>, field: &'static str) -> Result<T, LinkSettingError> {
    value.ok_or(LinkSettingError::Missing(field))
}

pub(crate) fn choice(transport: TransportSection) -> Result<Choice, LinkSettingError> {
    let section = transport.encryption.unwrap_or_default();
    match section.mode.as_deref() {
        None => Err(LinkSettingError::NoMode),
        Some("noise") => Err(LinkSettingError::NoiseNotShipped),
        Some("aead_psk") => {
            if section.reason.is_some() {
                return Err(LinkSettingError::Foreign(REASON));
            }
            let key_id = required(section.key_id, KEY_ID)?;
            Ok(Choice::AeadPsk {
                key_file: required(section.key_file, KEY_FILE)?,
                key_id: KeyId::try_from(key_id).map_err(|_| LinkSettingError::KeyId)?,
                epoch_file: required(section.epoch_file, EPOCH_FILE)?,
            })
        }
        Some("external") => {
            let foreign = [
                (section.key_file.is_some(), KEY_FILE),
                (section.key_id.is_some(), KEY_ID),
                (section.epoch_file.is_some(), EPOCH_FILE),
            ];
            if let Some((_, field)) = foreign.into_iter().find(|(given, _)| *given) {
                return Err(LinkSettingError::Foreign(field));
            }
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

/// Vrai si aucun voisin ne peut recevoir à `remote`. La diffusion d'un sous-réseau, qui demande
/// son masque, n'est pas vue.
fn cannot_reach(listen: SocketAddr, remote: SocketAddr) -> bool {
    let canonical = |address: SocketAddr| (address.ip().to_canonical(), address.port());
    let (ip, port) = canonical(remote);
    let broadcast = matches!(ip, IpAddr::V4(ip) if ip.is_broadcast());
    canonical(listen) == (ip, port)
        || port == 0
        || ip.is_unspecified()
        || ip.is_multicast()
        || broadcast
}

pub(crate) fn addresses(link: Option<LinkSection>) -> Result<Addresses, LinkSettingError> {
    let link = required(link, "link.neighbor")?;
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
