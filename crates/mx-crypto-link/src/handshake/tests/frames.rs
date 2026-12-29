//! Trames de données sous les clés d'une session de lien ouverte par la poignée de main.

use super::*;
use crate::frame::{DataFrame, Keys, Opened, SealError};

const CLEAR: &[u8] = b"mx link reference frame";
/// Vecteurs de `vecteurs/noise_xx.py` : les trames de l'initiateur aux compteurs 0 et
/// `0x0102030405060708`, puis la trame vide du répondeur au compteur 0.
const DATA_FIRST: &str = "040000000000000000db328deac60d97504603edfe9c3e6ac11487dae26652cbd\
    639f785e04edfc49a2dca12261402b9";
const DATA_HIGH_COUNTER: &str = "04010203040506070899273b43c988b0816cf44c4bdbbfbb0d514f8227ba43b\
    08f2c7625e39831d601bd73117e65d2dc";
const CONFIRMATION: &str = "04000000000000000061d0fe75c4d08285cae18f2057a5f969";

/// Deux nœuds sur la même session de lien, ouverte par le premier.
fn opened() -> (Handshake<Draws>, Handshake<Draws>) {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    (a, b)
}

/// Une autre session de lien entre les deux mêmes nœuds : les tirages diffèrent.
fn opened_again() -> (Handshake<Draws>, Handshake<Draws>) {
    let (mut a, mut b) = pair();
    a.entropy.next = 0x90;
    b.entropy.next = 0xa0;
    complete(&mut a, &mut b, Millis(0));
    (a, b)
}

/// La trame du compteur `counter` émise par `node`.
fn sealed_at(node: &mut Handshake<Draws>, counter: u64) -> Vec<u8> {
    keys(node).set_next_counter(counter);
    keys(node).seal(CLEAR).unwrap()
}

fn record(node: &mut Handshake<Draws>, bytes: &[u8]) {
    keys(node).record(&DataFrame::parse(bytes).unwrap());
}

fn keys(node: &mut Handshake<Draws>) -> &mut Keys {
    node.keys().unwrap()
}

fn read(keys: &Keys, bytes: &[u8]) -> Option<Opened> {
    keys.open(&DataFrame::parse(bytes)?)
}

fn new(clear: &[u8]) -> Option<Opened> {
    Some(Opened::New(clear.to_vec()))
}

#[test]
fn the_data_frames_match_the_reference_vectors_and_are_read_by_the_other_side() {
    let (mut a, mut b) = opened();
    let first = keys(&mut a).seal(CLEAR).unwrap();
    assert_eq!(first, hex(DATA_FIRST));
    assert_eq!(read(keys(&mut b), &first), new(CLEAR));

    keys(&mut a).set_next_counter(0x0102_0304_0506_0708);
    let high = keys(&mut a).seal(CLEAR).unwrap();
    assert_eq!(high, hex(DATA_HIGH_COUNTER));
    assert_eq!(read(keys(&mut b), &high), new(CLEAR));

    let confirmation = keys(&mut b).seal(&[]).unwrap();
    assert_eq!(confirmation, hex(CONFIRMATION));
    assert_eq!(read(keys(&mut a), &confirmation), new(&[]));
}

#[test]
fn a_recorded_frame_is_a_replay_and_so_is_one_more_than_127_behind() {
    let (mut a, mut b) = opened();
    let frame = sealed_at(&mut a, 1_000);
    assert_eq!(read(keys(&mut b), &frame), new(CLEAR));
    assert_eq!(
        read(keys(&mut b), &frame),
        new(CLEAR),
        "lire ne retient rien"
    );
    record(&mut b, &frame);
    assert_eq!(read(keys(&mut b), &frame), Some(Opened::Replayed));
    let inside = sealed_at(&mut a, 1_000 - 127);
    let outside = sealed_at(&mut a, 1_000 - 128);
    assert_eq!(read(keys(&mut b), &inside), new(CLEAR));
    assert_eq!(read(keys(&mut b), &outside), Some(Opened::Replayed));
}

