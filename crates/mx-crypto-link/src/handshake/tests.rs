use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroU8;

use mx_core::{PublicKey, Signature};
use mx_crypto::{Ed25519Signer, LinkAttestationError};
use mx_ports::Signer;

use super::*;
use crate::noise::{Entropy, EntropyError, LinkKey, NoiseIdentity};

/// Graines Ed25519, clés X25519 et aléa du script `vecteurs/noise_xx.py`.
const SEED_A: u8 = 0x11;
const SEED_B: u8 = 0x22;

/// Aléa d'essai : le premier tirage vaut `next` répété, chacun des suivants un de plus.
#[derive(Debug, Clone, Copy)]
struct Draws {
    next: u8,
    failing: bool,
}

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        if self.failing {
            return Err(EntropyError);
        }
        dest.fill(self.next);
        self.next = self.next.wrapping_add(1);
        Ok(())
    }
}

fn signer(seed: u8) -> Ed25519Signer {
    Ed25519Signer::from_seed([seed; 32])
}

fn node(seed: u8) -> NodeId {
    NodeId(signer(seed).public_key().0)
}

fn identity(seed: u8) -> NoiseIdentity {
    let link_key = LinkKey::new([0x30 + seed / 0x11; 32]);
    NoiseIdentity::new(link_key, &signer(seed)).unwrap()
}

fn side(seed: u8, neighbor: u8) -> Handshake<Draws> {
    let draws = Draws {
        next: 0x40 + seed / 0x11,
        failing: false,
    };
    Handshake::new(
        identity(seed),
        node(neighbor),
        HandshakeTiming::default(),
        draws,
    )
}

fn pair() -> (Handshake<Draws>, Handshake<Draws>) {
    (side(SEED_A, SEED_B), side(SEED_B, SEED_A))
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).unwrap())
        .collect()
}

fn sent(actions: Vec<Action>) -> Vec<u8> {
    match <[Action; 1]>::try_from(actions) {
        Ok([Action::Send(bytes)]) => bytes,
        other => panic!("un seul envoi attendu : {other:?}"),
    }
}

const MESSAGE_1: &str = "017a1a4e709bf085ac494aba0469b9b1eda0ab1f78b16aabb79ffeda90623e8522";
const MESSAGE_2: &str = "02132c442be010fbd57e72603328aa76e71fccc1503aae219327d14d9c9993f472\
    7e8a95bcb815bef43fb18f19a8614a21ae28ee9fe04756f1df25ddeed71f234f9f8719adff460bc153ecd8ea0a\
    5bdb085eecfc0872fd72e2a96e41ec5030b5b6febb756b500858dfbf61afe1d8859887d0d2728b1ed62546201d\
    cf7ee3c6c978976b59cb05d3a887a4bafddc392b48167c8c529527d61d69306270bb16689a0c25a59eadeff716\
    3daca6bbcf2d8e1f0a4076ee92840eb2826f62f635487f5222";
const MESSAGE_3: &str = "03774d39551b5e707839decc2f9e840761d0f694bb75ec1aab3b3a6dfbd2803653\
    6f0e72fba2eb800cd94e92c65c66bb6487bcd8a311a4df13163bffb34f2841cbe90b7076bfeb3155e91d0487e3\
    785330f42ad4cc231a1067d315bbb581c56cac6ddae8726d5ec97ede68540f88c130f9b37025d8fd5965b5e361\
    e58e67e76a8305fa5e857981c9de09b1349c1899e3b6d6ef49ac1e251832b0e221436faedbaf";
const SESSION_ID: &str = "66534abc03d4f6ae4b798efc7e67b51b012e7b8c3a59ff0f9ec2210e14dc3ffd";
/// `mx` chiffré par l'initiateur, compteur 0, octet 4 en données associées.
const PROBE: &str = "1f14cc27aae43676856d9792287d8f32a2ab";

fn session_id() -> SessionId {
    SessionId(<[u8; 32]>::try_from(hex(SESSION_ID)).unwrap())
}

