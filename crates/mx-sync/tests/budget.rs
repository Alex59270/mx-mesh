//! Un message ne dépasse jamais le budget effectif (issue #402) : `run_with_budgets` refuse tout
//! message plus long, qu'il soit une ouverture, un message clos par l'entrée de reste, l'ouverture
//! de la passe suivante ou une réponse de parents.

mod common;

use mx_core::Priority;
use mx_ports::Reconciler;
use mx_sync::{NaiveHeads, NaiveIds, RangeConfig, RangeReconciler};
use proptest::prelude::*;

use common::*;

const PRIORITIES: [Priority; 3] = [Priority::Flash, Priority::Immediate, Priority::Routine];

/// Numéros de session de l'ouverture : chaque seuil de l'en-tête CBOR (1, 2, 3 et 5 octets).
const SESSIONS: [u32; 7] = [0, 23, 24, 255, 256, 65_535, 65_536];

/// Fait avancer le compteur de sessions de `reconciler` jusqu'à `session`, sur un journal vide.
fn at_session<R: Reconciler>(mut reconciler: R, session: u32) -> R {
    let empty = store_of(std::iter::empty());
    for _ in 0..session {
        reconciler
            .initiate(&empty, &NODE_B, 160)
            .expect("ouverture à vide");
    }
    reconciler
}

fn universe() -> impl Strategy<Value = (Vec<Spec>, Vec<Spec>)> {
    proptest::collection::vec(
        prop_oneof![8 => Just(0_u8), 1 => Just(1_u8), 1 => Just(2_u8)],
        100..500,
    )
    .prop_map(|owners| {
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for (seed, owner) in (0_u64..).zip(owners) {
            let spec = spec(seed, PRIORITIES[usize::try_from(seed % 3).expect("petit")]);
            if owner != 2 {
                a.push(spec);
            }
            if owner != 1 {
                b.push(spec);
            }
        }
        (a, b)
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn no_message_of_any_reconciler_exceeds_its_budget(
        (specs_a, specs_b) in universe(),
        budget in 500_usize..1_400,
        session in proptest::sample::select(&SESSIONS[..]),
    ) {
        let (store_a, store_b) = (store_of(&specs_a), store_of(&specs_b));
        run(
            &mut at_session(RangeReconciler::default(), session),
            &store_a,
            &mut RangeReconciler::default(),
            &store_b,
            budget,
        );
        let short = RangeConfig::new().with_short_fingerprint_up_to(budget);
        run(
            &mut at_session(RangeReconciler::new(short), session),
            &store_a,
            &mut RangeReconciler::new(short),
            &store_b,
            budget,
        );
        run(
            &mut at_session(NaiveIds::default(), session),
            &store_a,
            &mut NaiveIds::default(),
            &store_b,
            budget,
        );
        run(
            &mut at_session(NaiveHeads::default(), session),
            &store_a,
            &mut NaiveHeads::default(),
            &store_b,
            budget,
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    /// Une chaîne de `state` que seul A détient en entier : B remonte les parents de ses têtes,
    /// par des demandes et des réponses de parents que le budget coupe.
    #[test]
    fn a_parents_reply_and_a_parents_question_fit_the_budget_at_any_session(
        length in 10_u8..200,
        kept in 1_usize..10,
        budget in 160_usize..700,
        session in proptest::sample::select(&SESSIONS[..]),
    ) {
        let chain: Vec<Node> = (1..=length)
            .map(|id| {
                let parents: Vec<u8> = [id.checked_sub(1), id.checked_sub(2)]
                    .into_iter()
                    .flatten()
                    .filter(|parent| *parent > 0)
                    .collect();
                state('a', id, &parents)
            })
            .collect();
        let tail: Vec<Node> = chain.iter().rev().take(kept).cloned().collect();
        let (store_a, store_b) = (store_of_nodes(&chain), store_of_nodes(&tail));
        run(
            &mut at_session(NaiveHeads::default(), session),
            &store_a,
            &mut NaiveHeads::default(),
            &store_b,
            budget,
        );
        run(
            &mut at_session(NaiveHeads::default(), session),
            &store_b,
            &mut NaiveHeads::default(),
            &store_a,
            budget,
        );
    }
}
