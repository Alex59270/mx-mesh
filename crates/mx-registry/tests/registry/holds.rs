//! `holds` : le registre sait-il déjà ce qu'une opération porte ?

use super::support::{acl_grant, acl_retraction, enrolment, registry, revocation, ADMIN_A, NODE};

#[test]
fn an_update_is_held_only_once_applied() {
    let updates = [
        enrolment(NODE).at(10),
        acl_grant(NODE, "c1").at(20),
        acl_retraction(NODE, "c1", 30).at(30),
        revocation(NODE, 40).at(40),
    ];
    let mut registry = registry();
    for draft in updates {
        let update = registry
            .validate(&draft.signed_by(ADMIN_A))
            .expect("opération du registre");
        assert!(!registry.holds(&update));
        registry.apply(update.clone());
        assert!(registry.holds(&update));
    }
}

#[test]
fn another_update_of_the_same_kind_and_key_is_not_held() {
    let pairs = [
        (enrolment(NODE).at(10), enrolment(NODE).at(11)),
        (acl_grant(NODE, "c1").at(20), acl_grant(NODE, "c2").at(20)),
        (
            acl_retraction(NODE, "c1", 30).at(30),
            acl_retraction(NODE, "c1", 31).at(30),
        ),
        (revocation(NODE, 40).at(40), revocation(NODE, 41).at(40)),
    ];
    for (applied, other) in pairs {
        let mut registry = registry();
        registry
            .admit(&applied.signed_by(ADMIN_A))
            .expect("opération du registre");
        let update = registry
            .validate(&other.signed_by(ADMIN_A))
            .expect("opération du registre");
        assert!(!registry.holds(&update));
    }
}
