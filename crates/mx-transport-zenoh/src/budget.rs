//! Place d'une trame mx dans un paquet : les en-têtes du protocole de transport et de Zenoh.

use std::net::IpAddr;

use mx_transport_udp::{ip_udp_headers, mx_budget, BudgetTooSmall, LinkBudget, Mtu, Overhead};

use crate::Protocol;

/// Taille d'un datagramme en octets, en-têtes IP et UDP non compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UdpPayload(pub u16);

/// Charge UDP d'un lien sans MTU déclaré : 1 280 o moins les en-têtes IPv6 et UDP.
pub const DEFAULT_PAYLOAD: UdpPayload = UdpPayload(1_232);

/// Plus grande charge UDP demandée à Zenoh : la plus petite de ses limites selon le système
/// (8 192 o hors Linux, macOS et Windows), au-delà de laquelle il fragmenterait. Plafonne aussi le
/// lot d'un lien TCP ou QUIC.
pub const MAX_PAYLOAD: UdpPayload = UdpPayload(8_192);

/// En-tête Zenoh au pire cas, hors texte de la clé : trame 1, numéro de séquence 4, message 1,
/// identifiant de clé 1, longueur de la clé 1 (clé de moins de 128 o), publication 1, longueur de
/// la trame 2 (de 128 à 16 383 o). La clé est comptée en texte, sa forme la plus grande, alors que
/// deux bouts de ce crate font partir un identifiant déclaré.
const ZENOH_HEADER_BUT_KEY: usize = 11;

/// En-tête TCP avec ses horodatages ; son en-tête IP vient en plus.
const TCP_HEADER: u16 = 32;

const UDP_HEADER: u16 = 8;

/// Ce que QUIC ajoute à un lot de Zenoh dans un datagramme, hors accusés joints : en-tête court 1,
/// identifiant de connexion 8, numéro de paquet 4, étiquette d'authentification 16, trame de flux
/// (type 1, identifiant 1, position 8, longueur 2). Les en-têtes IP et UDP viennent en plus. Sous
/// pertes, un accusé joint peut faire dépasser cette réserve.
const QUIC_HEADER: u16 = 41;

/// Sur un flux, Zenoh fait précéder chaque lot de sa longueur.
const STREAM_PREFIX: u16 = 2;

/// Plus grand lot émis par Zenoh, préfixe de longueur d'un flux compris. En UDP, c'est la charge
/// du datagramme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BatchSize(pub(crate) u16);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sizes {
    pub(crate) batch: BatchSize,
    pub(crate) budget: LinkBudget,
}

