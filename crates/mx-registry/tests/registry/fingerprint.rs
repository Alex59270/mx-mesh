//! Empreinte du registre : deux registres de même contenu ont la même empreinte, quel que
//! soit l'ordre de réception, et tout écart de contenu en change une.

use mx_core::Hlc;
use mx_core::{Operation, Priority};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_registry::{Registry, RegistryFingerprint};

use super::support::{
    enrolment, enrolment_expiring, public_key, registry, revocation, revocation_of, ADMIN_A,
    ADMIN_B, ADMIN_C, NODE, OTHER_NODE,
};

const FORMAT: &str = include_str!("../../../../docs/FORMAT.md");

/// Lit l'empreinte de la trame `05` d'un bloc hex de `docs/FORMAT.md` : étiquette, `bstr(32)`,
/// puis les 32 octets.
fn format_fingerprint(tag: &str) -> RegistryFingerprint {
    let opening = format!("```hex {tag}");
    let mut lines = FORMAT.lines().skip_while(|line| line.trim_end() != opening);
    assert!(lines.next().is_some(), "bloc `{tag}` absent de FORMAT.md");
    let mut bytes = Vec::new();
    for line in lines.take_while(|line| !line.starts_with("```")) {
        let content = line.split('|').next().unwrap_or_default().trim();
        let digits: String = content.split_whitespace().collect();
        assert!(
            digits.chars().all(|ch| matches!(ch, '0'..='9' | 'a'..='f')),
            "bloc `{tag}` : octets illisibles dans {line:?}"
        );
        bytes.extend(
            (0..digits.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(&digits[at..at + 2], 16).expect("hexadécimal")),
        );
    }
    assert_eq!(bytes.len(), 35, "bloc `{tag}` : trame 05 attendue");
    let raw: [u8; 32] = bytes[3..].try_into().expect("32 octets");
    RegistryFingerprint::new(raw)
}

fn empty() -> Registry {
    Registry::new("t1", [ADMIN_A.public()]).expect("théâtre valide")
}

fn enrolled(target: super::support::Key) -> Registry {
    let mut registry = empty();
    registry
        .admit(&enrolment(target).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    registry
}

fn revoked(target: super::support::Key, horizon: u64) -> Registry {
    let mut registry = enrolled(target);
    registry
        .admit(&revocation(target, horizon).at(1_001).signed_by(ADMIN_A))
        .expect("révocation valide");
    registry
}

/// Théâtre `t1`, ancre de graine `0xa1` × 32, enrôlement de la clé publique de graine
/// `0x07` × 32 par cette ancre à l'HLC 1000. Vecteur décrit dans `docs/FORMAT.md` §11.
fn reference() -> Registry {
    let admin = Ed25519Signer::from_seed([0xa1; 32]);
    let target = public_key("ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c");
    let (name, payload) = mx_registry::enrolment("t1", &target).expect("enrôlement");
    let op = Operation::new(
        name,
        Vec::new(),
        Hlc::from_raw(1_000),
        ADMIN_A.public(),
        Priority::Flash,
        payload,
    )
    .expect("opération valide");
    let verified = open(seal(&op, &admin).expect("signature")).expect("ouverture");
    let mut registry = Registry::new("t1", [ADMIN_A.public()]).expect("théâtre");
    registry.admit(&verified).expect("admission");
    registry
}

/// Même registre de référence, avec `expires_at` égal à 2 000 (vecteur de `docs/FORMAT.md` §11).
fn reference_with_expiry() -> Registry {
    let admin = Ed25519Signer::from_seed([0xa1; 32]);
    let target = public_key("ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c");
    let payload = super::support::enrol_payload_expiring(&target, 2_000);
    let op = Operation::new(
        mx_registry::key_entity_name("t1", &target).expect("nom"),
        Vec::new(),
        Hlc::from_raw(1_000),
        ADMIN_A.public(),
        Priority::Flash,
        payload,
    )
    .expect("opération valide");
    let verified = open(seal(&op, &admin).expect("signature")).expect("ouverture");
    let mut registry = Registry::new("t1", [ADMIN_A.public()]).expect("théâtre");
    registry.admit(&verified).expect("admission");
    registry
}

fn reference_with_revocation() -> Registry {
    let admin = Ed25519Signer::from_seed([0xa1; 32]);
    let target = public_key("ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c");
    let (name, payload) =
        mx_registry::revocation("t1", &target, Hlc::from_raw(500)).expect("révocation");
    let op = Operation::new(
        name,
        Vec::new(),
        Hlc::from_raw(1_000),
        ADMIN_A.public(),
        Priority::Flash,
        payload,
    )
    .expect("opération valide");
    let verified = open(seal(&op, &admin).expect("signature")).expect("ouverture");
    let mut registry = reference();
    registry.admit(&verified).expect("admission");
    registry
}

#[test]
fn the_fingerprint_of_the_reference_registry_with_revocation_is_the_committed_vector() {
    assert_eq!(
        reference_with_revocation().fingerprint(),
        format_fingerprint("trame-empreinte-registre-revocation")
    );
}

#[test]
fn the_fingerprint_of_the_reference_registry_with_expiry_is_the_committed_vector() {
    let expected = format_fingerprint("trame-empreinte-registre-expirant");
    assert_eq!(reference_with_expiry().fingerprint(), expected);
    assert_eq!(
        reference_with_expiry().fingerprint(),
        reference_with_expiry().fingerprint()
    );
}

#[test]
fn the_fingerprint_covers_the_expiry_and_its_absence() {
    let with = |expires_at| {
        let mut registry = empty();
        registry
            .admit(&enrolment_expiring(NODE, expires_at).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
    };
    let without = enrolled(NODE);
    assert_ne!(without.fingerprint(), with(5_000).fingerprint());
    assert_ne!(with(5_000).fingerprint(), with(6_000).fingerprint());
    assert_ne!(with(5_000).fingerprint(), with(0).fingerprint());
}

#[test]
fn the_fingerprint_of_expiring_enrolments_does_not_depend_on_the_order() {
    let forward = {
        let mut registry = registry();
        registry
            .admit(&enrolment_expiring(NODE, 5_000).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
            .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_B))
            .expect("enrôlement valide");
        registry
    };
    let backward = {
        let mut registry = registry();
        registry
            .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_B))
            .expect("enrôlement valide");
        registry
            .admit(&enrolment_expiring(NODE, 5_000).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
    };
    assert_eq!(forward.fingerprint(), backward.fingerprint());
}

