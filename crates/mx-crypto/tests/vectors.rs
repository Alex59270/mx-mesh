//! Vecteurs de référence : graine, clé publique, `OpId` et octets de la forme 0 des deux
//! opérations de référence. Valeurs calculées à part avec `cryptography` (Ed25519) et
//! `blake3` pour Python, à partir des octets de l'opération écrits à la main.

use mx_core::{Envelope, OpId, PublicKey, Signature};
use mx_crypto::{op_id, seal};
use mx_ports::Signer;

#[path = "../examples/surcout/reference.rs"]
mod reference;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).expect("hexadécimal"))
        .collect()
}

fn array<const N: usize>(text: &str) -> [u8; N] {
    hex(text).try_into().expect("longueur")
}

const PUBLIC_KEY: &str = "ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c";

const OBS_OP_ID: &str = "5f6ff4237889b16bff460fd21e93fae8571278864eb679bf912da9d2e82a819f";
const OBS_SIGNATURE: &str = "8676b742277d722387635051dfd5bc0bd5d36cad97624c3ccd8e368f40403a101cf154bc5ee39c661b08951ad029c4c28fdc8927cbfff6a3ec7b4806235e5a00";
const OBS_ENVELOPE: &str = "8401008801762f74312f6334322f6f62732f747261636b2f37663361801b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c00005820222222222222222222222222222222222222222222222222222222222222222258408676b742277d722387635051dfd5bc0bd5d36cad97624c3ccd8e368f40403a101cf154bc5ee39c661b08951ad029c4c28fdc8927cbfff6a3ec7b4806235e5a00";

const STATE_OP_ID: &str = "0f39e0eff92d88bb81fee4c4f457d65633cd06abcb310df32f8ba89be469b1e9";
const STATE_SIGNATURE: &str = "7dd495c59fdfc15a982da2f81d312d9d914bf7582dfd16bcbccd04e5fc123051aa5698b00573fee452e972340fdef61b37c6a68905d398b4972fbaf086b1720d";
const STATE_ENVELOPE: &str = "840100880178182f74312f6334322f73746174652f747261636b2f3766336181582033333333333333333333333333333333333333333333333333333333333333331b019b76daa80000005820ea4a6c63e29c520abef5507b132ec5f9954776aebebe7b92421eea691446d22c01015820222222222222222222222222222222222222222222222222222222222222222258407dd495c59fdfc15a982da2f81d312d9d914bf7582dfd16bcbccd04e5fc123051aa5698b00573fee452e972340fdef61b37c6a68905d398b4972fbaf086b1720d";

#[test]
fn the_reference_seed_gives_the_committed_public_key() {
    assert_eq!(reference::SEED, [0x07; 32]);
    assert_eq!(
        reference::signer().public_key(),
        PublicKey(array(PUBLIC_KEY))
    );
}

#[test]
fn the_reference_operations_have_their_committed_op_ids() {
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
    assert_eq!(obs.encode().expect("forme 0"), hex(OBS_ENVELOPE));
    assert_eq!(state.encode().expect("forme 0"), hex(STATE_ENVELOPE));
    assert_eq!(
        Envelope::decode(&hex(STATE_ENVELOPE)),
        Ok(Envelope::Unit {
            op: reference::state(32),
            signature: Signature(array(STATE_SIGNATURE)),
        })
    );
}
