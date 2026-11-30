//! Taille de l'enveloppe de forme 0 des deux opérations de référence.

mod reference;

use mx_crypto::seal;

fn main() {
    let signer = reference::signer();
    for (name, op) in [("obs", reference::obs(32)), ("state", reference::state(32))] {
        match seal(&op, &signer) {
            Ok(envelope) => println!("{name} : {} o", envelope.encode().len()),
            Err(error) => eprintln!("{name} : {error}"),
        }
    }
}
