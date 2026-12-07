//! Dictionnaire de noms : remplissage, capacité, éviction des inactifs et résolution des
//! identifiants courts, vus par l'API publique de `mx-crypto`.

use std::num::NonZeroUsize;

use mx_core::{
    AuthorFingerprint, EntityName, Hlc, OpId, Operation, ParentPrefix, Priority, PublicKey,
    Resolver, ShortNameId,
};
use mx_crypto::{
    author_fingerprint, compress_short, name_short_id, op_id, open, open_compressed, seal,
    Ed25519Signer, Learned, NameDictionary, ResolveError,
};
use mx_ports::Signer;
use proptest::collection::vec;
use proptest::prelude::*;

fn capacity(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).expect("non nul")
}

fn name(n: usize) -> EntityName {
    format!("/t1/c42/state/track/{n:x}").parse().expect("nom")
}

fn dictionary_with(room: usize, names: usize) -> NameDictionary {
    let mut dictionary = NameDictionary::new(capacity(room));
    for n in 0..names {
        dictionary.learn(&name(n));
    }
    dictionary
}

fn candidates(dictionary: &NameDictionary, n: usize) -> Vec<EntityName> {
    dictionary.name_candidates(name_short_id(&name(n)))
}

#[test]
fn a_dictionary_reports_its_capacity_and_whether_it_is_empty() {
    let mut dictionary = NameDictionary::new(capacity(3));
    assert_eq!(dictionary.capacity(), capacity(3));
    assert!(dictionary.is_empty());
    dictionary.learn(&name(0));
    assert!(!dictionary.is_empty());
}

#[test]
fn a_learned_name_resolves_from_its_short_id() {
    let mut dictionary = NameDictionary::new(capacity(4));
    assert_eq!(dictionary.learn(&name(1)), Learned::New);
    assert_eq!(candidates(&dictionary, 1), vec![name(1)]);
    assert_eq!(dictionary.len(), 1);
    assert!(!dictionary.requires_full_name(name_short_id(&name(1))));
}

#[test]
fn an_unknown_short_id_has_no_candidate() {
    let dictionary = dictionary_with(4, 2);
    assert!(candidates(&dictionary, 9).is_empty());
    assert!(dictionary.name_candidates(ShortNameId([0; 8])).is_empty());
    assert!(!dictionary.requires_full_name(name_short_id(&name(9))));
}

#[test]
fn learning_a_known_name_changes_nothing_but_its_recency() {
    let mut dictionary = dictionary_with(2, 2);
    assert_eq!(dictionary.learn(&name(0)), Learned::Known);
    assert_eq!(dictionary.len(), 2);
    dictionary.learn(&name(2));
    assert_eq!(candidates(&dictionary, 0), vec![name(0)]);
    assert!(candidates(&dictionary, 1).is_empty());
}

#[test]
fn a_full_dictionary_evicts_an_inactive_name_before_any_active_one() {
    let mut dictionary = dictionary_with(3, 3);
    dictionary.deactivate(&name(1));
    dictionary.learn(&name(3));
    assert_eq!(dictionary.len(), 3);
    assert!(candidates(&dictionary, 1).is_empty());
    for kept in [0, 2, 3] {
        assert_eq!(
            candidates(&dictionary, kept),
            vec![name(kept)],
            "nom {kept}"
        );
    }
}

#[test]
fn the_oldest_inactive_name_goes_first_then_the_oldest_active_one() {
    let mut dictionary = dictionary_with(3, 3);
    dictionary.deactivate(&name(2));
    dictionary.deactivate(&name(1));
    dictionary.learn(&name(3));
    assert!(candidates(&dictionary, 1).is_empty());
    assert_eq!(candidates(&dictionary, 2), vec![name(2)]);
    dictionary.learn(&name(4));
    assert!(candidates(&dictionary, 2).is_empty());
    dictionary.learn(&name(5));
    assert!(candidates(&dictionary, 0).is_empty());
    assert_eq!(dictionary.len(), 3);
}

