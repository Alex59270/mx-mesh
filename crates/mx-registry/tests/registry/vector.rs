//! Vecteur de référence : enrôlement de la clé de graine `[0x01; 32]` par la clé
//! d'administration de graine `[0xa1; 32]`, théâtre `t1`, HLC 2026-01-01T00:00:00Z.
//! Octets et signature régénérés par le code ; `OpId` recoupé avec SHA-256 de Python
//! (`hashlib`) sur l'encodage de l'opération.

use mx_core::{Envelope, Hlc, OpId, Priority, Signature};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_registry::Registry;

use super::support::{enrolment, hex_bytes as hex, revocation, ADMIN_A, NODE, OUTSIDER};

const OP_ID: &str = "8e45322ba24261c3ecb73fb1b2c01fad60c907f62b22c5f96b2e1b19d2d7c2a0";
const SIGNATURE: &str = "53ebaee9db4d2a4aa04794f9c77edfac4d62f24ab217d8a21f5149f5ab0b67c209db9d364c805bb97d130d69d811a4482b18caf7f66192e1b6f1eabcfebd4d0f";
const ENVELOPE: &str = "840100880178522f74312f5f6d782f73746174652f6b65792f38613838653364643734303966313935666435326462326433636261356437326361363730396266316439343132316266333734383830316234306636663563801b019b76daa80000005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a5010243a10000584053ebaee9db4d2a4aa04794f9c77edfac4d62f24ab217d8a21f5149f5ab0b67c209db9d364c805bb97d130d69d811a4482b18caf7f66192e1b6f1eabcfebd4d0f";

fn reference() -> mx_core::Operation {
    mx_core::Operation::new(
        format!("/t1/_mx/state/key/{}", NODE.hex())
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
fn the_committed_enrolment_opens_and_is_admitted() {
    let envelope = Envelope::decode(&hex(ENVELOPE)).expect("canonique");
    let verified = open(envelope).expect("signature valide");
    let mut registry = Registry::new("t1", [ADMIN_A.public()]).expect("théâtre valide");
    registry.admit(&verified).expect("enrôlement valide");
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(0)));
    assert!(!registry.is_authorized(&OUTSIDER.public(), Hlc::from_raw(0)));
}

/// Révocation de la même clé, même auteur, d'horizon 2026-01-01T00:00:00Z, écrite une
/// milliseconde après l'horizon ; calculée de la même façon.
mod revocation {
    use super::*;

    const OP_ID: &str = "7e9d9ff164ed39bfba897b99ca6948a0a38bbdad78db8e2f594423f291b6b895";
    const SIGNATURE: &str = "b7ddf43c32e532049c574948a51c2e1da19d6d484c84f9350502269783701dcb3ac4f704b1718636c74e116a3078e4742814931550cd84eef075becb0fb37204";
    const ENVELOPE: &str = "840100880178522f74312f5f6d782f73746174652f6b65792f38613838653364643734303966313935666435326462326433636261356437326361363730396266316439343132316266333734383830316234306636663563801b019b76daa80100005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a501024da20001011b019b76daa80000005840b7ddf43c32e532049c574948a51c2e1da19d6d484c84f9350502269783701dcb3ac4f704b1718636c74e116a3078e4742814931550cd84eef075becb0fb37204";
    const HORIZON: u64 = 1_767_225_600_000 << 16;

    fn reference() -> mx_core::Operation {
        mx_core::Operation::new(
            format!("/t1/_mx/state/key/{}", NODE.hex())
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
