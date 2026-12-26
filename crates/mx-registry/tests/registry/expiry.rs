//! Expiration optionnelle `expires_at` des enrôlements : sémantique d'autorisation, contenu
//! CBOR canonique et budget de forme 3.

use super::support::{
    authorized, enrol_payload_expiring, enrolment, enrolment_expiring, hex_bytes, name, registry,
    revocation, Draft, ADMIN_A, ADMIN_B, NODE, OTHER_NODE,
};
use mx_core::Hlc;
use mx_crypto::compress;
use mx_registry::RegistryError;

const EXPIRY: u64 = 5_000;
const REFERENCE_HLC: u64 = 0x019b_76da_a800_0000;

fn refused_content(content: &[u8]) -> RegistryError {
    let mut registry = registry();
    let before = registry.clone();
    let error = registry
        .admit(
            &Draft {
                payload: content.to_vec(),
                ..enrolment(NODE)
            }
            .signed_by(ADMIN_A),
        )
        .expect_err("contenu refusé");
    assert_eq!(registry, before);
    error
}

fn expiring_content(expiry_entry: &[u8]) -> Vec<u8> {
    let key = NODE.public();
    [
        &[0xa3, 0x00, 0x00, 0x02, 0x58, 0x20][..],
        &key.0,
        expiry_entry,
    ]
    .concat()
}

#[test]
fn an_enrolment_with_expiry_authorizes_up_to_expires_at_and_not_beyond() {
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, EXPIRY).signed_by(ADMIN_A))
        .expect("enrôlement expirant");
    for hlc in [0, 1, EXPIRY - 1, EXPIRY] {
        assert!(authorized(&registry, NODE, hlc), "hlc {hlc}");
    }
    for hlc in [EXPIRY + 1, 10_000, u64::MAX] {
        assert!(!authorized(&registry, NODE, hlc), "hlc {hlc}");
    }
}

#[test]
fn expiry_zero_authorizes_only_hlc_zero() {
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, 0).signed_by(ADMIN_A))
        .expect("enrôlement expirant à zéro");
    assert!(authorized(&registry, NODE, 0));
    assert!(!authorized(&registry, NODE, 1));
    assert!(!authorized(&registry, NODE, u64::MAX));
}

#[test]
fn a_new_enrolment_without_expiry_renews_an_expired_key() {
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, EXPIRY).signed_by(ADMIN_A))
        .expect("enrôlement expirant");
    assert!(!authorized(&registry, NODE, EXPIRY + 1));
    registry
        .admit(&enrolment(NODE).at(2_000).signed_by(ADMIN_B))
        .expect("renouvellement");
    assert!(authorized(&registry, NODE, EXPIRY + 1));
    assert!(authorized(&registry, NODE, u64::MAX));
}

#[test]
fn renewals_are_merged_by_union() {
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, 3_000).signed_by(ADMIN_A))
        .expect("premier enrôlement");
    registry
        .admit(&enrolment_expiring(NODE, 9_000).at(2_000).signed_by(ADMIN_B))
        .expect("renouvellement plus long");
    assert!(authorized(&registry, NODE, 3_000));
    assert!(authorized(&registry, NODE, 3_001));
    assert!(authorized(&registry, NODE, 9_000));
    assert!(!authorized(&registry, NODE, 9_001));

    registry
        .admit(
            &enrolment_expiring(NODE, EXPIRY)
                .at(3_000)
                .signed_by(ADMIN_A),
        )
        .expect("renouvellement plus court");
    assert!(authorized(&registry, NODE, 8_000));
    assert!(!authorized(&registry, NODE, 9_001));
}

#[test]
fn a_revocation_wins_over_a_non_expired_enrolment() {
    let mut registry = registry();
    registry
        .admit(&enrolment_expiring(NODE, 9_000).signed_by(ADMIN_A))
        .expect("enrôlement expirant");
    registry
        .admit(&revocation(NODE, 500).at(1_001).signed_by(ADMIN_A))
        .expect("révocation");
    assert!(authorized(&registry, NODE, 500));
    assert!(!authorized(&registry, NODE, 501));
    assert!(!authorized(&registry, NODE, 9_000));
}

#[test]
fn an_expiring_enrolment_counts_only_if_its_author_was_not_revoked_at_its_hlc() {
    let mut registry = registry();
    registry
        .admit(&revocation(ADMIN_B, 1_000).signed_by(ADMIN_A))
        .expect("révocation de B");
    registry
        .admit(&enrolment_expiring(NODE, 9_000).at(1_001).signed_by(ADMIN_B))
        .expect("enrôlement au-delà de l'horizon");
    assert!(!authorized(&registry, NODE, 0));
    registry
        .admit(
            &enrolment_expiring(OTHER_NODE, 9_000)
                .at(1_000)
                .signed_by(ADMIN_B),
        )
        .expect("enrôlement à l'horizon");
    assert!(authorized(&registry, OTHER_NODE, 0));
    assert!(authorized(&registry, OTHER_NODE, 9_000));
    assert!(!authorized(&registry, OTHER_NODE, 9_001));
}

