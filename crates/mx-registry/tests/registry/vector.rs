//! Vecteur de référence : enrôlement de la clé de graine `[0x01; 32]` par la clé
//! d'administration de graine `[0xa1; 32]`, théâtre `t1`, HLC 2026-01-01T00:00:00Z.
//! Octets et signature régénérés par le code ; `OpId` recoupé avec SHA-256 de Python
//! (`hashlib`) sur l'encodage de l'opération.

use mx_core::{EntityPrefix, Envelope, Hlc, OpId, Priority, Signature};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_registry::Registry;

use super::support::{
    acl_name, enrolment, hex_bytes as hex, name, revocation, ADMIN_A, NODE, OUTSIDER,
};

const FORMAT: &str = include_str!("../../../../docs/FORMAT.md");
const OP_ID: &str = "7c692066058b37a4c40425442ca841494bbdb05347804cdc376dceb19a451fce";
const SIGNATURE: &str = "f93c372b7e924f1e1434720a8c2184011fe1ba7782000a7516de6be8da148548574913e5b60a22e7d8c0f8aeb09ddbd641b5f01acc5b4379b821e181d4b0260f";
const ENVELOPE: &str = "840100880178222f74312f5f6d782f73746174652f6b65792f36313731613761666133653232323163801b019b76daa80000005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a501025826a200000258208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c5840f93c372b7e924f1e1434720a8c2184011fe1ba7782000a7516de6be8da148548574913e5b60a22e7d8c0f8aeb09ddbd641b5f01acc5b4379b821e181d4b0260f";
const REFERENCE_HLC: u64 = 1_767_225_600_000 << 16;
const REFERENCE_FINGERPRINT: &str = "6171a7afa3e2221c";

fn format_block(tag: &str) -> Vec<u8> {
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
    bytes
}

fn reference() -> mx_core::Operation {
    mx_core::Operation::new(
        name("t1", &NODE.public())
            .parse()
            .expect("nom de référence"),
        Vec::new(),
        Hlc::from_raw(1_767_225_600_000 << 16),
        ADMIN_A.public(),
        Priority::Flash,
        enrolment(NODE).payload,
    )
    .expect("state sans parent")
}

#[test]
fn sealing_the_reference_enrolment_gives_its_committed_bytes() {
    let signer = Ed25519Signer::from_seed([ADMIN_A.0; 32]);
    let envelope = seal(&reference(), &signer).expect("auteur du signataire");
    assert_eq!(
        op_id(&reference()),
        OpId(hex(OP_ID).try_into().expect("32"))
    );
    assert_eq!(
        envelope,
        Envelope::Unit {
            op: reference(),
            signature: Signature(hex(SIGNATURE).try_into().expect("64")),
        }
    );
    assert_eq!(envelope.encode(), hex(ENVELOPE));
}

#[test]
fn the_acl_grant_payload_is_the_committed_vector() {
    let prefix: EntityPrefix = "c42/state".parse().expect("préfixe");
    let payload = mx_registry::acl_grant_payload(&NODE.public(), &prefix).expect("contenu");
    let expected = format_block("octroi-acl");
    assert_eq!(payload, expected);
    assert_eq!(payload.len(), 49);
}

#[test]
fn the_acl_retraction_payload_is_the_committed_vector() {
    let prefix: EntityPrefix = "c42/state".parse().expect("préfixe");
    let payload =
        mx_registry::acl_retraction_payload(&NODE.public(), &prefix, Hlc::from_raw(REFERENCE_HLC))
            .expect("contenu");
    let expected = format_block("retrait-acl");
    assert_eq!(payload, expected);
    assert_eq!(payload.len(), 59);
}

#[test]
fn the_acl_constructors_produce_the_committed_name_and_payloads() {
    let prefix: EntityPrefix = "c42/state".parse().expect("préfixe");
    let (grant_name, grant_payload) =
        mx_registry::acl_grant("t1", &NODE.public(), &prefix).expect("octroi");
    assert_eq!(grant_name.as_str(), acl_name("t1", &NODE.public()));
    assert_eq!(
        grant_name.as_str(),
        format!("/t1/_mx/state/acl/{REFERENCE_FINGERPRINT}")
    );
    assert_eq!(
        grant_name,
        mx_registry::acl_entity_name("t1", &NODE.public()).expect("nom")
    );
    assert_eq!(grant_payload, format_block("octroi-acl"));
    assert!(
        FORMAT.contains(&format!("(empreinte `{REFERENCE_FINGERPRINT}`)")),
        "empreinte de la prose §9"
    );

    let (retraction_name, retraction_payload) =
        mx_registry::acl_retraction("t1", &NODE.public(), &prefix, Hlc::from_raw(REFERENCE_HLC))
            .expect("retrait");
    assert_eq!(retraction_name, grant_name);
    assert_eq!(
        retraction_payload,
        mx_registry::acl_retraction_payload(&NODE.public(), &prefix, Hlc::from_raw(REFERENCE_HLC))
            .expect("contenu")
    );
    assert_eq!(retraction_payload, format_block("retrait-acl"));
}

