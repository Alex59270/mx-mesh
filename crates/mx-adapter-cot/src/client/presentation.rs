//! L'événement qui présente le client au serveur.

use std::time::SystemTime;

use mx_core::UnixMillis;
use quick_xml::escape::escape;

use crate::event::date_time;
use crate::Uid;

/// Durée de vie de l'événement : une minute.
const STALE_MS: u64 = 60_000;

/// Nom sous lequel le client se présente, `uid` et `callsign` de l'événement.
#[derive(Debug)]
pub(super) struct Presentation(Uid);

impl Presentation {
    /// `None` si `name` n'a pas 1 à 64 octets, n'est fait que de blancs ou porte un caractère de
    /// contrôle ou que XML interdit.
    pub(super) fn new(name: &str) -> Option<Self> {
        let forbidden = |c: char| c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}');
        if name.chars().all(char::is_whitespace) || name.chars().any(forbidden) {
            return None;
        }
        Uid::new(name).ok().map(Self)
    }

    /// L'événement daté de `now`, périmé une minute plus tard.
    pub(super) fn event(&self, now: UnixMillis) -> String {
        let name = escape(self.0.as_str());
        let time = date_time(now.0);
        let stale = date_time(now.0.saturating_add(STALE_MS));
        // Un message de service à 0°, 0° : le serveur ouvre la réception sans qu'une unité
        // paraisse sur la carte.
        format!(
            "<event version=\"2.0\" uid=\"{name}\" type=\"t-x-takp-q\" time=\"{time}\" \
             start=\"{time}\" stale=\"{stale}\" how=\"m-g\">\
             <point lat=\"0\" lon=\"0\" hae=\"9999999.0\" ce=\"9999999.0\" le=\"9999999.0\"/>\
             <detail><contact callsign=\"{name}\"/></detail></event>"
        )
    }
}

/// L'heure murale de `now`, 1970 pour un instant antérieur.
pub(super) fn wall_millis(now: SystemTime) -> UnixMillis {
    let since = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    UnixMillis(u64::try_from(since.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use mx_ports::Adapter;
    use mx_store_mem::MemStore;

    use super::*;
    use crate::{ConnectionId, CotAdapter, CotLimits, CotStream, EntityArea};

    /// 2023-11-14T22:13:20.123Z.
    const NOW: UnixMillis = UnixMillis(1_700_000_000_123);

    fn event(name: &str) -> String {
        Presentation::new(name).expect("nom").event(NOW)
    }

    #[test]
    fn the_event_is_a_service_message_at_no_position_stale_after_one_minute() {
        assert_eq!(
            event("mx-1"),
            "<event version=\"2.0\" uid=\"mx-1\" type=\"t-x-takp-q\" \
             time=\"2023-11-14T22:13:20.123Z\" start=\"2023-11-14T22:13:20.123Z\" \
             stale=\"2023-11-14T22:14:20.123Z\" how=\"m-g\">\
             <point lat=\"0\" lon=\"0\" hae=\"9999999.0\" ce=\"9999999.0\" le=\"9999999.0\"/>\
             <detail><contact callsign=\"mx-1\"/></detail></event>"
        );
    }

    #[test]
    fn the_name_is_escaped_in_both_attributes() {
        let event = event("a<b>c&d\"e'f");
        let escaped = "a&lt;b&gt;c&amp;d&quot;e&apos;f";
        assert!(event.contains(&format!("uid=\"{escaped}\"")), "{event}");
        assert!(
            event.contains(&format!("callsign=\"{escaped}\"")),
            "{event}"
        );
    }

    #[test]
    fn our_own_event_sent_back_is_read_and_dropped_as_a_service_message() {
        let connection = ConnectionId::new("tak").expect("connexion");
        let name = "poste <1> & 'é'";
        let read = CotStream::new(connection).push(event(name).as_bytes());
        let [Ok(observation)] = read.as_slice() else {
            panic!("{read:?}");
        };
        assert_eq!(observation.uid.as_str(), name);
        assert_eq!(observation.cot_type.as_str(), "t-x-takp-q");
        assert_eq!(
            (observation.hae, observation.ce, observation.le),
            (None, None, None)
        );
        let area = EntityArea::new("t1", "c42").expect("espace");
        let clock = || NOW;
        let mut adapter = CotAdapter::new(area, clock, CotLimits::default(), &MemStore::new())
            .expect("adaptateur");
        let input = adapter.input();
        input.offer(observation.clone()).expect("file");
        assert_eq!(adapter.poll_write(), None);
        assert_eq!(input.refusals().service, 1);
    }

    #[test]
    fn a_wall_clock_before_1970_reads_as_1970() {
        let epoch = SystemTime::UNIX_EPOCH;
        for (now, millis) in [
            (epoch - Duration::from_secs(1), 0),
            (epoch, 0),
            (epoch + Duration::from_micros(1_999), 1),
            (
                epoch + Duration::from_secs(1_700_000_000),
                1_700_000_000_000,
            ),
        ] {
            assert_eq!(wall_millis(now), UnixMillis(millis));
        }
    }
}
