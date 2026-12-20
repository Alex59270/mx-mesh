use mx_core::{DataClass, EntityName, Hlc, Millis, NodeId, OpId, OpMeta, Priority, PublicKey};
use mx_custody::{CustodyError, GuardFactor, StaticPolicy};
use mx_ports::CustodyPolicy;

const ME: PublicKey = PublicKey([1; 32]);
const AUTHOR: PublicKey = PublicKey([2; 32]);
const G1: PublicKey = PublicKey([3; 32]);
const G2: PublicKey = PublicKey([4; 32]);
const G3: PublicKey = PublicKey([5; 32]);
const OUTSIDER: PublicKey = PublicKey([6; 32]);

fn node(key: PublicKey) -> NodeId {
    NodeId(key.0)
}

fn meta(id: u8, class: DataClass, author: PublicKey) -> OpMeta {
    let entity: EntityName = match class {
        DataClass::Obs => "/t1/c42/obs/track/a",
        _ => "/t1/c42/state/track/a",
    }
    .parse()
    .expect("nom");
    OpMeta {
        id: OpId([id; 32]),
        entity,
        class,
        priority: Priority::Routine,
        hlc: Hlc::from_raw(100),
        author,
        encoded_len: 100,
    }
}

fn make_policy(local: PublicKey, guardians: &[PublicKey], k: u32) -> StaticPolicy {
    StaticPolicy::with_factor(local, guardians.iter().copied(), GuardFactor::new(k))
        .expect("politique valide")
}

#[test]
fn guard_factor_defaults_and_explicit_values() {
    assert_eq!(GuardFactor::DEFAULT.get(), 2);
    assert_eq!(GuardFactor::NONE.get(), 0);
    assert_eq!(GuardFactor::new(1).get(), 1);
}

#[test]
fn assembly_refuses_fewer_guardians_than_k_and_accepts_explicit_zero_or_one() {
    assert_eq!(
        StaticPolicy::new(ME, [G1]).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert_eq!(
        StaticPolicy::new(ME, [G1, G1]).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert!(StaticPolicy::new(ME, [G1, G2]).is_ok());
    assert!(StaticPolicy::with_factor(ME, [G1], GuardFactor::new(1)).is_ok());
    assert!(StaticPolicy::with_factor(ME, [], GuardFactor::NONE).is_ok());
    assert_eq!(
        StaticPolicy::new(ME, [ME, G1]).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert!(StaticPolicy::with_factor(ME, [ME, G1, G2], GuardFactor::new(2)).is_ok());
    assert_eq!(
        StaticPolicy::with_factor(ME, [], GuardFactor::new(1)).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 0,
            required: 1,
        })
    );
    assert_eq!(
        StaticPolicy::with_factor(ME, [G1, G2], GuardFactor::new(3)).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 2,
            required: 3,
        })
    );
}

#[test]
fn only_distinct_declared_guardians_other_than_the_author_secure_an_operation() {
    let mut declared = make_policy(ME, &[AUTHOR, G1, G2, G3], 2);
    let op = meta(1, DataClass::State, AUTHOR);
    let now = Millis(0);
    let _ = declared.take_custody(&op, &node(ME), now);

    declared.on_custody_ack(&op.id, &node(AUTHOR), Hlc::from_raw(10));
    assert!(!declared.is_secured(&op.id), "l'auteur ne compte pas");
    declared.on_custody_ack(&op.id, &node(OUTSIDER), Hlc::from_raw(10));
    assert!(!declared.is_secured(&op.id), "un non-déclaré ne compte pas");
    declared.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    assert!(!declared.is_secured(&op.id));
    declared.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(11));
    assert!(
        !declared.is_secured(&op.id),
        "un même gardien ne compte qu'une fois"
    );
    declared.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(12));
    assert!(declared.is_secured(&op.id));

    let unknown = OpId([0xff; 32]);
    assert!(!declared.is_secured(&unknown));
    declared.on_custody_ack(&unknown, &node(G1), Hlc::from_raw(12));
    declared.on_custody_ack(&unknown, &node(G2), Hlc::from_raw(12));
    assert!(!declared.is_secured(&unknown), "opération inconnue");

    let obs = meta(2, DataClass::Obs, AUTHOR);
    let mut obs_policy = make_policy(ME, &[G1, G2], 2);
    assert!(!obs_policy.take_custody(&obs, &node(ME), now));
    obs_policy.on_custody_ack(&obs.id, &node(G1), Hlc::from_raw(10));
    obs_policy.on_custody_ack(&obs.id, &node(G2), Hlc::from_raw(10));
    assert!(
        !obs_policy.is_secured(&obs.id),
        "les obs ne sont pas gardées"
    );
}

#[test]
fn a_declared_guardian_takes_custody_of_state_but_not_of_obs() {
    let mut guardian = make_policy(G1, &[G1, G2, G3], 2);
    assert!(guardian.take_custody(&meta(1, DataClass::State, AUTHOR), &node(AUTHOR), Millis(0)));
    assert!(!guardian.take_custody(&meta(2, DataClass::Obs, AUTHOR), &node(AUTHOR), Millis(0)));
    assert!(guardian.take_custody(&meta(3, DataClass::State, G1), &node(G1), Millis(0)));

    let mut plain = make_policy(ME, &[G1, G2], 2);
    assert!(!plain.take_custody(&meta(4, DataClass::State, AUTHOR), &node(AUTHOR), Millis(0)));
}

#[test]
fn explicit_k_one_secures_on_first_ack_and_k_zero_never() {
    let mut one = make_policy(ME, &[G1], 1);
    let op = meta(1, DataClass::State, AUTHOR);
    let _ = one.take_custody(&op, &node(ME), Millis(0));
    assert!(!one.is_secured(&op.id));
    one.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    assert!(one.is_secured(&op.id));

    let mut zero = make_policy(ME, &[], 0);
    let op = meta(2, DataClass::State, AUTHOR);
    assert!(!zero.take_custody(&op, &node(ME), Millis(0)));
    assert!(!zero.is_secured(&op.id));
}
