use alloc::boxed::Box;
use alloc::format;
use alloc::vec;
use alloc::vec::Vec;
use core::num::NonZeroU8;

use mx_core::{PublicKey, Signature};
use mx_crypto::{Ed25519Signer, LinkAttestationError};
use mx_ports::Signer;

use super::*;
use crate::noise::{reply_key, Entropy, EntropyError, LinkKey, NoiseIdentity};

/// Graines Ed25519, clés X25519 et aléa du script `vecteurs/noise_xx.py`.
const SEED_A: u8 = 0x11;
const SEED_B: u8 = 0x22;

/// Aléa d'essai : le premier tirage vaut `next` répété, chacun des suivants un de plus.
#[derive(Debug, Clone, Copy)]
struct Draws {
    next: u8,
    /// Zéro dans les vecteurs ; sinon écrit dans le tirage, pour que deux instances d'un
    /// simulateur ne tirent jamais la même chose. Pas dans les premiers octets : X25519 efface
    /// des bits du premier.
    stream: u64,
    failing: bool,
}

impl Entropy for Draws {
    fn fill(&mut self, dest: &mut [u8]) -> Result<(), EntropyError> {
        if self.failing {
            return Err(EntropyError);
        }
        dest.fill(self.next);
        if self.stream != 0 {
            dest[8..16].copy_from_slice(&self.stream.to_le_bytes());
        }
        self.next = self.next.wrapping_add(1);
        if self.next == 0 {
            self.stream += 1 << 32;
        }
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
        stream: 0,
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
/// La clé éphémère du répondeur, dérivée de son secret et de la demande.
const REPLY_KEY: &str = "e8f75b84a8291b3c5646f8dcd8f8d921fc9131346ebd1b129df4592838539c3b";
const MESSAGE_2: &str =
    "02489e49a631b709451e0dd41aa270c0b575e660a97c04beddf67f7afb64a5ac4817ae953e35260a70c3b205\
    df4190fd997abc0e25b821d831f51f0f869bcf59091c726d808d2d4d480d31ef766a79e31d5860496122aa8d\
    68f79853bca7d1046434a4bf10e991dccf799b5089cfdbd5c7d1662c815e1e2f4a3f6deef9443fb9561ff886\
    dc802436486c8ace597131e125ae881d245218e842cb8aad4e301260f5bfd08e615cbacdd6cc53108af870ef\
    a05e0b1d6012adee88859f446996483996";
const MESSAGE_3: &str =
    "037a1a4e709bf085ac494aba0469b9b1eda0ab1f78b16aabb79ffeda90623e85224f303d81e16dcd84b52fd1\
    e91f5b8595d8d76b0a2697d9a6301178d1cc131599dbba3ff4d8aa4fd2ce3b92065c6798b0009e6437ce9a75\
    1bbe975a84ae94dcfd42de7b4a38231850de3a8e91ae5b248af340bbbe561eb807c56c0d83662d97abfd272f\
    8526c75bce36ad541f65588dbff78ee640875dc6d7b39f675b15579c42c52b4928da7281487796ccca98d3d9\
    9134440c40cb7e5d64c9950826a90d9f0d";
const SESSION_ID: &str = "d615126a109e91118374211dc455ff31f6d3a73c6d09a5d134e5764914253ee8";
/// `mx` chiffré par l'initiateur, compteur 0, octet 4 en données associées.
const PROBE: &str = "db32be6b851c5f462c9ebb043e80af324d97";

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

    assert_eq!(
        a.peer_confirmed(Millis(4), FrameKind::Confirmation),
        Ok(Some(Action::Established(session_id())))
    );
    assert_eq!(a.session(), Some(session_id()));
    assert_eq!(a.unconfirmed(), None);
    assert_eq!(
        a.peer_confirmed(Millis(5), FrameKind::Confirmation),
        Ok(None)
    );
}

#[test]
fn the_reply_key_matches_the_reference_vector() {
    let secret = Box::new(Zeroizing::new([0x42; 32]));
    let key = reply_key(&secret, &hex(MESSAGE_1)).unwrap();
    assert_eq!(key.to_vec(), hex(REPLY_KEY));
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
    confirm(a, now);
}

/// La première trame authentifiée sous les clés non confirmées de `node`, reçue à `now`.
fn confirm(node: &mut Handshake<Draws>, now: Millis) {
    assert!(matches!(
        node.peer_confirmed(now, FrameKind::Confirmation),
        Ok(Some(Action::Established(_)))
    ));
}

/// Tailles des trois messages.
const MESSAGE_LENGTHS: [usize; 3] = [33, 193, 193];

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

/// Chaque octet après le type, clé éphémère recopiée du troisième message comprise.
#[test]
fn a_message_2_or_3_altered_in_any_byte_is_refused_and_changes_nothing() {
    for step in [1, 2] {
        let (mut a, mut b, message) = before_message(step);
        for position in 1..message.len() {
            for bit in [0x01, 0x80] {
                let mut altered = message.clone();
                altered[position] ^= bit;
                assert_eq!(
                    receiver(step, &mut a, &mut b).receive(Millis(1), &altered),
                    Err(HandshakeError::Unreadable),
                    "message {step}, octet {position}"
                );
            }
        }
        assert_eq!((a.session(), b.session()), (None, None));
        assert_still_accepted(step, &mut a, &mut b, &message);
    }
}

#[test]
fn the_third_message_repeats_the_ephemeral_key_of_the_request() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    let message3 = sent(a.receive(Millis(0), &message2).unwrap());
    assert_eq!(message3[1..33], message1[1..]);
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
        confirm(&mut a, Millis(20));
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
    confirm(&mut a, late);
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
        // Le refus ne change rien : le même message est refusé pour la même raison.
        assert_eq!(
            b.receive(Millis(11), &message3),
            Err(HandshakeError::Attestation(expected))
        );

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

