//! L'aide qui donne leurs ports aux essais : deux processus ne se les partagent pas.

#[path = "common/ports.rs"]
mod ports;

/// Sous nextest chaque essai est un processus, et deux processus peuvent viser le même rang.
#[test]
fn a_range_held_for_one_rank_is_not_given_again_to_that_rank() {
    let rank = std::process::id();
    let (_held, first) = ports::claim(rank);
    let (_other, second) = ports::claim(rank);
    assert_ne!(first, second);
    assert!(!first.contains(&ports::free_port()));
}
