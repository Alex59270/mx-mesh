//! Vecteurs de référence : graine, clé publique, `OpId` et octets de la forme 0 des deux
//! opérations de référence. Valeurs régénérées par le code ; chaque `OpId` est recoupé avec SHA-256 de Python (`hashlib`)
//! sur l'encodage de l'opération.

use mx_core::{Envelope, OpId, PublicKey, Signature};
use mx_crypto::{op_id, seal};
use mx_ports::Signer;

#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;

#[path = "common/hex.rs"]
mod hex;

use hex::hex;

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().expect("longueur")
}

const PUBLIC_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";

const OBS_OP_ID: &str = "015383c95d87b7db630c79b07772a81fd1fddc432da201b31b74885a2c626599";
const OBS_SIGNATURE: &str = "c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403";
const OBS_ENVELOPE: &str = "8401008801762f74312f6334322f6f62732f747261636b2f37663361801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c0000582022222222222222222222222222222222222222222222222222222222222222225840c02ad5d8fb9ae4be9133feebcfdcc0120141d80c0980c78e77b08197b91d71813eb1c1aa7d9322987c460c27455c7ccea3e786b429fd7dcc0fbcbe0f1fc0b403";

const STATE_OP_ID: &str = "472d20c11c804b83e93cdc26d3873a1947838053d6d880cd7dc677fe8dc26a54";
const STATE_SIGNATURE: &str = "34dc3fe97110231bff3a86b99f512f2010a1267fdc3b15316cc667b4c8d3b04f6ea326edc5e72cd33591abab135a12f313140154124421f2f74db161e4bf3200";
const STATE_ENVELOPE: &str = "840100880178182f74312f6334322f73746174652f747261636b2f3766336181582033333333333333333333333333333333333333333333333333333333333333331b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c010158202222222222222222222222222222222222222222222222222222222222222222584034dc3fe97110231bff3a86b99f512f2010a1267fdc3b15316cc667b4c8d3b04f6ea326edc5e72cd33591abab135a12f313140154124421f2f74db161e4bf3200";

#[test]
fn the_reference_seed_gives_the_committed_public_key() {
    assert_eq!(reference::SEED, [0x07; 32]);
    assert_eq!(
        reference::signer().public_key(),
        PublicKey(array(PUBLIC_KEY))
    );
}

#[test]
fn the_reference_op_ids_are_sha256_under_the_op_id_context() {
    assert_eq!(op_id(&reference::obs(32)), OpId(array(OBS_OP_ID)));
    assert_eq!(op_id(&reference::state(32)), OpId(array(STATE_OP_ID)));
}

#[test]
fn sealing_the_reference_operations_gives_their_committed_bytes() {
    let signer = reference::signer();
    let obs = seal(&reference::obs(32), &signer).expect("auteur du signataire");
    let state = seal(&reference::state(32), &signer).expect("auteur du signataire");
    assert_eq!(
        obs,
        Envelope::Unit {
            op: reference::obs(32),
            signature: Signature(array(OBS_SIGNATURE)),
        }
    );
    assert_eq!(obs.encode(), hex(OBS_ENVELOPE));
    assert_eq!(state.encode(), hex(STATE_ENVELOPE));
    assert_eq!(
        Envelope::decode(&hex(STATE_ENVELOPE)),
        Ok(Envelope::Unit {
            op: reference::state(32),
            signature: Signature(array(STATE_SIGNATURE)),
        })
    );
}
