//! Types du domaine, vus par l'API publique de `mx-core`.
//!
//! `EntityName` n'a pas encore de constructeur (issue #6) : ce qui demande une `Operation`
//! ou un `OpMeta` est vérifié à la compilation, par des fonctions jamais exécutées.

use mx_core::{OpMeta, Operation, PublicKey};

#[test]
fn authors_are_public_keys() {
    fn _of_operation(op: &Operation) -> PublicKey {
        op.author
    }
    fn _of_meta(meta: &OpMeta) -> PublicKey {
        meta.author
    }
    assert_eq!(PublicKey([7; 32]).0, [7; 32]);
}
