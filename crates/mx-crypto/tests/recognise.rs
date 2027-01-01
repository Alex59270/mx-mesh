//! Reconnaître l'opération d'une forme compressée à son `OpId`, sans vérifier de signature.

use std::convert::Infallible;

use mx_core::{
    AuthorFingerprint, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey,
    ShortNameId, TryResolver, Value,
};
use mx_crypto::{
    compress, compress_proof, op_id, recognise_compressed, recognise_compressed_proof, seal,
    seal_batch_proof, Ed25519Signer,
};
use mx_ports::Signer;

const STATE: &str = "/t1/c1/state/track/f";

/// Deux clés candidates, celle de l'auteur en second.
struct Resolver(Vec<PublicKey>);

impl TryResolver for Resolver {
    type Error = Infallible;
    fn author_candidates(&self, _: AuthorFingerprint) -> Result<Vec<PublicKey>, Infallible> {
        Ok(self.0.clone())
    }
    fn name_candidates(&self, _: ShortNameId) -> Result<Vec<EntityName>, Infallible> {
        Ok(Vec::new())
    }
    fn parent_candidates(&self, _: ParentPrefix) -> Result<Vec<OpId>, Infallible> {
        Ok(Vec::new())
    }
}

fn signer() -> Ed25519Signer {
    Ed25519Signer::from_seed([23; 32])
}

fn resolver() -> Resolver {
    let other = Ed25519Signer::from_seed([24; 32]);
    Resolver(vec![other.public_key(), signer().public_key()])
}

fn operation() -> Operation {
    Operation::new(
        STATE.parse().expect("nom"),
        Vec::new(),
        Hlc::from_raw(7),
        signer().public_key(),
        Priority::Routine,
        Value::Unsigned(1).encode().expect("encodable"),
    )
    .expect("opération")
}

/// Ce que chacune des deux formes reconnaît avec `max_tries` essais, les noms de `wanted`.
fn recognised(max_tries: usize, wanted: bool) -> [Option<OpId>; 2] {
    let expected = op_id(&operation());
    let known = |id: OpId| Ok((id == expected).then_some(id));
    let unit = compress(&seal(&operation(), &signer()).expect("sceau")).expect("compressée");
    let proof = seal_batch_proof(&[operation()], 0, &signer()).expect("preuve");
    let proof = compress_proof(&proof).expect("compressée");
    [
        recognise_compressed(&unit, &resolver(), max_tries, |_| wanted, known).expect("sans panne"),
        recognise_compressed_proof(&proof, &resolver(), max_tries, |_| wanted, known)
            .expect("sans panne"),
    ]
}

#[test]
fn a_known_operation_is_found_within_the_bound_and_not_beyond() {
    let found = Some(op_id(&operation()));

    assert_eq!(
        recognised(2, true),
        [found; 2],
        "deux essais pour deux auteurs"
    );
    assert_eq!(recognised(3, true), [found; 2]);
    assert_eq!(recognised(1, true), [None; 2]);
}

#[test]
fn a_name_the_caller_does_not_want_is_not_looked_up() {
    assert_eq!(recognised(2, false), [None; 2]);
}
