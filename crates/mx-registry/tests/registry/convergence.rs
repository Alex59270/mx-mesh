use std::sync::OnceLock;

use super::support::{
    enrolment, enrolment_expiring, registry, revocation, Key, ADMIN_A, ADMIN_B, NODE, OTHER_NODE,
    OUTSIDER,
};
use mx_core::{Hlc, VerifiedOp};
use mx_registry::Registry;
use proptest::prelude::*;

const HLCS: [u64; 5] = [0, 1, 5, 10, 20];
const TARGETS: [Key; 4] = [NODE, OTHER_NODE, ADMIN_A, ADMIN_B];
const EXPIRIES: [u64; 3] = [0, 5, 20];

/// Enrôlements et révocations de tous les auteurs vers toutes les cibles, aux HLC et
/// horizons de `HLCS`. Les enrôlements d'une clé d'administration sont refusés à l'entrée :
/// les ordres de réception les ignorent tous pareillement.
fn pool() -> &'static [VerifiedOp] {
    static POOL: OnceLock<Vec<VerifiedOp>> = OnceLock::new();
    POOL.get_or_init(|| {
        let mut ops = Vec::new();
        for author in [ADMIN_A, ADMIN_B] {
            for target in TARGETS {
                for hlc in HLCS {
                    ops.push(enrolment(target).at(hlc).signed_by(author));
                    ops.push(revocation(target, hlc).signed_by(author));
                }
            }
            for target in [NODE, OTHER_NODE] {
                for hlc in HLCS {
                    for expires_at in EXPIRIES {
                        ops.push(
                            enrolment_expiring(target, expires_at)
                                .at(hlc)
                                .signed_by(author),
                        );
                    }
                }
            }
        }
        ops
    })
}

fn built(ops: &[VerifiedOp]) -> Registry {
    let mut registry = registry();
    for op in ops {
        let _ = registry.admit(op);
    }
    registry
}

fn answers(registry: &Registry) -> Vec<bool> {
    let mut answers = Vec::new();
    for key in [NODE, OTHER_NODE, ADMIN_A, ADMIN_B, OUTSIDER] {
        for hlc in [0, 1, 4, 5, 6, 10, 11, 20, 21, u64::MAX] {
            answers.push(registry.is_authorized(&key.public(), Hlc::from_raw(hlc)));
        }
    }
    answers
}

fn picked() -> impl Strategy<Value = Vec<VerifiedOp>> {
    proptest::sample::subsequence(pool().to_vec(), 0..=12)
}

fn merged(mut left: Registry, right: &Registry) -> Registry {
    left.merge(right).expect("même théâtre et même ancre");
    left
}

fn two_orders() -> impl Strategy<Value = (Vec<VerifiedOp>, Vec<VerifiedOp>)> {
    picked().prop_flat_map(|ops| (Just(ops.clone()), Just(ops).prop_shuffle()))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn the_answer_does_not_depend_on_the_order_of_reception((ops, shuffled) in two_orders()) {
        let (first, second) = (built(&ops), built(&shuffled));
        prop_assert_eq!(answers(&first), answers(&second));
        prop_assert_eq!(first, second);
    }

    #[test]
    fn merging_is_commutative_associative_and_idempotent(
        a in picked(),
        b in picked(),
        c in picked(),
    ) {
        let (ra, rb, rc) = (built(&a), built(&b), built(&c));
        let ab = merged(ra.clone(), &rb);
        prop_assert_eq!(&ab, &merged(rb.clone(), &ra));
        prop_assert_eq!(
            merged(merged(ra.clone(), &rb), &rc),
            merged(ra.clone(), &merged(rb.clone(), &rc))
        );
        prop_assert_eq!(&merged(ra.clone(), &ra), &ra);
        prop_assert_eq!(&merged(ab.clone(), &rb), &ab);
        let all: Vec<VerifiedOp> = a.iter().chain(&b).cloned().collect();
        let union = built(&all);
        prop_assert_eq!(answers(&ab), answers(&union));
        prop_assert_eq!(ab.fingerprint(), union.fingerprint());
        prop_assert_eq!(ab, union);
    }

    #[test]
    fn expiring_enrolments_merge_by_union_and_converge(
        expiry in any::<u64>(),
        later_expiry in any::<u64>(),
        hlc in any::<u64>(),
    ) {
        let one = enrolment_expiring(NODE, expiry).at(1_000).signed_by(ADMIN_A);
        let two = enrolment_expiring(OTHER_NODE, later_expiry).at(1_000).signed_by(ADMIN_B);
        let forward = built(&[one.clone(), two.clone()]);
        let backward = built(&[two, one]);
        prop_assert_eq!(&forward, &backward);
        prop_assert_eq!(forward.fingerprint(), backward.fingerprint());
        prop_assert_eq!(&merged(forward.clone(), &backward), &forward);

        let query = Hlc::from_raw(hlc);
        prop_assert_eq!(
            forward.is_authorized(&NODE.public(), query),
            query <= Hlc::from_raw(expiry)
        );
        prop_assert_eq!(
            forward.is_authorized(&OTHER_NODE.public(), query),
            query <= Hlc::from_raw(later_expiry)
        );
    }
}

#[test]
fn an_expiring_enrolment_is_admitted_and_merges_with_a_renewal() {
    let expiring = enrolment_expiring(NODE, 5).at(1_000).signed_by(ADMIN_A);
    let renewal = enrolment(NODE).at(2_000).signed_by(ADMIN_B);
    let mut registry = built(&[expiring, renewal]);
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(5)));
    assert!(registry.is_authorized(&NODE.public(), Hlc::from_raw(5_001)));
    let mut copy = registry.clone();
    copy.merge(&registry).expect("même théâtre et même ancre");
    registry = copy;
    assert_eq!(
        &registry,
        &built(&[
            enrolment(NODE).at(2_000).signed_by(ADMIN_B),
            enrolment_expiring(NODE, 5).at(1_000).signed_by(ADMIN_A),
        ])
    );
}