#[test]
fn the_fingerprint_of_the_reference_registry_is_the_committed_vector() {
    let expected = format_fingerprint("trame-empreinte-registre");
    let fingerprint = reference().fingerprint();
    assert_eq!(fingerprint, expected);
    assert_eq!(fingerprint.as_bytes(), expected.as_bytes());
}

#[test]
fn the_same_content_gives_the_same_fingerprint_and_any_change_another_one() {
    let base = empty();
    assert_eq!(base.fingerprint(), empty().fingerprint());

    let fingerprints: Vec<RegistryFingerprint> = vec![
        base.fingerprint(),
        Registry::new("t2", [ADMIN_A.public()])
            .expect("théâtre valide")
            .fingerprint(),
        Registry::new("t1", [ADMIN_B.public()])
            .expect("théâtre valide")
            .fingerprint(),
        enrolled(NODE).fingerprint(),
        enrolled(OTHER_NODE).fingerprint(),
        revoked(NODE, 10).fingerprint(),
        revoked(NODE, 20).fingerprint(),
    ];
    for (index, first) in fingerprints.iter().enumerate() {
        for second in fingerprints.iter().skip(index + 1) {
            assert_ne!(first, second, "{index} et son suivant");
        }
    }
}

#[test]
fn the_fingerprint_does_not_depend_on_the_order_of_reception() {
    let one = || {
        let mut registry = registry();
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
            .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_B))
            .expect("enrôlement valide");
        registry
            .admit(&revocation(NODE, 5).at(2_000).signed_by(ADMIN_A))
            .expect("révocation valide");
        registry
    };
    let other = || {
        let mut registry = registry();
        registry
            .admit(&revocation(NODE, 5).at(2_000).signed_by(ADMIN_A))
            .expect("révocation valide");
        registry
            .admit(&enrolment(OTHER_NODE).signed_by(ADMIN_B))
            .expect("enrôlement valide");
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
    };
    assert_eq!(one().fingerprint(), other().fingerprint());
    assert!(one().is_authorized(&NODE.public(), Hlc::from_raw(5)));
    assert!(!one().is_authorized(&NODE.public(), Hlc::from_raw(6)));
}

