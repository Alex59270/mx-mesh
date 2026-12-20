use mx_core::{AuthorFingerprint, CustodyAck, CustodyAckError, Hlc, ParentPrefix, PublicKey};
use mx_crypto::{
    author_fingerprint, custody_ack_message, sign_custody_ack, verify_custody_ack,
    CustodyVerifyError, Ed25519Signer,
};
use mx_ports::Signer;

const GUARDIAN_SEED: [u8; 32] = [0x11; 32];
const OTHER_SEED: [u8; 32] = [0x22; 32];
const HLC: u64 = 0x019b_76da_a800_0001;

fn signer(seed: [u8; 32]) -> Ed25519Signer {
    Ed25519Signer::from_seed(seed)
}

fn prefix(byte: u8) -> ParentPrefix {
    ParentPrefix([byte; 16])
}

#[test]
fn a_signed_ack_verifies_and_sorts_its_prefixes() {
    let signer = signer(GUARDIAN_SEED);
    let ack = sign_custody_ack(
        Hlc::from_raw(HLC),
        vec![prefix(2), prefix(1), prefix(2)],
        &signer,
    )
    .expect("accusé signé");
    assert_eq!(ack.guardian(), author_fingerprint(&signer.public_key()));
    assert_eq!(ack.hlc(), Hlc::from_raw(HLC));
    assert_eq!(ack.prefixes(), &[prefix(1), prefix(2)]);
    assert_eq!(verify_custody_ack(&signer.public_key(), &ack), Ok(()));
}

#[test]
fn the_signed_message_is_context_fingerprint_hlc_and_prefixes() {
    let fp = AuthorFingerprint([0xaa; 4]);
    let hlc = Hlc::from_raw(HLC);
    let prefixes = [prefix(1), prefix(2), prefix(3)];
    let message = custody_ack_message(fp, hlc, &prefixes);
    assert_eq!(&message[..17], b"mx/v1/sig-custody");
    assert_eq!(message.len(), 17 + 4 + 8 + 16 * prefixes.len());
    assert_eq!(&message[17..21], &fp.0);
    assert_eq!(&message[21..29], &hlc.to_raw().to_be_bytes());
    assert_eq!(&message[29..45], &prefixes[0].0);
    assert_eq!(&message[45..61], &prefixes[1].0);
    assert_eq!(&message[61..77], &prefixes[2].0);
}

#[test]
fn another_key_another_message_or_another_context_does_not_verify() {
    let guardian = signer(GUARDIAN_SEED);
    let ack = sign_custody_ack(Hlc::from_raw(HLC), vec![prefix(1)], &guardian).expect("accusé");

    let other = signer(OTHER_SEED).public_key();
    assert_eq!(
        verify_custody_ack(&other, &ack),
        Err(CustodyVerifyError::GuardianMismatch {
            claimed: ack.guardian(),
            actual: author_fingerprint(&other),
        })
    );

    let mut signature = *ack.signature();
    signature.0[0] ^= 0x01;
    let tampered = CustodyAck::new(
        ack.guardian(),
        ack.hlc(),
        ack.prefixes().to_vec(),
        signature,
    )
    .expect("accusé");
    assert_eq!(
        verify_custody_ack(&guardian.public_key(), &tampered),
        Err(CustodyVerifyError::InvalidSignature)
    );

    let changed_hlc = CustodyAck::new(
        ack.guardian(),
        Hlc::from_raw(HLC + 1),
        ack.prefixes().to_vec(),
        *ack.signature(),
    )
    .expect("accusé");
    assert_eq!(
        verify_custody_ack(&guardian.public_key(), &changed_hlc),
        Err(CustodyVerifyError::InvalidSignature)
    );

    let fp = ack.guardian();
    let message = custody_ack_message(fp, ack.hlc(), ack.prefixes());
    let data = &message[17..];
    let wrong = guardian.sign(&[b"mx/v1/sig-op".as_slice(), data].concat());
    let other_context =
        CustodyAck::new(fp, ack.hlc(), ack.prefixes().to_vec(), wrong).expect("accusé");
    assert_eq!(
        verify_custody_ack(&guardian.public_key(), &other_context),
        Err(CustodyVerifyError::InvalidSignature)
    );
}

#[test]
fn an_unusable_guardian_key_is_refused() {
    let guardian = signer(GUARDIAN_SEED);
    let ack = sign_custody_ack(Hlc::from_raw(HLC), vec![prefix(1)], &guardian).expect("accusé");
    let invalid = PublicKey([0; 32]);
    assert!(matches!(
        verify_custody_ack(&invalid, &ack),
        Err(CustodyVerifyError::Key(_))
    ));
}

#[test]
fn the_fingerprint_must_match_the_guardian_key() {
    let guardian = signer(GUARDIAN_SEED);
    let other = signer(OTHER_SEED);
    let fp_other = author_fingerprint(&other.public_key());
    let hlc = Hlc::from_raw(HLC);
    let prefixes = vec![prefix(1)];
    let message = custody_ack_message(fp_other, hlc, &prefixes);
    let signature = guardian.sign(&message);
    let other_fingerprint = CustodyAck::new(fp_other, hlc, prefixes, signature).expect("accusé");
    assert_eq!(
        verify_custody_ack(&guardian.public_key(), &other_fingerprint),
        Err(CustodyVerifyError::GuardianMismatch {
            claimed: fp_other,
            actual: author_fingerprint(&guardian.public_key()),
        })
    );
}

#[test]
fn signing_refuses_empty_or_too_many_prefixes() {
    let guardian = signer(GUARDIAN_SEED);
    let five: Vec<ParentPrefix> = (1..=5_u8).map(prefix).collect();
    let ack = sign_custody_ack(Hlc::from_raw(HLC), five.clone(), &guardian)
        .expect("cinq préfixes tiennent dans un accusé");
    assert_eq!(ack.prefixes(), five.as_slice());
    let mut duplicated = five.clone();
    duplicated.push(prefix(5));
    let ack = sign_custody_ack(Hlc::from_raw(HLC), duplicated, &guardian)
        .expect("un doublon est dédoublonné avant le plafond");
    assert_eq!(ack.prefixes(), five.as_slice());
    assert_eq!(
        sign_custody_ack(Hlc::from_raw(HLC), Vec::new(), &guardian),
        Err(CustodyAckError::Empty)
    );
    let six: Vec<ParentPrefix> = (1..=6).map(prefix).collect();
    assert_eq!(
        sign_custody_ack(Hlc::from_raw(HLC), six, &guardian),
        Err(CustodyAckError::TooMany(6))
    );
}
