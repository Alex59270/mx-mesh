//! Place d'une trame mx dans un datagramme Zenoh. Calcul propre à ce crate, isolé ici.

use std::net::IpAddr;

/// MTU d'un lien, en octets, en-têtes IP compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Mtu(pub u16);

/// Taille maximale d'une trame mx sur un lien, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct LinkBudget(pub usize);

/// Budget sous lequel un lien ne s'ouvre pas.
pub const MIN_BUDGET: LinkBudget = LinkBudget(200);

/// Taille d'un datagramme en octets, en-têtes IP et UDP non compris.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct UdpPayload(pub u16);

/// En-tête que Zenoh ajoute à une trame, en octets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ZenohHeader(pub usize);

/// Charge UDP d'un lien sans MTU déclaré : 1 280 o moins les en-têtes IPv6 et UDP.
pub const DEFAULT_PAYLOAD: UdpPayload = UdpPayload(1_232);

/// Plus grande charge UDP demandée à Zenoh : la plus petite de ses limites selon le système
/// (8 192 o hors Linux, macOS et Windows), au-delà de laquelle il fragmenterait.
pub const MAX_PAYLOAD: UdpPayload = UdpPayload(8_192);

/// Le MTU et l'en-tête Zenoh d'un lien dont le budget reste sous [`MIN_BUDGET`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "budget mx sous {min} o : charge UDP {payload} o, en-tête Zenoh {header} o",
    min = MIN_BUDGET.0,
    payload = .payload.0,
    header = .header.0
)]
#[non_exhaustive]
pub struct BudgetTooSmall {
    pub payload: UdpPayload,
    pub header: ZenohHeader,
}

/// En-tête Zenoh au pire cas, hors texte de la clé : trame 1, numéro de séquence 4, message 1,
/// identifiant de clé 1, longueur de la clé 1 (clé de moins de 128 o), publication 1, longueur de
/// la trame 2 (de 128 à 16 383 o). La clé est comptée en texte, sa forme la plus grande, alors que
/// deux bouts de ce crate font partir un identifiant déclaré.
const ZENOH_HEADER_BUT_KEY: usize = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Sizes {
    /// Plus grand datagramme émis.
    pub(crate) payload: UdpPayload,
    pub(crate) budget: LinkBudget,
}

pub(crate) fn sizes(mtu: Option<Mtu>, ip: IpAddr, key_len: usize) -> Result<Sizes, BudgetTooSmall> {
    let payload = match mtu {
        None => DEFAULT_PAYLOAD,
        Some(Mtu(mtu)) => {
            let headers = if ip.to_canonical().is_ipv4() { 28 } else { 48 };
            UdpPayload(mtu.saturating_sub(headers).min(MAX_PAYLOAD.0))
        }
    };
    let header = key_len.saturating_add(ZENOH_HEADER_BUT_KEY);
    let budget = usize::from(payload.0).saturating_sub(header);
    if budget < MIN_BUDGET.0 {
        return Err(BudgetTooSmall {
            payload,
            header: ZenohHeader(header),
        });
    }
    Ok(Sizes {
        payload,
        budget: LinkBudget(budget),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const V4: &str = "192.0.2.1";
    const V6: &str = "2001:db8::1";
    const MAPPED: &str = "::ffff:192.0.2.1";

    fn of(mtu: Option<u16>, ip: &str, key_len: usize) -> Result<(u16, usize), (usize, usize)> {
        sizes(mtu.map(Mtu), ip.parse().expect("adresse"), key_len)
            .map(|s| (s.payload.0, s.budget.0))
            .map_err(|e| (usize::from(e.payload.0), e.header.0))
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
                proptest::prop_assert!(budget >= MIN_BUDGET.0);
                proptest::prop_assert_eq!(budget + 11 + key_len, usize::from(payload));
                proptest::prop_assert!(payload < mtu);
            }
        }
    }
}
