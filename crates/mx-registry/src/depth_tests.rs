//! Le contrôle d'un contenu de registre rend sous sa borne le verdict qu'il rendait sous
//! [`MAX_DEPTH`].

use mx_core::{CodecError, Hlc, MAX_DEPTH};
use proptest::prelude::*;

use super::*;

#[path = "../../mx-core/tests/support/depth.rs"]
mod support;

use support::{same_verdict, variants};

fn contents() -> Vec<Vec<u8>> {
    let target = PublicKey([1; 32]);
    let prefix: EntityPrefix = "c1/state".parse().expect("préfixe");
    [
        enrolment_payload(&target),
        enrolment_payload_with_expiry(&target, Hlc::from_raw(9)),
        revocation_payload(&target, Hlc::from_raw(9)),
        acl_grant_payload(&target, &prefix),
        acl_retraction_payload(&target, &prefix, Hlc::from_raw(9)),
    ]
    .map(|content| content.expect("encodable"))
    .into()
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2048))]

    /// Une map trop profonde passait pour un contenu inconnu ; la borne la refuse plus tôt.
    #[test]
    fn the_content_check_keeps_its_verdicts(bytes in variants(contents())) {
        for kind in [EntityKind::Key, EntityKind::Acl] {
            same_verdict(
                &check_content_within(&bytes, kind, MAX_DEPTH),
                &check_content(&bytes, kind),
                &[RegistryError::InvalidContent(CodecError::TooDeep)],
            )?;
        }
    }
}
