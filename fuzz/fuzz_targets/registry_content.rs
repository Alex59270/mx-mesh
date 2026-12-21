#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::{Hlc, Operation, Priority, Value};
use mx_crypto::{open, seal, Ed25519Signer};
use mx_ports::Signer;
use mx_registry::Registry;

// Empreinte de la clé de graine `[0x01; 32]`.
const TARGET: &str = "6171a7afa3e2221c";

fuzz_target!(|data: &[u8]| {
    let signer = Ed25519Signer::from_seed([0xa1; 32]);
    let mut registry = Registry::new("t1", [signer.public_key()]).expect("théâtre valide");
    for kind in ["key", "acl"] {
        let op = Operation::new(
            format!("/t1/_mx/state/{kind}/{TARGET}")
                .parse()
                .expect("nom de référence"),
            Vec::new(),
            Hlc::from_raw(0),
            signer.public_key(),
            Priority::Flash,
            data.to_vec(),
        )
        .expect("state sans parent");
        let verified = open(seal(&op, &signer).expect("auteur du signataire")).expect("signature");
        if registry.admit(&verified).is_ok() {
            let value = Value::decode(data).expect("un contenu admis se décode");
            assert_eq!(value.encode().expect("profondeur"), data);
            let mut merged = registry.clone();
            merged.merge(&registry).expect("même théâtre et même ancre");
            assert_eq!(merged, registry);
        }
    }
});