#[test]
fn validate_then_apply_keeps_the_expiry() {
    let op = enrolment_expiring(NODE, EXPIRY).signed_by(ADMIN_A);
    let mut registry = registry();
    let update = registry.validate(&op).expect("enrôlement valide");
    assert!(!registry.is_authorized(&NODE.public(), Hlc::from_raw(0)));
    registry.apply(update);
    assert!(authorized(&registry, NODE, EXPIRY));
    assert!(!authorized(&registry, NODE, EXPIRY + 1));
}

#[test]
fn an_enrolment_without_expiry_keeps_its_committed_content_bytes() {
    let payload = mx_registry::enrolment_payload(&NODE.public()).expect("contenu");
    let expected =
        hex_bytes("a200000258208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c");
    assert_eq!(payload, expected);
    assert_eq!(payload.len(), 38);
}

#[test]
fn an_expiring_enrolment_adds_ten_bytes_and_fits_in_form_3() {
    let expiry = REFERENCE_HLC;
    assert_eq!(enrol_payload_expiring(&NODE.public(), expiry).len(), 48);
    for theatre in ["t1", "abcdefgh"] {
        let draft = Draft {
            name: name(theatre, &NODE.public()),
            payload: enrol_payload_expiring(&NODE.public(), expiry),
            ..enrolment(NODE)
        };
        let verified = draft.signed_by(ADMIN_A);
        let unit = compress(&verified.to_envelope()).expect("forme 3");
        let len = unit.encode().len();
        assert!(len <= 196, "théâtre {theatre}: {len} o");
    }
}

#[test]
fn malformed_or_non_canonical_expiry_content_is_refused() {
    let invalid: [&[u8]; 2] = [&[0x03, 0x18, 0x00], &[0x03, 0x1a, 0x00, 0x00, 0x07, 0xd0]];
    for entry in invalid {
        assert!(
            matches!(
                refused_content(&expiring_content(entry)),
                RegistryError::InvalidContent(_)
            ),
            "entrée {entry:02x?}"
        );
    }

    let unknown: [&[u8]; 4] = [
        &[0x03, 0x41, 0x00],
        &[0x03, 0x20],
        &[0x03, 0x60],
        &[0x03, 0xf6],
    ];
    for entry in unknown {
        assert!(
            matches!(
                refused_content(&expiring_content(entry)),
                RegistryError::UnknownContent(_)
            ),
            "entrée {entry:02x?}"
        );
    }

    let key = NODE.public();
    let missing_key = [0xa2, 0x00, 0x00, 0x03, 0x00];
    let extra_fourth_key = [
        &[0xa4, 0x00, 0x00, 0x02, 0x58, 0x20][..],
        &key.0,
        &[0x03, 0x00, 0x04, 0x00],
    ]
    .concat();
    let extra_horizon_key = [
        &[0xa4, 0x00, 0x00, 0x01, 0x05, 0x02, 0x58, 0x20][..],
        &key.0,
        &[0x03, 0x00],
    ]
    .concat();
    let unsorted = [
        &[0xa3, 0x00, 0x00, 0x03, 0x00, 0x02, 0x58, 0x20][..],
        &key.0,
    ]
    .concat();
    for content in [
        missing_key.as_slice(),
        extra_fourth_key.as_slice(),
        extra_horizon_key.as_slice(),
    ] {
        assert!(
            matches!(refused_content(content), RegistryError::UnknownContent(_)),
            "contenu {content:02x?}"
        );
    }
    assert!(matches!(
        refused_content(&unsorted),
        RegistryError::InvalidContent(_)
    ));
}

#[test]
fn an_expiring_enrolment_of_an_administration_key_is_still_refused() {
    let mut registry = registry();
    let draft = Draft {
        name: name("t1", &ADMIN_B.public()),
        payload: enrol_payload_expiring(&ADMIN_B.public(), 9_000),
        ..enrolment(ADMIN_B)
    };
    assert_eq!(
        registry.admit(&draft.signed_by(ADMIN_A)),
        Err(RegistryError::AdministrationKey(ADMIN_B.public()))
    );
}

/// Le contenu est une map à un niveau : une échéance emboîtée en ouvre un second.
#[test]
fn a_content_nested_deeper_than_its_map_is_refused() {
    assert_eq!(
        refused_content(&expiring_content(&[0x03, 0x81, 0x00])),
        RegistryError::InvalidContent(mx_core::CodecError::TooDeep)
    );
}