#[test]
fn the_fingerprint_covers_the_anchor_order_the_enrolment_author_and_its_hlc() {
    let anchored = |keys: [super::support::Key; 2]| {
        let mut registry =
            Registry::new("t1", [keys[0].public(), keys[1].public()]).expect("théâtre valide");
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
    };
    assert_eq!(
        anchored([ADMIN_A, ADMIN_B]).fingerprint(),
        anchored([ADMIN_B, ADMIN_A]).fingerprint()
    );

    let mut by_b = Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public()]).expect("théâtre");
    by_b.admit(&enrolment(NODE).signed_by(ADMIN_B))
        .expect("enrôlement valide");
    let mut later = Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public()]).expect("théâtre");
    later
        .admit(&enrolment(NODE).at(2_000).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    let reference = anchored([ADMIN_A, ADMIN_B]);
    assert_ne!(reference.fingerprint(), by_b.fingerprint());
    assert_ne!(reference.fingerprint(), later.fingerprint());
    assert_ne!(
        revoked(NODE, 10).fingerprint(),
        revoked(OTHER_NODE, 10).fingerprint()
    );
}

#[test]
fn the_fingerprint_changes_on_a_partial_administration_revocation_vote() {
    let three_admins = || {
        Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public(), ADMIN_C.public()])
            .expect("théâtre valide")
    };
    let base = {
        let mut registry = three_admins();
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement valide");
        registry
    };
    let voted = |author: super::support::Key, hlc: u64, horizon: u64| {
        let mut registry = base.clone();
        registry
            .admit(
                &revocation_of(&ADMIN_C.public(), horizon)
                    .at(hlc)
                    .signed_by(author),
            )
            .expect("vote valide");
        registry
    };
    let by_a = voted(ADMIN_A, 1_000, 500);
    let by_b = voted(ADMIN_B, 1_000, 500);
    let other_hlc = voted(ADMIN_A, 1_001, 500);
    let other_horizon = voted(ADMIN_A, 1_000, 400);
    for registry in [&by_a, &by_b, &other_hlc, &other_horizon] {
        assert_eq!(registry.revocation_horizon(&ADMIN_C.public()), None);
    }
    let fingerprints = [
        base.fingerprint(),
        by_a.fingerprint(),
        by_b.fingerprint(),
        other_hlc.fingerprint(),
        other_horizon.fingerprint(),
    ];
    for (index, first) in fingerprints.iter().enumerate() {
        for second in fingerprints.iter().skip(index + 1) {
            assert_ne!(first, second, "vote partiel {index} et un autre");
        }
    }
}

#[test]
fn the_fingerprint_changes_on_a_partial_deep_revocation_vote() {
    let deep_op = Hlc::from_raw(200_000_000_u64 << 16);
    let deep_horizon = Hlc::from_raw((200_000_000_u64 - 86_400_001) << 16);
    let mut base = Registry::new("t1", [ADMIN_A.public(), ADMIN_B.public(), ADMIN_C.public()])
        .expect("théâtre valide");
    base.admit(&enrolment(NODE).signed_by(ADMIN_A))
        .expect("enrôlement valide");
    let mut voted = base.clone();
    voted
        .admit(
            &revocation_of(&NODE.public(), deep_horizon.to_raw())
                .at(deep_op.to_raw())
                .signed_by(ADMIN_A),
        )
        .expect("vote valide");
    assert_eq!(voted.revocation_horizon(&NODE.public()), None);
    assert_ne!(base.fingerprint(), voted.fingerprint());
}

#[test]
fn the_fingerprint_prose_of_the_document_matches_the_committed_blocks() {
    let joined = FORMAT.split_whitespace().collect::<Vec<_>>().join(" ");
    for tag in [
        "trame-empreinte-registre",
        "trame-empreinte-registre-expirant",
        "trame-empreinte-registre-revocation",
    ] {
        let fingerprint = format_fingerprint(tag);
        let hex: String = fingerprint
            .as_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert!(
            joined.contains(&format!("(empreinte `{hex}`)")),
            "prose de `{tag}` : empreinte `{hex}` absente"
        );
    }
}