#[test]
fn the_three_messages_match_the_reference_vectors() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    assert_eq!(message1, hex(MESSAGE_1));
    let message2 = sent(b.receive(Millis(1), &message1).unwrap());
    assert_eq!(message2, hex(MESSAGE_2));
    let message3 = sent(a.receive(Millis(2), &message2).unwrap());
    assert_eq!(message3, hex(MESSAGE_3));
    assert_eq!(a.session(), None);
    assert_eq!(a.unconfirmed(), Some(session_id()));

    let actions = b.receive(Millis(3), &message3).unwrap();
    assert_eq!(
        actions,
        vec![Action::Established(session_id()), Action::Confirm]
    );
    assert_eq!(b.session(), Some(session_id()));
    assert_eq!(b.unconfirmed(), None);

    assert_eq!(a.peer_confirmed(), Some(Action::Established(session_id())));
    assert_eq!(a.session(), Some(session_id()));
    assert_eq!(a.unconfirmed(), None);
    assert_eq!(a.peer_confirmed(), None);
}

#[test]
fn the_keys_kept_by_both_sides_match_the_reference() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));

    let mut frame = [0; 18];
    let written = a
        .transport()
        .unwrap()
        .write_message_with_additional_data(0, &[4], b"mx", &mut frame)
        .unwrap();
    assert_eq!(frame.to_vec(), hex(PROBE));
    let mut clear = [0; 2];
    b.transport()
        .unwrap()
        .read_message_with_additional_data(0, &[4], &frame[..written], &mut clear)
        .unwrap();
    assert_eq!(&clear, b"mx");
}

/// Poignée sans perte, ouverte par `a`.
fn complete(a: &mut Handshake<Draws>, b: &mut Handshake<Draws>, now: Millis) {
    let message1 = sent(a.poll(now).unwrap());
    let message2 = sent(b.receive(now, &message1).unwrap());
    let message3 = sent(a.receive(now, &message2).unwrap());
    b.receive(now, &message3).unwrap();
    a.peer_confirmed().unwrap();
}

/// Tailles des trois messages.
const MESSAGE_LENGTHS: [usize; 3] = [33, 193, 161];

/// Deux nœuds arrêtés juste avant la remise du message `step` (0, 1 ou 2), et ce message.
fn before_message(step: usize) -> (Handshake<Draws>, Handshake<Draws>, Vec<u8>) {
    let (mut a, mut b) = pair();
    let mut message = sent(a.poll(Millis(0)).unwrap());
    if step >= 1 {
        message = sent(b.receive(Millis(0), &message).unwrap());
    }
    if step >= 2 {
        message = sent(a.receive(Millis(0), &message).unwrap());
    }
    (a, b, message)
}

fn receiver<'a>(
    step: usize,
    a: &'a mut Handshake<Draws>,
    b: &'a mut Handshake<Draws>,
) -> &'a mut Handshake<Draws> {
    if step == 1 {
        a
    } else {
        b
    }
}

/// Le message intact reste admis après un refus.
fn assert_still_accepted(
    step: usize,
    a: &mut Handshake<Draws>,
    b: &mut Handshake<Draws>,
    message: &[u8],
) {
    let actions = receiver(step, a, b).receive(Millis(1), message).unwrap();
    assert!(!actions.is_empty(), "message {step}");
}

#[test]
fn each_message_has_its_exact_size_within_a_tier_1_frame() {
    for (step, len) in MESSAGE_LENGTHS.into_iter().enumerate() {
        let (_, _, message) = before_message(step);
        assert_eq!(message.len(), len, "message {step}");
        assert!(len <= 225);
    }
}

