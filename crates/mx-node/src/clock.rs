//! Les deux horloges de l'hôte.

use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "linux")]
use matrix::mx_core::Millis;
use matrix::mx_core::UnixMillis;
#[cfg(target_os = "linux")]
use rustix::time::{clock_gettime, ClockId};

/// Temps écoulé depuis le démarrage de la machine, veilles comprises (`CLOCK_BOOTTIME`) : le
/// temps monotone à donner au nœud.
#[cfg(target_os = "linux")]
#[must_use]
pub fn boot_time() -> Millis {
    let time = clock_gettime(ClockId::Boottime);
    let seconds = u64::try_from(time.tv_sec).unwrap_or(0);
    let nanos = u64::try_from(time.tv_nsec).unwrap_or(0);
    Millis(
        seconds
            .saturating_mul(1_000)
            .saturating_add(nanos / 1_000_000),
    )
}

/// Heure du système ; 0 pour une heure d'avant 1970.
#[cfg_attr(
    not(target_os = "linux"),
    expect(unreachable_pub, reason = "exportée sous Linux seulement")
)]
#[must_use]
pub fn wall_time() -> UnixMillis {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    UnixMillis(u64::try_from(elapsed).unwrap_or(u64::MAX))
}
