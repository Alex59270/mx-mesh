//! HLC vu par l'API publique de `mx-core` : écriture locale, réception, saturation et dérive
//! (D-008, D-022, D-042).

use mx_core::{Hlc, HlcError, UnixMillis, DEFAULT_MAX_DRIFT_MS};

#[test]
fn first_local_write_takes_the_physical_time_with_counter_zero() {
    let hlc = Hlc::default()
        .local_write(UnixMillis(1_700_000_000_000))
        .unwrap();
    assert_eq!(hlc.to_raw(), 1_700_000_000_000 << 16);
}

/// Temps physique de référence des tests.
const NOW: u64 = 1_700_000_000_000;

/// HLC d'une milliseconde et d'un compteur donnés.
fn hlc(millis: u64, counter: u16) -> Hlc {
    Hlc::from_raw(millis << 16 | u64::from(counter))
}

#[test]
fn local_writes_increase_when_physical_time_stalls_or_recedes() {
    let first = Hlc::default().local_write(UnixMillis(NOW)).unwrap();
    let stalled = first.local_write(UnixMillis(NOW)).unwrap();
    assert_eq!(stalled, hlc(NOW, 1));
    let receded = stalled.local_write(UnixMillis(NOW - 60_000)).unwrap();
    assert_eq!(receded, hlc(NOW, 2));
    let advanced = receded.local_write(UnixMillis(NOW + 1)).unwrap();
    assert_eq!(advanced, hlc(NOW + 1, 0));
}

#[test]
fn saturated_counter_advances_the_millisecond() {
    let mut last = Hlc::default().local_write(UnixMillis(NOW)).unwrap();
    for _ in 0..u16::MAX {
        last = last.local_write(UnixMillis(NOW)).unwrap();
    }
    assert_eq!(last, hlc(NOW, u16::MAX));

    let next = last.local_write(UnixMillis(NOW)).unwrap();
    assert_eq!(next, hlc(NOW + 1, 0));
    // Le temps physique rattrape ensuite l'avance prise.
    let caught_up = next.local_write(UnixMillis(NOW + 1)).unwrap();
    assert_eq!(caught_up, hlc(NOW + 1, 1));
}

#[test]
fn physical_time_of_two_to_the_48_milliseconds_is_refused() {
    let limit = 1 << 48;
    assert_eq!(
        Hlc::default().local_write(UnixMillis(limit)),
        Err(HlcError::PhysicalTimeOutOfRange(UnixMillis(limit)))
    );
    assert_eq!(
        Hlc::default().local_write(UnixMillis(limit - 1)),
        Ok(hlc(limit - 1, 0))
    );
}

#[test]
fn no_successor_to_the_largest_hlc() {
    let largest = Hlc::from_raw(u64::MAX);
    assert_eq!(
        largest.local_write(UnixMillis(NOW)),
        Err(HlcError::Exhausted)
    );
}

#[test]
fn receive_yields_an_hlc_above_both_the_local_and_the_remote_one() {
    let local = hlc(NOW, 7);
    let now = UnixMillis(NOW);
    let drift = DEFAULT_MAX_DRIFT_MS;
    // Reçu en avance : on repart juste après lui.
    assert_eq!(
        local.receive(hlc(NOW + 10, 3), now, drift),
        Ok(hlc(NOW + 10, 4))
    );
    // Reçu en retard : on avance depuis le local.
    assert_eq!(local.receive(hlc(NOW - 10, 9), now, drift), Ok(hlc(NOW, 8)));
    // Temps physique au-delà des deux : compteur à 0.
    assert_eq!(
        local.receive(hlc(NOW - 10, 9), UnixMillis(NOW + 1), drift),
        Ok(hlc(NOW + 1, 0))
    );
    // Compteur reçu saturé : la milliseconde avance.
    assert_eq!(
        local.receive(hlc(NOW, u16::MAX), now, drift),
        Ok(hlc(NOW + 1, 0))
    );
}

#[test]
fn received_hlc_is_accepted_up_to_the_drift_ceiling_and_refused_beyond() {
    assert_eq!(DEFAULT_MAX_DRIFT_MS, 5_000);
    let now = UnixMillis(NOW);
    for drift in [0, 250, DEFAULT_MAX_DRIFT_MS] {
        // Au plafond, compteur au maximum compris : le plafond porte sur les millisecondes.
        let at_ceiling = hlc(NOW + drift, u16::MAX);
        assert_eq!(
            Hlc::default().receive(at_ceiling, now, drift),
            Ok(hlc(NOW + drift + 1, 0))
        );
        let beyond = hlc(NOW + drift + 1, 0);
        assert_eq!(
            Hlc::default().receive(beyond, now, drift),
            Err(HlcError::DriftExceeded {
                remote: beyond,
                now,
                max_drift_ms: drift
            })
        );
    }
}

#[test]
fn receive_refuses_a_physical_time_out_of_range() {
    let now = UnixMillis(1 << 48);
    assert_eq!(
        Hlc::default().receive(hlc(NOW, 0), now, DEFAULT_MAX_DRIFT_MS),
        Err(HlcError::PhysicalTimeOutOfRange(now))
    );
}

#[test]
fn an_unbounded_drift_does_not_overflow() {
    assert_eq!(
        Hlc::default().receive(hlc(NOW, 0), UnixMillis(NOW), u64::MAX),
        Ok(hlc(NOW, 1))
    );
}