#[test]
fn a_message_of_any_other_length_is_refused_and_changes_nothing() {
    for (step, len) in MESSAGE_LENGTHS.into_iter().enumerate() {
        let (mut a, mut b, message) = before_message(step);
        let mut longer = message.clone();
        longer.push(0);
        for cut in (0..len).map(|cut| &message[..cut]).chain([&longer[..]]) {
            assert_eq!(
                receiver(step, &mut a, &mut b).receive(Millis(1), cut),
                Err(HandshakeError::Length(cut.len())),
                "message {step}, {} o",
                cut.len()
            );
        }
        assert_still_accepted(step, &mut a, &mut b, &message);
    }
}

#[test]
fn an_unknown_type_is_refused_and_changes_nothing() {
    for (step, _) in MESSAGE_LENGTHS.into_iter().enumerate() {
        let (mut a, mut b, message) = before_message(step);
        for kind in [0, 4, 5, 255] {
            let mut other = message.clone();
            other[0] = kind;
            assert_eq!(
                receiver(step, &mut a, &mut b).receive(Millis(1), &other),
                Err(HandshakeError::UnknownType(kind))
            );
        }
        assert_still_accepted(step, &mut a, &mut b, &message);
    }
}

#[test]
fn an_altered_message_2_or_3_is_refused_and_changes_nothing() {
    for step in [1, 2] {
        let (mut a, mut b, message) = before_message(step);
        for position in [1, 33, message.len() - 1] {
            let mut altered = message.clone();
            altered[position] ^= 1;
            assert_eq!(
                receiver(step, &mut a, &mut b).receive(Millis(1), &altered),
                Err(HandshakeError::Unreadable),
                "message {step}, octet {position}"
            );
        }
        assert_still_accepted(step, &mut a, &mut b, &message);
    }
}

#[test]
fn a_message_no_handshake_waits_for_is_refused() {
    let (_, _, message2) = before_message(1);
    let (_, _, message3) = before_message(2);
    for message in [&message2, &message3] {
        let (mut a, mut b) = pair();
        assert_eq!(
            a.receive(Millis(0), message),
            Err(HandshakeError::Unexpected)
        );
        complete(&mut a, &mut b, Millis(0));
    }
    let (mut a, _, _) = before_message(0);
    assert_eq!(
        a.receive(Millis(0), &message3),
        Err(HandshakeError::Unexpected)
    );
}

/// Signataire qui annonce la clé d'un nœud sans produire sa signature de l'attestation.
struct Faulty {
    announced: Ed25519Signer,
    fault: Fault,
}

#[derive(Debug, Clone, Copy)]
enum Fault {
    AlteredSignature,
    OtherKey,
    OtherContext,
}

impl Signer for Faulty {
    fn public_key(&self) -> PublicKey {
        self.announced.public_key()
    }

    fn sign(&self, msg: &[u8]) -> Signature {
        match self.fault {
            Fault::AlteredSignature => {
                let mut signature = self.announced.sign(msg);
                signature.0[0] ^= 1;
                signature
            }
            Fault::OtherKey => signer(0x33).sign(msg),
            Fault::OtherContext => {
                let mut other = b"mx/v1/link-psk".to_vec();
                other.extend_from_slice(&msg[msg.len() - 32..]);
                self.announced.sign(&other)
            }
        }
    }
}

/// Toutes les attestations refusées qu'un nœud d'identité `seed` peut présenter, avec l'erreur
/// attendue.
fn faulty_identities(seed: u8) -> Vec<(NoiseIdentity, LinkAttestationError)> {
    let link_key = || LinkKey::new([0x30 + seed / 0x11; 32]);
    let mut identities: Vec<_> = [
        Fault::AlteredSignature,
        Fault::OtherKey,
        Fault::OtherContext,
    ]
    .into_iter()
    .map(|fault| {
        let faulty = Faulty {
            announced: signer(seed),
            fault,
        };
        let identity = NoiseIdentity::new(link_key(), &faulty).unwrap();
        (identity, LinkAttestationError::InvalidSignature)
    })
    .collect();
    let third = NoiseIdentity::new(link_key(), &signer(0x33)).unwrap();
    identities.push((
        identity(seed).with_attestation_of(&third),
        LinkAttestationError::OtherSigner {
            expected: signer(seed).public_key(),
            found: signer(0x33).public_key(),
        },
    ));
    identities
}

