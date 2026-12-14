use super::support::{
    colliding_pair, enrolment_of, registry, Seeded, ADMIN_A, ADMIN_B, NODE, OTHER_NODE,
};
use mx_core::{
    AuthorFingerprint, EntityName, Envelope, Hlc, OpId, Operation, ParentPrefix, Priority,
    PublicKey, Resolver, ShortNameId,
};
use mx_crypto::{author_fingerprint, compress, open_compressed, seal, Ed25519Signer, ResolveError};
use mx_registry::Registry;

/// Résolveur composé par l'appelant : le registre pour les auteurs, rien d'autre.
struct RegistryOnly<'a>(&'a Registry);

impl Resolver for RegistryOnly<'_> {
    fn author_candidates(&self, fingerprint: AuthorFingerprint) -> Vec<PublicKey> {
        self.0.author_candidates(fingerprint)
    }

    fn name_candidates(&self, _: ShortNameId) -> Vec<EntityName> {
        Vec::new()
    }

    fn parent_candidates(&self, _: ParentPrefix) -> Vec<OpId> {
        Vec::new()
    }
}

fn enrol(registry: &mut Registry, key: &PublicKey) {
    registry
        .admit(&enrolment_of(key).signed_by(ADMIN_A))
        .expect("enrôlement valide");
}

fn sealed_by(author: &Seeded, hlc: u64) -> Envelope {
    let op = Operation::new(
        "/t1/cell/state/thing/a".parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(hlc),
        author.public,
        Priority::Routine,
        vec![0x01],
    )
    .expect("state sans parent");
    seal(&op, &Ed25519Signer::from_seed(author.seed)).expect("auteur du signataire")
}

#[test]
fn a_fingerprint_gives_the_enrolled_keys_that_have_it() {
    let mut registry = registry();
    enrol(&mut registry, &NODE.public());
    assert_eq!(
        registry.author_candidates(author_fingerprint(&NODE.public())),
        vec![NODE.public()]
    );
}

#[test]
fn an_unknown_fingerprint_gives_nothing() {
    let mut registry = registry();
    enrol(&mut registry, &NODE.public());
    assert_eq!(
        registry.author_candidates(author_fingerprint(&OTHER_NODE.public())),
        Vec::new()
    );
}

#[test]
fn an_anchor_key_is_a_candidate_but_never_authorized_outside_mx() {
    let registry = registry();
    assert_eq!(
        registry.author_candidates(author_fingerprint(&ADMIN_A.public())),
        vec![ADMIN_A.public()]
    );
    assert!(!registry.is_authorized(&ADMIN_A.public(), Hlc::from_raw(0)));
    assert!(!registry.is_authorized(&ADMIN_A.public(), Hlc::from_raw(10_000)));
}

#[test]
fn an_anchor_and_an_enrolled_key_with_the_same_fingerprint_are_both_returned_in_order() {
    let (anchor, enrolled) = colliding_pair();
    let mut registry = Registry::new("t1", [anchor.public]).expect("théâtre valide");
    let op = Operation::new(
        format!(
            "/t1/_mx/state/key/{}",
            mx_crypto::key_fingerprint(&enrolled.public)
        )
        .parse()
        .expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(1_000),
        anchor.public,
        Priority::Flash,
        super::support::enrol_payload(&enrolled.public),
    )
    .expect("opération valide");
    let verified = mx_crypto::open(
        seal(&op, &Ed25519Signer::from_seed(anchor.seed)).expect("auteur du signataire"),
    )
    .expect("signature valide");
    registry.admit(&verified).expect("enrôlement valide");

    let mut expected = vec![anchor.public, enrolled.public];
    expected.sort();
    assert_eq!(
        registry.author_candidates(author_fingerprint(&anchor.public)),
        expected
    );
    assert!(!registry.is_authorized(&anchor.public, Hlc::from_raw(2_000)));
    assert!(registry.is_authorized(&enrolled.public, Hlc::from_raw(2_000)));
}

proptest::proptest! {
    #[test]
    fn prop_anchor_keys_are_candidates_and_never_authorized(
        hlc in proptest::prelude::any::<u64>(),
    ) {
        let registry = registry();
        for admin in [ADMIN_A.public(), ADMIN_B.public()] {
            proptest::prop_assert!(
                registry
                    .author_candidates(author_fingerprint(&admin))
                    .contains(&admin)
            );
            proptest::prop_assert!(!registry.is_authorized(&admin, Hlc::from_raw(hlc)));
        }
    }

    #[test]
    fn prop_knows_author_matches_author_candidates(
        raw in proptest::prelude::any::<[u8; 32]>(),
    ) {
        let mut registry = registry();
        enrol(&mut registry, &NODE.public());
        for key in [ADMIN_A.public(), ADMIN_B.public(), NODE.public(), OTHER_NODE.public(), PublicKey(raw)] {
            let expected = registry
                .author_candidates(author_fingerprint(&key))
                .contains(&key);
            proptest::prop_assert_eq!(registry.knows_author(&key), expected);
        }
    }
}

#[test]
fn a_compressed_form_opens_against_the_registry_then_is_authorized() {
    let (author, _) = colliding_pair();
    let mut registry = registry();
    enrol(&mut registry, &author.public);
    let unit = compress(&sealed_by(author, 2_000)).expect("forme 0");
    let verified =
        open_compressed(&unit, &RegistryOnly(&registry)).expect("auteur enrôlé, signature valide");
    assert_eq!(verified.op().author(), author.public);
    assert!(registry.is_authorized(&verified.op().author(), verified.op().hlc()));
}

#[test]
fn two_enrolled_keys_of_the_same_fingerprint_are_both_given() {
    let (first, second) = colliding_pair();
    assert_ne!(first.public, second.public);
    let mut registry = registry();
    enrol(&mut registry, &first.public);
    enrol(&mut registry, &second.public);
    let mut expected = vec![first.public, second.public];
    expected.sort();
    assert_eq!(
        registry.author_candidates(author_fingerprint(&first.public)),
        expected
    );
}

#[test]
fn among_colliding_keys_the_one_that_signed_wins() {
    let (first, second) = colliding_pair();
    let mut registry = registry();
    enrol(&mut registry, &first.public);
    enrol(&mut registry, &second.public);
    for signer in [first, second] {
        let unit = compress(&sealed_by(signer, 2_000)).expect("forme 0");
        let verified = open_compressed(&unit, &RegistryOnly(&registry)).expect("une clé vérifie");
        assert_eq!(verified.op().author(), signer.public);
    }
}

#[test]
fn a_registry_without_the_author_leaves_the_form_unresolved() {
    let (author, _) = colliding_pair();
    let unit = compress(&sealed_by(author, 2_000)).expect("forme 0");
    assert!(matches!(
        open_compressed(&unit, &RegistryOnly(&registry())),
        Err(ResolveError::Unresolved {
            author: Some(_),
            ..
        })
    ));
}