#[test]
fn a_counter_already_seen_in_one_session_says_nothing_of_another_session() {
    let (mut a, mut b) = opened();
    let (mut other, _) = opened_again();
    assert_ne!(a.session(), other.session());
    for counter in [0, 1_000] {
        let frame = sealed_at(&mut a, counter);
        record(&mut b, &frame);
    }
    // Ni le compteur déjà vu ni celui sorti de la fenêtre ne passent avant le sceau.
    for counter in [0, 1_000] {
        let foreign = sealed_at(&mut other, counter);
        assert_eq!(read(keys(&mut b), &foreign), None, "{counter}");
    }
}

#[test]
fn any_altered_byte_is_refused_and_the_window_does_not_move() {
    let (mut a, mut b) = opened();
    let frame = sealed_at(&mut a, 200);
    for at in 0..frame.len() {
        for flip in [0x01, 0x80] {
            let mut altered = frame.clone();
            altered[at] ^= flip;
            assert_eq!(read(keys(&mut b), &altered), None, "{at} {flip:#x}");
        }
    }
    // La fenêtre n'a pas bougé : le plus petit compteur passe encore, la vraie trame aussi.
    let first = sealed_at(&mut a, 0);
    assert_eq!(read(keys(&mut b), &first), new(CLEAR));
    assert_eq!(read(keys(&mut b), &frame), new(CLEAR));
}

#[test]
fn a_frame_cut_at_any_length_is_refused_and_none_under_25_bytes_is_a_data_frame() {
    let (mut a, mut b) = opened();
    let frame = sealed_at(&mut a, 0);
    for len in 0..frame.len() {
        let cut = &frame[..len];
        assert_eq!(read(keys(&mut b), cut), None, "{len}");
        assert_eq!(DataFrame::parse(cut).is_some(), len >= 25, "{len}");
    }
}

#[test]
fn a_type_other_than_4_is_not_a_data_frame() {
    let (mut a, _) = opened();
    let mut frame = sealed_at(&mut a, 0);
    for kind in 0..=u8::MAX {
        frame[0] = kind;
        assert_eq!(DataFrame::parse(&frame).is_some(), kind == 4, "{kind}");
    }
}

#[test]
fn a_frame_of_a_third_session_or_sent_back_to_its_sender_is_refused() {
    let (mut a, mut b) = opened();
    let (mut other, _) = opened_again();
    let foreign = sealed_at(&mut other, 0);
    assert_eq!(read(keys(&mut a), &foreign), None);
    assert_eq!(read(keys(&mut b), &foreign), None);
    let own = sealed_at(&mut a, 0);
    assert_eq!(read(keys(&mut a), &own), None);
}

#[test]
fn the_last_counter_is_u64_max_minus_1_then_nothing_more_is_sealed() {
    let (mut a, mut b) = opened();
    let last = sealed_at(&mut a, u64::MAX - 1);
    assert_eq!(last[1..9], (u64::MAX - 1).to_be_bytes());
    assert_eq!(read(keys(&mut b), &last), new(CLEAR));
    record(&mut b, &last);
    assert_eq!(read(keys(&mut b), &last), Some(Opened::Replayed));
    for _ in 0..3 {
        assert_eq!(keys(&mut a).seal(CLEAR), Err(SealError::Exhausted));
    }
}

#[test]
fn a_clear_text_of_65519_bytes_is_sealed_and_one_more_is_refused_without_a_counter() {
    let (mut a, mut b) = opened();
    let clear = vec![7; 65_520];
    assert_eq!(keys(&mut a).seal(&clear), Err(SealError::TooLarge));
    let frame = keys(&mut a).seal(&clear[1..]).unwrap();
    assert_eq!(frame.len(), 65_519 + 25);
    assert_eq!(frame[1..9], 0_u64.to_be_bytes());
    assert_eq!(read(keys(&mut b), &frame), new(&clear[1..]));
}