#[test]
fn learning_a_deactivated_name_again_makes_it_active() {
    let mut dictionary = dictionary_with(2, 2);
    dictionary.deactivate(&name(0));
    dictionary.learn(&name(0));
    dictionary.deactivate(&name(1));
    dictionary.learn(&name(2));
    assert_eq!(candidates(&dictionary, 0), vec![name(0)]);
    assert!(candidates(&dictionary, 1).is_empty());
}

#[test]
fn deactivating_an_unknown_name_changes_nothing() {
    let mut dictionary = dictionary_with(2, 1);
    dictionary.deactivate(&name(7));
    assert_eq!(dictionary.len(), 1);
}

struct Node {
    names: NameDictionary,
    key: PublicKey,
}

impl Resolver for Node {
    fn name_candidates(&self, short: ShortNameId) -> Vec<EntityName> {
        self.names.name_candidates(short)
    }

    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        (author_fingerprint(&self.key) == fingerprint)
            .then_some(self.key)
            .into_iter()
            .collect()
    }

    fn parent_candidates(&self, _: ParentPrefix) -> Vec<OpId> {
        Vec::new()
    }
}

#[test]
fn an_evicted_name_is_a_missing_reference_again_until_it_is_relearned() {
    let signer = Ed25519Signer::from_seed([7; 32]);
    let op = Operation::new(
        name(0),
        Vec::new(),
        Hlc::from_raw(1),
        signer.public_key(),
        Priority::Immediate,
        vec![1, 2, 3],
    )
    .expect("opération");
    let envelope = seal(&op, &signer).expect("auteur");
    let unit = compress_short(&envelope).expect("forme 0");

    let mut node = Node {
        names: NameDictionary::new(capacity(1)),
        key: op.author(),
    };
    node.names.learn(&name(0));
    let opened = open_compressed(&unit, &node).expect("ouverture");
    assert_eq!(opened.id(), op_id(&op));
    assert_eq!(Ok(opened), open(envelope));

    node.names.deactivate(&name(0));
    node.names.learn(&name(1));
    assert_eq!(
        open_compressed(&unit, &node).map(|_| ()),
        Err(ResolveError::Unresolved {
            name: Some(name_short_id(&name(0))),
            author: None,
            parents: Vec::new(),
        })
    );

    node.names.learn(&name(0));
    assert!(open_compressed(&unit, &node).is_ok());
}

proptest! {
    #[test]
    fn the_dictionary_never_exceeds_its_capacity(
        room in 1_usize..8,
        steps in vec((0_usize..20, any::<bool>()), 0..120),
    ) {
        let mut dictionary = NameDictionary::new(capacity(room));
        for (n, learn) in steps {
            if learn {
                dictionary.learn(&name(n));
            } else {
                dictionary.deactivate(&name(n));
            }
            prop_assert!(dictionary.len() <= room);
        }
    }

    #[test]
    fn active_names_survive_as_long_as_an_inactive_one_can_be_evicted(
        room in 1_usize..8,
        inactive in vec(any::<bool>(), 8),
        newcomers in 1_usize..8,
    ) {
        let mut dictionary = dictionary_with(room, room);
        let inactive: Vec<usize> = (0..room).filter(|&n| inactive[n]).collect();
        for &n in &inactive {
            dictionary.deactivate(&name(n));
        }
        let newcomers = newcomers.min(inactive.len());
        for k in 0..newcomers {
            dictionary.learn(&name(100 + k));
        }
        for n in (0..room).filter(|n| !inactive.contains(n)) {
            prop_assert_eq!(candidates(&dictionary, n), vec![name(n)]);
        }
        for k in 0..newcomers {
            prop_assert_eq!(candidates(&dictionary, 100 + k), vec![name(100 + k)]);
        }
        prop_assert_eq!(dictionary.len(), room);
    }

    #[test]
    fn an_evicted_name_has_no_candidate(room in 1_usize..6, extra in 1_usize..6) {
        let dictionary = dictionary_with(room, room + extra);
        let missing = (0..room + extra)
            .filter(|&n| candidates(&dictionary, n).is_empty())
            .count();
        prop_assert_eq!(missing, extra);
        prop_assert_eq!(dictionary.len(), room);
    }
}