#[test]
fn a_refused_answer_opens_nothing_and_the_true_answer_is_still_awaited() {
    for (faulty, expected) in faulty_identities(SEED_B) {
        let (mut a, mut b) = pair();
        b.identity = faulty;
        let message1 = sent(a.poll(Millis(0)).unwrap());
        let refused = sent(b.receive(Millis(0), &message1).unwrap());
        for now in [10, 11] {
            assert_eq!(
                a.receive(Millis(now), &refused),
                Err(HandshakeError::Attestation(expected))
            );
            assert_eq!((a.session(), a.unconfirmed()), (None, None));
        }
        assert_eq!(a.poll(Millis(12)).unwrap(), Vec::new());

        let mut b = side(SEED_B, SEED_A);
        let message2 = sent(b.receive(Millis(20), &message1).unwrap());
        let message3 = sent(a.receive(Millis(20), &message2).unwrap());
        b.receive(Millis(20), &message3).unwrap();
        assert!(a.peer_confirmed().is_some());
        assert_eq!(a.session(), b.session());
    }
}

/// La réponse, à l'attestation refusée, qu'un nœud d'identité `SEED_B` ferait à `request`.
fn refused_answer(faulty: &NoiseIdentity, draw: u8, request: &[u8]) -> Vec<u8> {
    let mut other = side(SEED_B, SEED_A);
    other.identity = faulty.clone();
    other.entropy.next = draw;
    sent(other.receive(Millis(0), request).unwrap())
}

#[test]
fn many_refused_answers_change_neither_the_request_nor_its_resends() {
    let (faulty, expected) = faulty_identities(SEED_B).remove(0);
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let drawn = a.entropy.next;
    for draw in 0..=u8::MAX {
        let refused = refused_answer(&faulty, draw, &message1);
        assert_eq!(
            a.receive(Millis(1), &refused),
            Err(HandshakeError::Attestation(expected)),
            "{draw}"
        );
    }
    assert_eq!(a.entropy.next, drawn);
    assert_resends(&mut a, 0, &message1);
    assert_eq!(a.entropy.next, drawn);

    let late = Millis(EXPIRY - 1);
    let message2 = sent(b.receive(late, &message1).unwrap());
    let message3 = sent(a.receive(late, &message2).unwrap());
    b.receive(late, &message3).unwrap();
    assert!(a.peer_confirmed().is_some());
    assert_eq!(a.session(), b.session());
}

#[test]
fn an_initiator_with_a_refused_attestation_opens_nothing_then_a_true_one_succeeds() {
    for (faulty, expected) in faulty_identities(SEED_A) {
        let (mut a, mut b) = pair();
        a.identity = faulty;
        let message1 = sent(a.poll(Millis(0)).unwrap());
        let message2 = sent(b.receive(Millis(0), &message1).unwrap());
        let message3 = sent(a.receive(Millis(0), &message2).unwrap());
        assert_eq!(
            b.receive(Millis(10), &message3),
            Err(HandshakeError::Attestation(expected))
        );
        assert_eq!(b.session(), None);
        assert_eq!(
            b.receive(Millis(11), &message3),
            Err(HandshakeError::Unexpected)
        );
        // La demande suivante part sans attendre.
        assert_eq!(sent(b.poll(Millis(11)).unwrap())[0], 1);

        let mut a = side(SEED_A, SEED_B);
        let mut b = side(SEED_B, SEED_A);
        complete(&mut a, &mut b, Millis(0));
        assert_eq!(a.session(), b.session());
    }
}