#[test]
fn the_committed_enrolment_opens_and_is_admitted() {
    let envelope = Envelope::decode(&hex(ENVELOPE)).expect("canonique");
    let verified = open(envelope).expect("signature valide");
    let mut registry = Registry::new("t1", [ADMIN_A.public()]).expect("théâtre valide");
    registry.admit(&verified).expect("enrôlement valide");
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(0)));
    assert!(!registry.is_authorized(&OUTSIDER.public(), Hlc::from_raw(0)));
}

#[test]
fn the_expiring_enrolment_payload_is_the_committed_vector() {
    let payload =
        mx_registry::enrolment_payload_with_expiry(&NODE.public(), Hlc::from_raw(REFERENCE_HLC))
            .expect("contenu d'enrôlement expirant");
    assert_eq!(payload, format_block("enrolement-expirant"));
    assert_eq!(payload.len(), 48);
}

#[test]
fn the_expiring_enrolment_constructor_produces_the_same_name_and_payload() {
    let (name, payload) =
        mx_registry::enrolment_with_expiry("t1", &NODE.public(), Hlc::from_raw(REFERENCE_HLC))
            .expect("enrôlement expirant");
    assert_eq!(
        name.as_str(),
        format!("/t1/_mx/state/key/{REFERENCE_FINGERPRINT}")
    );
    assert_eq!(
        name,
        mx_registry::key_entity_name("t1", &NODE.public()).expect("nom de référence")
    );
    assert_eq!(payload, format_block("enrolement-expirant"));
    assert!(
        FORMAT.contains(&format!("(empreinte `{REFERENCE_FINGERPRINT}`)")),
        "empreinte de la prose §9"
    );
}

/// Révocation de la même clé, même auteur, d'horizon 2026-01-01T00:00:00Z, écrite une
/// milliseconde après l'horizon ; calculée de la même façon.
mod revocation {
    use super::*;

    const OP_ID: &str = "c7b8d69a191d027a7ebec302eced58d0adeaa27fc6a2103c9497b7cc476a1e98";
    const SIGNATURE: &str = "9523d1bd65ffcf6aa72f5fac0fe9621dbfad71d5b06fc5f1d8c546c9d80d9ca2c745703956443da383a030d76cb4d6ecd33fc5eb3751a0672b5b11df83903d0d";
    const ENVELOPE: &str = "840100880178222f74312f5f6d782f73746174652f6b65792f36313731613761666133653232323163801b019b76daa80100005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a501025830a30001011b019b76daa80000000258208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c58409523d1bd65ffcf6aa72f5fac0fe9621dbfad71d5b06fc5f1d8c546c9d80d9ca2c745703956443da383a030d76cb4d6ecd33fc5eb3751a0672b5b11df83903d0d";
    const HORIZON: u64 = 1_767_225_600_000 << 16;

    fn reference() -> mx_core::Operation {
        mx_core::Operation::new(
            name("t1", &NODE.public())
                .parse()
                .expect("nom de référence"),
            Vec::new(),
            Hlc::from_raw(HORIZON + (1 << 16)),
            ADMIN_A.public(),
            Priority::Flash,
            revocation(NODE, HORIZON).payload,
        )
        .expect("state sans parent")
    }

    #[test]
    fn sealing_the_reference_revocation_gives_its_committed_bytes() {
        let signer = Ed25519Signer::from_seed([ADMIN_A.0; 32]);
        let envelope = seal(&reference(), &signer).expect("auteur du signataire");
        assert_eq!(
            op_id(&reference()),
            OpId(hex(OP_ID).try_into().expect("32"))
        );
        assert_eq!(
            envelope,
            Envelope::Unit {
                op: reference(),
                signature: Signature(hex(SIGNATURE).try_into().expect("64")),
            }
        );
        assert_eq!(envelope.encode(), hex(ENVELOPE));
    }

    #[test]
    fn the_committed_revocation_opens_and_cuts_the_key_after_its_horizon() {
        let mut registry = Registry::new("t1", [ADMIN_A.public()]).expect("théâtre valide");
        registry
            .admit(&enrolment(NODE).signed_by(ADMIN_A))
            .expect("enrôlement");
        let envelope = Envelope::decode(&hex(ENVELOPE)).expect("canonique");
        registry
            .admit(&open(envelope).expect("signature valide"))
            .expect("révocation valide");
        assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(HORIZON)));
        assert!(!registry.is_authorized(&NODE.public(), Hlc::from_raw(HORIZON + 1)));
    }
}
