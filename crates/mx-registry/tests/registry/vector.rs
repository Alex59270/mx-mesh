//! Vecteur de référence : enrôlement de la clé de graine `[0x01; 32]` par la clé
//! d'administration de graine `[0xa1; 32]`, théâtre `t1`, HLC 2026-01-01T00:00:00Z.
//! Octets, `OpId` et signature calculés à part avec `cryptography` (Ed25519) et `blake3`
//! pour Python, à partir des octets de l'opération écrits à la main.

use mx_core::{Envelope, Hlc, OpId, Priority, Signature};
use mx_crypto::{op_id, open, seal, Ed25519Signer};
use mx_registry::Registry;

use super::support::{enrolment, revocation, ADMIN_A, NODE, OUTSIDER};

const OP_ID: &str = "6633c76a085510a869b68b560980cc172d2db6b888bd87bb721f248ccb595865";
const SIGNATURE: &str = "7a1106ed3b6e301e92c1fcb22e182071cf370c4056debe87923aa7b03df586e006a08848ad57435271b9e81cdfa8b5e5dff976e4d098edf7347c5b7da238e205";
const ENVELOPE: &str = "840100880178522f74312f5f6d782f73746174652f6b65792f38613838653364643734303966313935666435326462326433636261356437326361363730396266316439343132316266333734383830316234306636663563801b019b76daa80000005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a5010243a1000058407a1106ed3b6e301e92c1fcb22e182071cf370c4056debe87923aa7b03df586e006a08848ad57435271b9e81cdfa8b5e5dff976e4d098edf7347c5b7da238e205";

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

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

    const OP_ID: &str = "69e603c151f3e050847348b7813eff8bffaadac1662912b96c3e5d1f78fd2aa9";
    const SIGNATURE: &str = "43c7278762ac10d93fa00c3082494c5fc6b9d65ceb304d5d758c8d5737940cb5f346c7785bec1d90610f4d465eeaf1a770050db51aafad9cb36791b32c167009";
    const ENVELOPE: &str = "840100880178522f74312f5f6d782f73746174652f6b65792f38613838653364643734303966313935666435326462326433636261356437326361363730396266316439343132316266333734383830316234306636663563801b019b76daa80100005820bc7cbcb5636375fa1d82434d466724d92377f53b980695dd49d26d0ce12205a501024da20001011b019b76daa8000000584043c7278762ac10d93fa00c3082494c5fc6b9d65ceb304d5d758c8d5737940cb5f346c7785bec1d90610f4d465eeaf1a770050db51aafad9cb36791b32c167009";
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