#[test]
fn a_refused_attestation_leaves_an_established_session() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let kept = b.session();
    let mut restarted = side(SEED_A, SEED_B);
    restarted.entropy.next = 0x70;
    let (faulty, expected) = faulty_identities(SEED_A).remove(0);
    restarted.identity = faulty;
    let message1 = sent(restarted.poll(Millis(100)).unwrap());
    let message2 = sent(b.receive(Millis(100), &message1).unwrap());
    let message3 = sent(restarted.receive(Millis(100), &message2).unwrap());
    assert_eq!(
        b.receive(Millis(100), &message3),
        Err(HandshakeError::Attestation(expected))
    );
    assert_eq!(b.session(), kept);
}

#[test]
fn nodes_whose_configured_identities_disagree_establish_nothing() {
    // B attend un troisième nœud : les prologues diffèrent, et A ne lit pas la réponse.
    let mut a = side(SEED_A, SEED_B);
    let mut b = side(SEED_B, 0x33);
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    assert_eq!(
        a.receive(Millis(0), &message2),
        Err(HandshakeError::Unreadable)
    );
    assert_eq!((a.session(), a.unconfirmed()), (None, None));
}

#[test]
fn failing_entropy_is_an_error_and_changes_nothing() {
    let (mut a, mut b) = pair();
    a.entropy.failing = true;
    let failure = Err(HandshakeError::Entropy(EntropyError));
    assert_eq!(a.poll(Millis(0)), failure);
    a.entropy.failing = false;
    let message1 = sent(a.poll(Millis(1)).unwrap());

    b.entropy.failing = true;
    assert_eq!(b.receive(Millis(1), &message1), failure);
    b.entropy.failing = false;
    let message2 = sent(b.receive(Millis(2), &message1).unwrap());
    let message3 = sent(a.receive(Millis(2), &message2).unwrap());
    b.receive(Millis(2), &message3).unwrap();
    assert!(b.session().is_some());
}

#[test]
fn debug_names_the_type_and_shows_no_secret() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    assert_eq!(format!("{a:?}"), "Handshake { .. }");
}

#[test]
fn the_only_randomness_is_the_one_the_host_gives() {
    let message1 = |next| {
        let mut a = side(SEED_A, SEED_B);
        a.entropy.next = next;
        sent(a.poll(Millis(0)).unwrap())
    };
    assert_eq!(message1(9), message1(9));
    assert_ne!(message1(9), message1(10));
}

#[test]
fn the_draw_of_a_request_is_kept_only_while_it_awaits_an_answer() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let first = a.kept_draw().unwrap();
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    assert_eq!(b.kept_draw(), None);
    sent(a.receive(Millis(0), &message2).unwrap());
    assert_eq!(a.kept_draw(), None);

    // Abandon à bout d'envois : la demande suivante a son propre tirage.
    let (mut a, _, message1) = before_message(0);
    assert_resends(&mut a, 0, &message1);
    a.entropy.failing = true;
    assert!(a.poll(Millis(EXPIRY)).is_err());
    assert_eq!(a.kept_draw(), None);
    a.entropy.failing = false;
    let fresh = sent(a.poll(Millis(EXPIRY)).unwrap());
    assert_ne!(fresh, message1);
    assert_ne!(a.kept_draw().unwrap(), first);

    // Remplacement par la demande du voisin.
    let (mut a, _, _, from_b) = both_offering();
    assert!(a.kept_draw().is_some());
    sent(a.receive(Millis(1), &from_b).unwrap());
    assert_eq!(a.kept_draw(), None);
}

/// Les deux nœuds émettent leur demande ; rend `(a, b, demande de a, demande de b)`.
fn both_offering() -> (Handshake<Draws>, Handshake<Draws>, Vec<u8>, Vec<u8>) {
    let (mut a, mut b) = pair();
    let from_a = sent(a.poll(Millis(0)).unwrap());
    let from_b = sent(b.poll(Millis(0)).unwrap());
    (a, b, from_a, from_b)
}