/// L'erreur porte le MTU déclaré, et pour en-têtes ceux d'IP, du protocole et de Zenoh.
pub(crate) fn sizes(
    protocol: Protocol,
    mtu: Option<Mtu>,
    ip: IpAddr,
    key_len: usize,
) -> Result<Sizes, BudgetTooSmall> {
    let ip_udp = ip_udp_headers(ip).0;
    let mtu = mtu.unwrap_or(Mtu(DEFAULT_PAYLOAD.0.saturating_add(ip_udp)));
    let (transport, prefix) = match protocol {
        Protocol::Udp => (ip_udp, 0),
        Protocol::Tcp => (
            ip_udp.saturating_sub(UDP_HEADER).saturating_add(TCP_HEADER),
            STREAM_PREFIX,
        ),
        Protocol::Quic => (ip_udp.saturating_add(QUIC_HEADER), STREAM_PREFIX),
    };
    let zenoh = u16::try_from(key_len.saturating_add(ZENOH_HEADER_BUT_KEY))
        .unwrap_or(u16::MAX)
        .saturating_add(prefix);
    let budget = mx_budget(mtu, Overhead(transport.saturating_add(zenoh)), Overhead(0))?;
    Ok(Sizes {
        batch: BatchSize(mtu.0.saturating_sub(transport).min(MAX_PAYLOAD.0)),
        budget: LinkBudget(
            budget
                .0
                .min(usize::from(MAX_PAYLOAD.0.saturating_sub(zenoh))),
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V4: &str = "192.0.2.1";
    const V6: &str = "2001:db8::1";
    const MAPPED: &str = "::ffff:192.0.2.1";

    /// Charge UDP et budget ; refusé : charge UDP et en-tête Zenoh, IP et UDP retirés des deux.
    fn of(mtu: Option<u16>, ip: &str, key_len: usize) -> Result<(u16, usize), (usize, usize)> {
        let ip: IpAddr = ip.parse().expect("adresse");
        let ip_udp = ip_udp_headers(ip).0;
        sizes(Protocol::Udp, mtu.map(Mtu), ip, key_len)
            .map(|s| (s.batch.0, s.budget.0))
            .map_err(|e| {
                assert_eq!(e.encryption_overhead, Overhead(0));
                (
                    usize::from(e.mtu.0.saturating_sub(ip_udp)),
                    usize::from(e.transport_headers.0 - ip_udp),
                )
            })
    }

    #[test]
    fn without_a_declared_mtu_the_payload_is_1232_less_the_worst_zenoh_header() {
        for ip in [V4, V6] {
            assert_eq!(of(None, ip, 4), Ok((1_232, 1_217)), "{ip}");
        }
        assert_eq!(of(None, V4, 32), Ok((1_232, 1_189)));
    }

    #[test]
    fn a_declared_mtu_loses_the_ip_and_udp_headers() {
        assert_eq!(of(Some(1_500), V4, 4), Ok((1_472, 1_457)));
        assert_eq!(of(Some(1_500), V6, 4), Ok((1_452, 1_437)));
        assert_eq!(of(Some(1_500), MAPPED, 4), Ok((1_472, 1_457)));
    }

    #[test]
    fn a_budget_of_199_is_refused_and_200_is_accepted() {
        assert_eq!(of(Some(243), V4, 4), Ok((215, 200)));
        assert_eq!(of(Some(242), V4, 4), Err((214, 15)));
        assert_eq!(of(Some(243), V4, 5), Err((215, 16)));
        assert_eq!(of(Some(0), V6, 4), Err((0, 15)));
    }

    /// Taille de lot et budget d'un lien TCP ou QUIC ; refusé : total des en-têtes, IP compris.
    fn stream(protocol: Protocol, mtu: Option<u16>, ip: &str) -> Result<(u16, usize), usize> {
        let ip: IpAddr = ip.parse().expect("adresse");
        sizes(protocol, mtu.map(Mtu), ip, 4)
            .map(|s| (s.batch.0, s.budget.0))
            .map_err(|e| usize::from(e.transport_headers.0))
    }

    #[test]
    fn a_tcp_link_reserves_its_header_and_the_length_prefix() {
        assert_eq!(stream(Protocol::Tcp, None, V4), Ok((1_208, 1_191)));
        assert_eq!(stream(Protocol::Tcp, None, V6), Ok((1_208, 1_191)));
        assert_eq!(stream(Protocol::Tcp, Some(1_500), V4), Ok((1_448, 1_431)));
        assert_eq!(stream(Protocol::Tcp, Some(1_500), V6), Ok((1_428, 1_411)));
        assert_eq!(stream(Protocol::Tcp, Some(268), V4), Err(69));
    }

    #[test]
    fn a_quic_link_reserves_its_packet_and_the_length_prefix() {
        assert_eq!(stream(Protocol::Quic, None, V4), Ok((1_191, 1_174)));
        assert_eq!(stream(Protocol::Quic, None, V6), Ok((1_191, 1_174)));
        assert_eq!(stream(Protocol::Quic, Some(1_500), V4), Ok((1_431, 1_414)));
        assert_eq!(stream(Protocol::Quic, Some(1_500), V6), Ok((1_411, 1_394)));
        assert_eq!(stream(Protocol::Quic, Some(285), V4), Err(86));
    }

    #[test]
    fn a_jumbo_mtu_is_capped_on_a_stream_too() {
        for protocol in [Protocol::Tcp, Protocol::Quic] {
            assert_eq!(stream(protocol, Some(u16::MAX), V4), Ok((8_192, 8_175)));
        }
    }

    #[test]
    fn a_jumbo_mtu_is_capped_at_what_zenoh_sends_in_one_datagram() {
        assert_eq!(of(Some(8_220), V4, 4), Ok((8_192, 8_177)));
        assert_eq!(of(Some(u16::MAX), V4, 4), Ok((8_192, 8_177)));
    }

    proptest::proptest! {
        #[test]
        fn an_opened_link_fits_a_full_frame_in_its_payload(
            mtu in proptest::num::u16::ANY,
            key_len in 1_usize..=32,
            v6 in proptest::bool::ANY,
        ) {
            let ip = if v6 { V6 } else { V4 };
            if let Ok((payload, budget)) = of(Some(mtu), ip, key_len) {
                proptest::prop_assert!(budget >= mx_transport_udp::MIN_BUDGET.0);
                proptest::prop_assert_eq!(budget + 11 + key_len, usize::from(payload));
                proptest::prop_assert!(payload < mtu);
            }
        }
    }
}