    // Répondre ne le touche pas ; accepter le troisième message abandonne la demande.
    let (mut a, mut b, _, from_b) = both_offering();
    let kept = a.kept_draw();
    let message2 = sent(a.receive(Millis(1), &from_b).unwrap());
    assert_eq!(a.kept_draw(), kept);
    let message3 = sent(b.receive(Millis(1), &message2).unwrap());
    a.receive(Millis(1), &message3).unwrap();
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
        confirm(&mut b, Millis(3));
        assert!(a.session().is_some());
        assert_eq!(a.session(), b.session());
        assert_eq!((a.unconfirmed(), b.unconfirmed()), (None, None));
    }
}

/// Le plus petit a répondu au plus grand, puis émis sa propre demande, qui attend sa réponse
/// quand le troisième message arrive.
#[test]
fn a_third_message_accepted_while_our_request_awaits_an_answer_abandons_it() {
    let (mut big, mut small) = pair();
    let request = sent(big.poll(Millis(0)).unwrap());
    let answer = sent(small.receive(Millis(0), &request).unwrap());
    let ours = sent(small.poll(Millis(0)).unwrap());
    let third = sent(big.receive(Millis(1), &answer).unwrap());
    small.receive(Millis(1), &third).unwrap();
    let session = small.session();
    assert!(session.is_some());
    assert_eq!((small.unconfirmed(), small.kept_draw()), (None, None));
    let late = sent(big.receive(Millis(2), &ours).unwrap());
    assert_eq!(
        small.receive(Millis(2), &late),
        Err(HandshakeError::Unexpected)
    );
    assert_eq!((small.session(), small.unconfirmed()), (session, None));
    confirm(&mut big, Millis(2));
    assert_eq!(big.session(), session);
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
fn the_same_request_gets_the_same_answer_and_nothing_is_sent_again() {
    let (_, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    for now in [1, 5_000, EXPIRY] {
        assert_eq!(sent(b.receive(Millis(now), &message1).unwrap()), message2);
    }
    // La réponse n'est pas renvoyée par `poll`, qui ouvre seulement notre propre demande.
    let ours = sent(b.poll(Millis(EXPIRY)).unwrap());
    assert_eq!(ours[0], 1);
}

#[test]
fn two_requests_or_two_secrets_give_two_reply_keys() {
    let ephemeral = |message: &[u8]| message[1..33].to_vec();
    let mut b = side(SEED_B, SEED_A);
    let first = ephemeral(&sent(b.receive(Millis(0), &other_request(5)).unwrap()));
    let second = ephemeral(&sent(b.receive(Millis(0), &other_request(6)).unwrap()));
    assert_ne!(first, second);
    let mut other = side(SEED_B, SEED_A);
    other.entropy.next = 0x70;
    let third = ephemeral(&sent(other.receive(Millis(0), &other_request(5)).unwrap()));
    assert_ne!(first, third);
}

/// Une demande bien formée qu'aucun des deux nœuds n'a émise.
fn other_request(fill: u8) -> Vec<u8> {
    let mut request = vec![fill; 33];
    request[0] = 1;
    request
}

#[test]
fn other_requests_answered_in_between_do_not_disturb_the_handshake() {
    let (mut a, mut b, message1) = before_message(0);
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    for fill in [5, 6, 7] {
        assert_eq!(
            sent(b.receive(Millis(1), &other_request(fill)).unwrap())[0],
            2
        );
    }
    let message3 = sent(a.receive(Millis(2), &message2).unwrap());
    b.receive(Millis(2), &message3).unwrap();
    confirm(&mut a, Millis(2));
    assert_eq!(a.session(), b.session());
}

#[test]
fn a_neighbor_that_restarted_is_answered_at_once_while_a_confirmation_is_awaited() {
    let (mut a, _, message2) = before_message(1);
    sent(a.receive(Millis(100), &message2).unwrap());
    let mut restarted = side(SEED_B, SEED_A);
    restarted.entropy.next = 0x70;
    let request = sent(restarted.poll(Millis(101)).unwrap());
    let message2 = sent(a.receive(Millis(101), &request).unwrap());
    let message3 = sent(restarted.receive(Millis(101), &message2).unwrap());
    a.receive(Millis(101), &message3).unwrap();
    // La plus grande identité abandonne sa demande quand elle accepte celle du voisin.
    assert_eq!(a.unconfirmed(), None);
    confirm(&mut restarted, Millis(101));
    assert_eq!(a.session(), restarted.session());
}

#[test]
fn a_replayed_or_forged_request_leaves_the_established_session() {
    let (mut a, mut b) = pair();
    let message1 = sent(a.poll(Millis(0)).unwrap());
    let message2 = sent(b.receive(Millis(0), &message1).unwrap());
    let message3 = sent(a.receive(Millis(0), &message2).unwrap());
    b.receive(Millis(0), &message3).unwrap();
    confirm(&mut a, Millis(0));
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

/// Après un abandon, `node` renvoie `message` toutes les 30 s à partir de `start`.
fn assert_slow_resends(node: &mut Handshake<Draws>, start: u64, message: &[u8]) {
    for send in 1..8 {
        let at = start + send * 30_000;
        assert_eq!(node.poll(Millis(at - 1)).unwrap(), Vec::new(), "{send}");
        assert_eq!(sent(node.poll(Millis(at)).unwrap()), message, "{send}");
    }
}

#[test]
fn an_unanswered_request_is_replaced_then_sent_only_every_30_s() {
    let (mut a, mut b, message1) = before_message(0);
    assert_resends(&mut a, 0, &message1);
    let fresh = sent(a.poll(Millis(EXPIRY)).unwrap());
    assert_eq!(fresh[0], 1);
    assert_ne!(fresh, message1);
    assert_slow_resends(&mut a, EXPIRY, &fresh);
    // La demande d'après garde le même rythme.
    let next = EXPIRY + 8 * 30_000;
    assert_eq!(a.poll(Millis(next - 1)).unwrap(), Vec::new());
    let third = sent(a.poll(Millis(next)).unwrap());
    assert_ne!(third, fresh);
    assert_slow_resends(&mut a, next, &third);
    // L'ancienne demande ne compte plus : sa réponse est illisible.
    let late = sent(b.receive(Millis(0), &message1).unwrap());
    assert_eq!(
        a.receive(Millis(next), &late),
        Err(HandshakeError::Unreadable)
    );
}

/// Une demande émise à l'instant `now` est renvoyée 500 ms après, et pas avant : l'attente de
/// départ est revenue.
fn assert_first_retry(node: &mut Handshake<Draws>, now: u64) {
    let request = sent(node.unreadable_frame(Millis(now)).unwrap());
    assert_eq!(node.poll(Millis(now + 499)).unwrap(), Vec::new());
    assert_eq!(sent(node.poll(Millis(now + 500)).unwrap()), request);
}

#[test]
fn a_session_brings_the_first_retry_back() {
    let (mut a, mut b, message1) = before_message(0);
    assert_resends(&mut a, 0, &message1);
    sent(a.poll(Millis(EXPIRY)).unwrap());
    // Le voisin paraît : la plus grande identité répond, puis accepte.
    let request = sent(b.poll(Millis(EXPIRY)).unwrap());
    let message2 = sent(a.receive(Millis(EXPIRY), &request).unwrap());
    let message3 = sent(b.receive(Millis(EXPIRY), &message2).unwrap());
    a.receive(Millis(EXPIRY), &message3).unwrap();
    assert_first_retry(&mut a, EXPIRY + 30_000);
}

#[test]
fn a_confirmed_session_brings_the_first_retry_back() {
    let (mut a, mut b, message1) = before_message(0);
    assert_resends(&mut a, 0, &message1);
    let fresh = sent(a.poll(Millis(EXPIRY)).unwrap());
    let message2 = sent(b.receive(Millis(EXPIRY), &fresh).unwrap());
    sent(a.receive(Millis(EXPIRY), &message2).unwrap());
    a.peer_confirmed(Millis(EXPIRY), FrameKind::Confirmation)
        .unwrap();
    assert_first_retry(&mut a, EXPIRY + 30_000);
}

#[test]
fn an_awaited_confirmation_is_resent_then_given_up() {
    let (mut a, _, message2) = before_message(1);
    let message3 = sent(a.receive(Millis(10), &message2).unwrap());
    assert_resends(&mut a, 10, &message3);
    assert!(a.unconfirmed().is_some());
    let fresh = sent(a.poll(Millis(10 + EXPIRY)).unwrap());
    assert_eq!(fresh[0], 1);
    assert_eq!(a.unconfirmed(), None);
    assert_slow_resends(&mut a, 10 + EXPIRY, &fresh);
}

#[test]
fn an_established_session_sends_nothing_before_its_renewal() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    for now in [0, 500, EXPIRY, 86_399_999] {
        assert_eq!(a.poll(Millis(now)).unwrap(), Vec::new());
        assert_eq!(b.poll(Millis(now)).unwrap(), Vec::new());
    }
}

#[test]
fn an_answer_given_beside_a_session_leaves_nothing_to_send() {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    let kept = b.session();
    sent(b.receive(Millis(0), &other_request(5)).unwrap());
    for now in [500, EXPIRY, EXPIRY * 3] {
        assert_eq!(b.poll(Millis(now)).unwrap(), Vec::new());
    }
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
        Err(HandshakeError::Unreadable)
    );
}

#[test]
fn the_timing_of_the_host_is_followed() {
    let timing = HandshakeTiming {
        first_retry: DelayMillis(7),
        max_retry: DelayMillis(20),
        attempts: NonZeroU8::new(4).unwrap(),
        ..HandshakeTiming::default()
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
    assert_eq!(sent(b.poll(Millis(u64::MAX)).unwrap())[0], 1);
    let message3 = sent(a.receive(Millis(u64::MAX), &message2).unwrap());
    b.receive(Millis(u64::MAX), &message3).unwrap();
    assert_eq!(b.receive(Millis(u64::MAX), &message3).unwrap(), Vec::new());
}

/// Le troisième message qu'un voisin, redémarré avec l'aléa `draw`, répondrait à la réponse de
/// `node` : accepté tant que `node` n'a pas remplacé son secret.
fn captured_third(node: &mut Handshake<Draws>, seed: u8, neighbor: u8, draw: u8) -> Vec<u8> {
    let mut other = side(seed, neighbor);
    other.entropy.next = draw;
    let request = sent(other.poll(Millis(0)).unwrap());
    let message2 = sent(node.receive(Millis(0), &request).unwrap());
    sent(other.receive(Millis(0), &message2).unwrap())
}

/// Chaque rôle : la plus grande identité, puis la plus petite, et son voisin.
const ROLES: [(u8, u8); 2] = [(SEED_A, SEED_B), (SEED_B, SEED_A)];

fn assert_refused_unchanged(node: &mut Handshake<Draws>, third: &[u8]) {
    let held = node.session();
    assert_eq!(
        node.receive(Millis(60_000), third),
        Err(HandshakeError::Unreadable)
    );
    assert_eq!(node.session(), held);
}

#[test]
fn a_third_message_is_refused_once_another_one_has_opened_a_session() {
    for (own, neighbor) in ROLES {
        let mut node = side(own, neighbor);
        let first = captured_third(&mut node, neighbor, own, 0x70);
        let second = captured_third(&mut node, neighbor, own, 0x71);
        node.receive(Millis(0), &second).unwrap();
        assert_refused_unchanged(&mut node, &first);
    }
}

#[test]
fn a_third_message_is_refused_once_our_own_request_has_opened_a_session() {
    for (own, neighbor) in ROLES {
        let mut node = side(own, neighbor);
        let captured = captured_third(&mut node, neighbor, own, 0x70);
        let mut peer = side(neighbor, own);
        complete(&mut node, &mut peer, Millis(0));
        assert_refused_unchanged(&mut node, &captured);
    }
}

#[test]
fn a_replayed_third_message_is_refused_after_a_later_session() {
    for (own, neighbor) in ROLES {
        let mut node = side(own, neighbor);
        let first = captured_third(&mut node, neighbor, own, 0x70);
        node.receive(Millis(0), &first).unwrap();
        let first_session = node.session();
        let second = captured_third(&mut node, neighbor, own, 0x71);
        node.receive(Millis(0), &second).unwrap();
        assert_ne!(node.session(), first_session);
        assert_refused_unchanged(&mut node, &first);
    }
}

#[test]
fn a_replayed_third_message_is_refused_by_a_restarted_responder() {
    for (own, neighbor) in ROLES {
        let mut node = side(own, neighbor);
        let third = captured_third(&mut node, neighbor, own, 0x70);
        node.receive(Millis(0), &third).unwrap();
        let mut restarted = side(own, neighbor);
        restarted.entropy.next = 0x90;
        // Avant toute réponse, il n'a aucun secret ; après, un autre.
        assert_eq!(
            restarted.receive(Millis(0), &third),
            Err(HandshakeError::Unexpected)
        );
        sent(restarted.receive(Millis(0), &other_request(5)).unwrap());
        assert_refused_unchanged(&mut restarted, &third);
    }
}

#[test]
fn without_entropy_a_third_message_opens_nothing_and_can_be_sent_again() {
    let (_, mut b, message3) = before_message(2);
    b.entropy.failing = true;
    assert_eq!(
        b.receive(Millis(1), &message3),
        Err(HandshakeError::Entropy(EntropyError))
    );
    assert_eq!(b.session(), None);
    b.entropy.failing = false;
    let actions = b.receive(Millis(2), &message3).unwrap();
    assert_eq!(actions.len(), 2);
    assert!(b.session().is_some());
}

#[test]
fn without_entropy_a_confirmation_opens_nothing_and_the_next_frame_retries() {
    let (mut a, _, message2) = before_message(1);
    let message3 = sent(a.receive(Millis(0), &message2).unwrap());
    let kept = a.unconfirmed();
    a.entropy.failing = true;
    assert_eq!(
        a.peer_confirmed(Millis(0), FrameKind::Confirmation),
        Err(EntropyError)
    );
    assert_eq!((a.session(), a.unconfirmed()), (None, kept));
    // La poignée de main en attente est intacte.
    assert_eq!(sent(a.poll(Millis(500)).unwrap()), message3);
    a.entropy.failing = false;
    confirm(&mut a, Millis(500));
    assert_eq!(a.session(), kept);
}

/// La plus petite identité attend la confirmation de sa demande, envoyée à l'instant 0, et a
/// entre-temps ouvert la session de son voisin redémarré, qu'elle rend.
fn doubtful() -> (Handshake<Draws>, SessionId) {
    let (_, mut node) = pair();
    let request = sent(node.poll(Millis(0)).unwrap());
    let message2 = sent(side(SEED_A, SEED_B).receive(Millis(0), &request).unwrap());
    sent(node.receive(Millis(0), &message2).unwrap());
    let third = captured_third(&mut node, SEED_A, SEED_B, 0x70);
    node.receive(Millis(0), &third).unwrap();
    let held = node.session().unwrap();
    assert_ne!(node.unconfirmed(), Some(held));
    assert!(node.unconfirmed().is_some());
    (node, held)
}

/// Les envois restants du troisième message, jusqu'à la veille de l'abandon.
fn resend_until_expiry(node: &mut Handshake<Draws>) {
    for at in &SENDS[1..] {
        assert_eq!(sent(node.poll(Millis(*at)).unwrap())[0], 3, "{at}");
    }
    assert_eq!(node.poll(Millis(EXPIRY - 1)).unwrap(), Vec::new());
}

#[test]
fn a_session_no_frame_proved_is_closed_when_our_request_is_given_up() {
    let (mut node, held) = doubtful();
    resend_until_expiry(&mut node);
    assert_eq!(node.session(), Some(held));
    assert_eq!(
        node.poll(Millis(EXPIRY)).unwrap(),
        vec![Action::Closed(held)]
    );
    assert_eq!((node.session(), node.unconfirmed()), (None, None));
    let fresh = sent(node.poll(Millis(EXPIRY)).unwrap());
    assert_eq!(fresh[0], 1);
    assert_slow_resends(&mut node, EXPIRY, &fresh);
}

#[test]
fn a_session_proved_by_a_frame_is_kept() {
    let (mut node, held) = doubtful();
    node.session_proven(Millis(0), FrameKind::Confirmation);
    resend_until_expiry(&mut node);
    assert_eq!(node.poll(Millis(EXPIRY)).unwrap(), Vec::new());
    assert_eq!((node.session(), node.unconfirmed()), (Some(held), None));
}

#[test]
fn a_frame_under_our_own_keys_brings_our_own_session_back() {
    let (mut node, held) = doubtful();
    let own = node.unconfirmed();
    confirm(&mut node, Millis(0));
    assert_eq!((node.session(), node.unconfirmed()), (own, None));
    assert_ne!(own, Some(held));
    assert_eq!(node.poll(Millis(EXPIRY)).unwrap(), Vec::new());
    assert_eq!(node.session(), own);
}

#[test]
fn the_closing_is_reported_even_without_entropy() {
    let (mut node, held) = doubtful();
    resend_until_expiry(&mut node);
    node.entropy.failing = true;
    assert_eq!(
        node.poll(Millis(EXPIRY)).unwrap(),
        vec![Action::Closed(held)]
    );
    assert_eq!(
        node.poll(Millis(EXPIRY)),
        Err(HandshakeError::Entropy(EntropyError))
    );
}

mod doubt;
mod erasure;
mod frames;
mod network;
mod secret;

const DAY: u64 = 86_400_000;
const HOUR: u64 = 3_600_000;
const BACKUP: u64 = 1_800_000;

/// `a` et `b` sur une session ouverte à l'instant zéro, et lequel a le plus petit `NodeId`.
fn renewable() -> (Handshake<Draws>, Handshake<Draws>) {
    let (mut a, mut b) = pair();
    complete(&mut a, &mut b, Millis(0));
    if a.identity.node().0 <= a.neighbor.0 {
        (a, b)
    } else {
        (b, a)
    }
}

#[test]
fn renewal_is_asked_at_24_h_by_the_smaller_node_id_and_30_min_later_by_the_other() {
    let (mut small, mut large) = renewable();
    for (node, due) in [(&mut small, DAY), (&mut large, DAY + BACKUP)] {
        let session = node.session();
        assert_eq!(node.poll(Millis(due - 1)).unwrap(), Vec::new());
        assert_eq!(sent(node.poll(Millis(due)).unwrap())[0], 1);
        assert_eq!(node.session(), session, "la session reste en place");
    }
}

/// Envoie puis abandonne la demande de renouvellement de `node`, dès `now` ; rend l'instant de
/// l'abandon.
fn give_up_renewal(node: &mut Handshake<Draws>, mut now: u64) -> u64 {
    assert_eq!(sent(node.poll(Millis(now)).unwrap())[0], 1);
    // Huit envois au plus, 30 s d'écart au plus : 100 tours suffisent largement.
    for _ in 0..100 {
        now += 30_000;
        node.poll(Millis(now)).unwrap();
        if node.pending.is_none() {
            return now;
        }
    }
    panic!("demande jamais abandonnée");
}

#[test]
fn a_given_up_renewal_is_asked_again_1_h_later() {
    let (mut node, _) = renewable();
    let given_up = give_up_renewal(&mut node, DAY);
    assert_eq!(node.poll(Millis(given_up + HOUR - 1)).unwrap(), Vec::new());
    assert_eq!(sent(node.poll(Millis(given_up + HOUR)).unwrap())[0], 1);
}

#[test]
fn a_clock_that_goes_back_after_giving_up_adds_no_longer_wait() {
    let (mut node, _) = renewable();
    give_up_renewal(&mut node, 2 * DAY);
    // L'heure recule d'un jour : l'attente d'une heure se compte de l'heure reculée.
    let back = DAY + HOUR;
    assert_eq!(node.poll(Millis(back)).unwrap(), Vec::new());
    assert_eq!(node.poll(Millis(back + HOUR - 1)).unwrap(), Vec::new());
    assert_eq!(node.poll(Millis(back + HOUR)).unwrap().len(), 1);
}

#[test]
fn a_session_replaced_from_23_h_50_on_counts_as_renewed() {
    let node = side(SEED_A, SEED_B);
    assert!(!node.is_renewal(DelayMillis(DAY - 600_001)));
    assert!(node.is_renewal(DelayMillis(DAY - 600_000)));
}