#[test]
fn when_both_offer_at_once_the_smaller_node_id_leads() {
    assert!(node(SEED_B) < node(SEED_A));
    for smaller_hears_first in [true, false] {
        let (mut a, mut b, from_a, from_b) = both_offering();
        let answer = if smaller_hears_first {
            assert_eq!(
                b.receive(Millis(1), &from_a),
                Err(HandshakeError::OursPrevails)
            );
            sent(a.receive(Millis(1), &from_b).unwrap())
        } else {
            let answer = sent(a.receive(Millis(1), &from_b).unwrap());
            assert_eq!(
                b.receive(Millis(1), &from_a),
                Err(HandshakeError::OursPrevails)
            );
            answer
        };
        let message3 = sent(b.receive(Millis(2), &answer).unwrap());
        a.receive(Millis(3), &message3).unwrap();
        assert!(b.peer_confirmed().is_some());
        assert!(a.session().is_some());
        assert_eq!(a.session(), b.session());
        assert_eq!((a.unconfirmed(), b.unconfirmed()), (None, None));
    }
}

#[test]
fn a_node_set_as_its_own_neighbor_does_not_answer_its_own_request() {
    let mut a = side(SEED_A, SEED_A);
    let request = sent(a.poll(Millis(0)).unwrap());
    assert_eq!(
        a.receive(Millis(1), &request),
        Err(HandshakeError::OursPrevails)
    );
}

#[test]
fn the_same_request_gets_the_same_answer() {
    let (_, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    for now in [1, 5_000] {
        assert_eq!(sent(b.receive(Millis(now), &message1).unwrap()), message2);
    }
}

/// Une demande bien formée qu'aucun des deux nœuds n'a émise.
fn other_request(fill: u8) -> Vec<u8> {
    let mut request = vec![fill; 33];
    request[0] = 1;
    request
}

#[test]
fn a_new_request_replaces_the_waiting_one_only_once_old_enough() {
    let (mut a, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(100), &message1).unwrap());
    for fill in [5, 6, 7] {
        assert_eq!(
            b.receive(Millis(2_099), &other_request(fill)),
            Err(HandshakeError::TooSoon)
        );
    }
    // La poignée en attente est intacte et se termine.
    let message3 = sent(a.receive(Millis(101), &message2).unwrap());
    b.receive(Millis(2_099), &message3).unwrap();
    assert!(b.session().is_some());

    let (mut a, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(100), &message1).unwrap());
    let replaced = sent(b.receive(Millis(2_100), &other_request(5)).unwrap());
    assert_ne!(replaced, message2);
    let message3 = sent(a.receive(Millis(2_101), &message2).unwrap());
    assert_eq!(
        b.receive(Millis(2_101), &message3),
        Err(HandshakeError::Unreadable)
    );
}

#[test]
fn a_neighbor_that_restarted_is_heard_while_a_confirmation_is_awaited() {
    let (mut a, _, message2) = before_message(1);
    sent(a.receive(Millis(100), &message2).unwrap());
    let kept = a.unconfirmed();
    let mut restarted = side(SEED_B, SEED_A);
    restarted.entropy.next = 0x70;
    let request = sent(restarted.poll(Millis(200)).unwrap());
    assert_eq!(
        a.receive(Millis(2_099), &request),
        Err(HandshakeError::TooSoon)
    );
    assert_eq!(a.unconfirmed(), kept);
    let message2 = sent(a.receive(Millis(2_100), &request).unwrap());
    assert_eq!(a.unconfirmed(), None);
    let message3 = sent(restarted.receive(Millis(2_100), &message2).unwrap());
    a.receive(Millis(2_100), &message3).unwrap();
    assert!(restarted.peer_confirmed().is_some());
    assert_eq!(a.session(), restarted.session());
}

#[test]
fn a_replayed_or_forged_request_leaves_the_established_session() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    let message3 = sent(a.receive(Millis(0), &message2).unwrap());
    b.receive(Millis(0), &message3).unwrap();
    a.peer_confirmed().unwrap();
    let session = b.session();
    for (now, request) in [
        (10, message1),
        (3_000, other_request(5)),
        (6_000, other_request(6)),
    ] {
        assert_eq!(sent(b.receive(Millis(now), &request).unwrap())[0], 2);
        assert_eq!(b.session(), session);
        assert_eq!(a.session(), session);
    }
}

