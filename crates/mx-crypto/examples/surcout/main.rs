//! Taille de l'enveloppe de forme 0 des deux opérations de référence.

mod reference;

use mx_crypto::seal;

fn main() {
    let signer = reference::signer();
    for (name, op) in [("obs", reference::obs(32)), ("state", reference::state(32))] {
        let sealed = seal(&op, &signer).map_err(|error| error.to_string());
        match sealed.and_then(|envelope| envelope.encode().map_err(|error| error.to_string())) {
            Ok(bytes) => println!("{name} : {} o", bytes.len()),
            Err(error) => eprintln!("{name} : {error}"),
        }
    }
}