/// Instants des envois d'une demande sans réponse, avec les réglages par défaut : attente de
/// 500 ms doublée, plafonnée à 30 s, huit envois.
const SENDS: [u64; 8] = [0, 500, 1_500, 3_500, 7_500, 15_500, 31_500, 61_500];
const EXPIRY: u64 = 91_500;

/// `node` renvoie `message` aux instants prévus à partir de `start`, et seulement à ceux-là.
fn assert_resends(node: &mut Handshake<Draws>, start: u64, message: &[u8]) {
    for at in &SENDS[1..] {
        assert_eq!(
            node.poll(Millis(start + at - 1)).unwrap(),
            Vec::new(),
            "{at}"
        );
        assert_eq!(
            sent(node.poll(Millis(start + at)).unwrap()),
            message,
            "{at}"
        );
    }
    assert_eq!(node.poll(Millis(start + EXPIRY - 1)).unwrap(), Vec::new());
}

#[test]
fn an_unanswered_request_is_resent_then_replaced_by_a_new_one() {
    let (mut a, mut b, message1) = before_message(0);
    assert_resends(&mut a, 0, &message1);
    let fresh = sent(a.poll(Millis(EXPIRY)).unwrap());
    assert_eq!(fresh[0], 1);
    assert_ne!(fresh, message1);
    assert_resends(&mut a, EXPIRY, &fresh);
    // L'ancienne demande ne compte plus : sa réponse est illisible.
    let late = sent(b.receive(Millis(0), &message1).unwrap());
    assert_eq!(
        a.receive(Millis(EXPIRY + EXPIRY - 1), &late),
        Err(HandshakeError::Unreadable)
    );
}

#[test]
fn an_unconfirmed_answer_is_resent_then_given_up_for_our_own_request() {
    let (_, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(10), &message1).unwrap());
    assert_resends(&mut b, 10, &message2);
    assert_eq!(sent(b.poll(Millis(10 + EXPIRY)).unwrap())[0], 1);
}

#[test]
fn an_awaited_confirmation_is_resent_then_given_up() {
    let (mut a, _, message2) = before_message(1);
    let message3 = sent(a.receive(Millis(10), &message2).unwrap());
    assert_resends(&mut a, 10, &message3);
    assert!(a.unconfirmed().is_some());
    assert_eq!(sent(a.poll(Millis(10 + EXPIRY)).unwrap())[0], 1);
    assert_eq!(a.unconfirmed(), None);
}

#[test]
fn an_established_session_sends_nothing_by_itself() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    for now in [0, 500, EXPIRY, u64::MAX] {
        assert_eq!(a.poll(Millis(now)).unwrap(), Vec::new());
        assert_eq!(b.poll(Millis(now)).unwrap(), Vec::new());
    }
}

#[test]
fn an_expired_answer_beside_a_session_starts_nothing() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let kept = b.session();
    let message2 = sent(b.receive(Millis(0), &other_request(5)).unwrap());
    assert_resends(&mut b, 0, &message2);
    assert_eq!(b.poll(Millis(EXPIRY)).unwrap(), Vec::new());
    assert_eq!(b.poll(Millis(EXPIRY * 3)).unwrap(), Vec::new());
    assert_eq!(b.session(), kept);
}

#[test]
fn a_repeated_answer_gets_the_third_message_again() {
    let (mut a, _, message2) = before_message(1);
    let message3 = sent(a.receive(Millis(0), &message2).unwrap());
    for now in [1, 2, 60_000] {
        assert_eq!(sent(a.receive(Millis(now), &message2).unwrap()), message3);
    }
    let mut other = message2.clone();
    other[100] ^= 1;
    assert_eq!(
        a.receive(Millis(3), &other),
        Err(HandshakeError::Unexpected)
    );
}

#[test]
fn a_repeated_third_message_is_confirmed_again_at_a_bounded_rate() {
    let (_, mut b, message3) = before_message(2);
    b.receive(Millis(1_000), &message3).unwrap();
    let mut confirmed = |now| b.receive(Millis(now), &message3).unwrap();
    assert_eq!(confirmed(1_000), Vec::new());
    assert_eq!(confirmed(1_499), Vec::new());
    assert_eq!(confirmed(1_500), vec![Action::Confirm]);
    assert_eq!(confirmed(1_999), Vec::new());
    assert_eq!(confirmed(2_000), vec![Action::Confirm]);
    let mut other = message3.clone();
    other[100] ^= 1;
    assert_eq!(
        b.receive(Millis(9_000), &other),
        Err(HandshakeError::Unexpected)
    );
}

#[test]
fn the_timing_of_the_host_is_followed() {
    let timing = HandshakeTiming {
        first_retry: DelayMillis(7),
        max_retry: DelayMillis(20),
        attempts: NonZeroU8::new(4).unwrap(),
        replace_after: DelayMillis(3),
    };
    let mut a = side(SEED_A, SEED_B);
    a.timing = timing;
    let message1 = sent(a.poll(Millis(0)).unwrap());
    for at in [7, 21, 41] {
        assert_eq!(a.poll(Millis(at - 1)).unwrap(), Vec::new(), "{at}");
        assert_eq!(sent(a.poll(Millis(at)).unwrap()), message1, "{at}");
    }
    assert_eq!(a.poll(Millis(60)).unwrap(), Vec::new());
    assert_ne!(sent(a.poll(Millis(61)).unwrap()), message1);

    let mut capped = side(SEED_A, SEED_B);
    capped.timing = HandshakeTiming {
        first_retry: DelayMillis(50),
        ..timing
    };
    capped.poll(Millis(0)).unwrap();
    assert_eq!(capped.poll(Millis(19)).unwrap(), Vec::new());
    assert_eq!(capped.poll(Millis(20)).unwrap().len(), 1);
}

#[test]
fn with_one_send_the_request_is_never_repeated() {
    let mut a = side(SEED_A, SEED_B);
    a.timing.attempts = NonZeroU8::MIN;
    let message1 = sent(a.poll(Millis(0)).unwrap());
    assert_eq!(a.poll(Millis(499)).unwrap(), Vec::new());
    assert_ne!(sent(a.poll(Millis(500)).unwrap()), message1);
}

#[test]
fn with_no_delay_every_poll_sends_until_the_count_is_reached() {
    let mut a = side(SEED_A, SEED_B);
    a.timing.first_retry = DelayMillis(0);
    a.timing.attempts = NonZeroU8::new(3).unwrap();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    for _ in 0..2 {
        assert_eq!(sent(a.poll(Millis(0)).unwrap()), message1);
    }
    assert_ne!(sent(a.poll(Millis(0)).unwrap()), message1);
}

#[test]
fn delays_still_hold_at_the_last_instant() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(u64::MAX - 500)).unwrap());
    assert_eq!(a.poll(Millis(u64::MAX - 1)).unwrap(), Vec::new());
    assert_eq!(sent(a.poll(Millis(u64::MAX)).unwrap()), message1);
    assert_eq!(a.poll(Millis(u64::MAX)).unwrap(), Vec::new());
    let message2 = sent(b.receive(Millis(u64::MAX), &message1).unwrap());
    assert_eq!(
        b.receive(Millis(u64::MAX), &other_request(5)),
        Err(HandshakeError::TooSoon)
    );
    assert_eq!(b.poll(Millis(u64::MAX)).unwrap(), Vec::new());
    let message3 = sent(a.receive(Millis(u64::MAX), &message2).unwrap());
    b.receive(Millis(u64::MAX), &message3).unwrap();
    assert_eq!(b.receive(Millis(u64::MAX), &message3).unwrap(), Vec::new());
}

mod network;
