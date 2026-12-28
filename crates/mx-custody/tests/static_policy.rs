use mx_core::{DataClass, EntityName, Hlc, Millis, NodeId, OpId, OpMeta, Priority, PublicKey};
use mx_custody::{
    CustodyError, GuardFactor, Guardian, RetransmitConfig, RetransmitSeed, StaticPolicy,
};
use mx_ports::CustodyPolicy;

const ME: PublicKey = PublicKey([1; 32]);
const AUTHOR: PublicKey = PublicKey([2; 32]);
const G1: PublicKey = PublicKey([3; 32]);
const G2: PublicKey = PublicKey([4; 32]);
const G3: PublicKey = PublicKey([5; 32]);
const G4: PublicKey = PublicKey([7; 32]);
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

fn retransmit_config(after: u64, max_backoff: u64, seed: u64) -> RetransmitConfig {
    RetransmitConfig::new(Millis(after), Millis(max_backoff), RetransmitSeed(seed))
}

fn make_retransmit_policy(
    local: PublicKey,
    guardians: &[PublicKey],
    k: u32,
    retransmit: RetransmitConfig,
) -> StaticPolicy {
    StaticPolicy::with_retransmit(
        local,
        guardians.iter().copied(),
        GuardFactor::new(k),
        retransmit,
    )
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
    assert!(StaticPolicy::with_factor(ME, [] as [PublicKey; 0], GuardFactor::NONE).is_ok());
    assert_eq!(
        StaticPolicy::new(ME, [ME, G1]).err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert!(StaticPolicy::with_factor(ME, [ME, G1, G2], GuardFactor::new(2)).is_ok());
    assert_eq!(
        StaticPolicy::with_factor(ME, [] as [PublicKey; 0], GuardFactor::new(1)).err(),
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
fn a_declared_leaf_guardian_does_not_count_toward_k_at_assembly() {
    assert_eq!(
        StaticPolicy::with_factor(
            ME,
            [Guardian::new(G1), Guardian::leaf(G2)],
            GuardFactor::new(2),
        )
        .err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert!(StaticPolicy::with_factor(
        ME,
        [Guardian::new(G1), Guardian::leaf(G2)],
        GuardFactor::new(1),
    )
    .is_ok());
    assert_eq!(
        StaticPolicy::with_factor(
            ME,
            [Guardian::leaf(G1), Guardian::leaf(G2)],
            GuardFactor::new(1),
        )
        .err(),
        Some(CustodyError::TooFewGuardians {
            declared: 0,
            required: 1,
        })
    );
    assert_eq!(
        StaticPolicy::with_factor(
            ME,
            [Guardian::leaf(ME), Guardian::new(G1)],
            GuardFactor::new(2),
        )
        .err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        })
    );
    assert!(StaticPolicy::with_factor(
        ME,
        [Guardian::leaf(G1), Guardian::leaf(G2)],
        GuardFactor::NONE,
    )
    .is_ok());
    assert_eq!(
        StaticPolicy::with_factor(
            ME,
            [Guardian::new(G1), Guardian::leaf(G1), Guardian::new(G2)],
            GuardFactor::new(2),
        )
        .err(),
        Some(CustodyError::TooFewGuardians {
            declared: 1,
            required: 2,
        }),
        "une clé déclarée feuille ne compte pas, même déclarée complète par ailleurs"
    );
    assert!(StaticPolicy::new(ME, [G1, G2]).is_ok());
}

#[test]
fn a_declared_leaf_guardian_is_not_a_guardian() {
    let mut policy = StaticPolicy::with_factor(
        ME,
        [Guardian::new(G1), Guardian::leaf(G2)],
        GuardFactor::new(1),
    )
    .expect("politique valide");
    let op = meta(1, DataClass::State, AUTHOR);
    let _ = policy.take_custody(&op, &node(ME), Millis(0));
    assert_eq!(
        policy.pending_guardians(&op.id),
        vec![node(G1)],
        "pas de réémission vers un gardien feuille"
    );
    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(10));
    assert!(
        !policy.is_secured(&op.id),
        "l'accusé d'un gardien déclaré feuille ne compte pas"
    );
    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    assert!(policy.is_secured(&op.id));
    assert!(!policy.is_k_unreachable());

    let unsecured = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(5));
    assert_eq!(unsecured, vec![op.id]);
    assert!(
        policy.is_k_unreachable(),
        "un gardien déclaré feuille ne rend pas k atteignable"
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

#[test]
fn retransmit_config_defaults_match_the_documented_values() {
    let config = RetransmitConfig::default();
    assert_eq!(config.after(), Millis(5_000));
    assert_eq!(config.max_backoff(), Millis(300_000));
    assert_eq!(config.seed(), RetransmitSeed(0));
}

#[test]
fn retransmit_config_raises_a_cap_below_the_wait() {
    let config = RetransmitConfig::new(Millis(1_000), Millis(500), RetransmitSeed(9));
    assert_eq!(config.after(), Millis(1_000));
    assert_eq!(config.max_backoff(), Millis(1_000));
    assert_eq!(config.seed(), RetransmitSeed(9));
}

#[test]
fn next_retransmit_deadline_reports_the_earliest_due_then_none_once_secured() {
    let mut policy =
        make_retransmit_policy(ME, &[G1, G2, G3], 3, retransmit_config(1_000, 4_000, 7));
    assert_eq!(policy.next_retransmit_deadline(), None);
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    let first = policy.next_retransmit_deadline().expect("échéance armée").0;
    assert!((1_000..=1_500).contains(&first));
    assert_eq!(
        policy.due_for_retransmit(Millis(first)),
        vec![op.id],
        "l'échéance annoncée est celle de la réémission"
    );
    let later = meta(2, DataClass::State, ME);
    assert!(policy.take_custody(&later, &node(ME), Millis(5_000)));
    let next = policy
        .next_retransmit_deadline()
        .expect("échéance suivante")
        .0;
    assert!(
        next > first && next < 5_000,
        "la plus proche échéance est celle de la première opération : {next}"
    );
    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(11));
    policy.on_custody_ack(&op.id, &node(G3), Hlc::from_raw(12));
    assert!(policy.is_secured(&op.id));
    assert!(policy.next_retransmit_deadline().is_some());
    policy.on_custody_ack(&later.id, &node(G1), Hlc::from_raw(13));
    policy.on_custody_ack(&later.id, &node(G2), Hlc::from_raw(14));
    policy.on_custody_ack(&later.id, &node(G3), Hlc::from_raw(15));
    assert!(policy.is_secured(&later.id));
    assert_eq!(policy.next_retransmit_deadline(), None);
}

#[test]
fn pending_guardians_lists_declared_guardians_without_ack_and_link_up_rearms_the_wait() {
    let mut policy =
        make_retransmit_policy(ME, &[G1, G2, G3], 3, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    assert_eq!(
        policy.pending_guardians(&op.id),
        vec![node(G1), node(G2), node(G3)]
    );
    assert!(policy.pending_guardians(&OpId([0xff; 32])).is_empty());

    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G2), node(G3)]);

    let first = (1..=2_000)
        .find(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .expect("première échéance");
    assert!((1_000..=1_500).contains(&first));

    policy.on_link_up(&node(G2), Millis(4_000));
    let second = (4_001..=6_000)
        .find(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .expect("échéance conservée");
    assert!(
        second <= (first + 3_000).max(4_001),
        "le lien ne repousse pas l'échéance : {second}"
    );

    // L'attente en cours vaut 4 s : un réarmement l'avancerait à 1,5 s au plus.
    policy.on_link_up(&node(G1), Millis(second + 1));
    let third = (second + 2..=second + 4_000)
        .find(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .expect("prochaine échéance");
    assert!(
        third >= second + 2_000,
        "un gardien déjà accusé ne réarme pas : {third}"
    );

    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(11));
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G3)]);
    policy.on_custody_ack(&op.id, &node(G3), Hlc::from_raw(12));
    assert!(policy.is_secured(&op.id));
    assert!(policy.pending_guardians(&op.id).is_empty());
    assert!(policy.due_for_retransmit(Millis(100_000)).is_empty());

    let mut received_policy = make_retransmit_policy(
        G3,
        &[AUTHOR, G1, G2, G3],
        2,
        retransmit_config(1_000, 4_000, 7),
    );
    let received = meta(2, DataClass::State, AUTHOR);
    assert!(received_policy.take_custody(&received, &node(AUTHOR), Millis(0)));
    assert_eq!(
        received_policy.pending_guardians(&received.id),
        vec![node(G1), node(G2)]
    );
    received_policy.on_link_up(&node(G2), Millis(10_000));
    assert!(received_policy
        .due_for_retransmit(Millis(1_000_000))
        .is_empty());
}

#[test]
fn retaking_custody_keeps_acks_without_rearming_a_local_operation() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(10));
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G2)]);
    let first = (1..=2_000)
        .find(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .expect("première échéance");
    assert!(policy.take_custody(&op, &node(ME), Millis(50_000)));
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G2)]);
    let due = (first + 1..=9_000)
        .find(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .expect("échéance non repoussée");
    assert!(
        due <= 4_500,
        "un écho ne réarme pas l'attente : {due} après {first}"
    );

    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(11));
    assert!(policy.is_secured(&op.id));
    assert!(policy.take_custody(&op, &node(ME), Millis(50_000)));
    assert!(
        policy.due_for_retransmit(Millis(1_000_000)).is_empty(),
        "une opération sécurisée n'est pas réarmée"
    );

    let mut guardian = make_retransmit_policy(
        G3,
        &[AUTHOR, G1, G2, G3],
        2,
        retransmit_config(1_000, 4_000, 7),
    );
    let received = meta(2, DataClass::State, AUTHOR);
    assert!(guardian.take_custody(&received, &node(AUTHOR), Millis(0)));
    assert!(guardian.take_custody(&received, &node(AUTHOR), Millis(50_000)));
    assert!(
        guardian.due_for_retransmit(Millis(1_000_000)).is_empty(),
        "un gardien ne planifie pas la réémission d'autrui"
    );
}

#[test]
fn retransmission_intervals_grow_to_the_class_cap_and_never_stop() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    let due: Vec<u64> = (1..=120_000)
        .filter(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .collect();
    assert!(
        due.len() >= 20,
        "la réémission ne s'arrête jamais : {due:?}"
    );
    assert!((1_000..=1_500).contains(&due[0]), "{due:?}");
    let gaps: Vec<u64> = due.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!((2_000..=3_000).contains(&gaps[0]), "{gaps:?}");
    assert_eq!(gaps[1], 4_000, "{gaps:?}");
    assert!(due[0] < gaps[0] && gaps[0] < gaps[1], "{due:?} {gaps:?}");
    assert!(
        gaps[1..].iter().all(|gap| *gap == 4_000),
        "plafond aléa compris : {gaps:?}"
    );
    let last = *due.last().expect("échéances");
    assert!(last > 100_000, "plafond atteint puis maintenu : {last}");
}

#[test]
fn retransmission_jitter_is_replayed_by_seed() {
    fn schedule(seed: u64) -> Vec<u64> {
        let mut policy =
            make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, seed));
        let op = meta(1, DataClass::State, ME);
        assert!(policy.take_custody(&op, &node(ME), Millis(0)));
        (1..=30_000)
            .filter(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
            .collect()
    }
    assert_eq!(schedule(42), schedule(42));
    assert_ne!(schedule(42), schedule(43));
}

#[test]
fn retransmission_schedule_for_a_reference_seed_is_stable() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    let due: Vec<u64> = (1..=20_000)
        .filter(|&t| policy.due_for_retransmit(Millis(t)) == vec![op.id])
        .collect();
    assert_eq!(due, vec![1_408, 3_676, 7_676, 11_676, 15_676, 19_676]);
}

#[test]
fn a_guardian_never_schedules_a_guard_retransmission() {
    let mut guardian =
        make_retransmit_policy(G1, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, AUTHOR);
    assert!(guardian.take_custody(&op, &node(AUTHOR), Millis(0)));
    for t in (0..=120_000).step_by(1_000) {
        assert!(guardian.due_for_retransmit(Millis(t)).is_empty());
    }
    guardian.on_link_up(&node(G2), Millis(500_000));
    guardian.on_link_up(&node(G3), Millis(500_000));
    assert!(guardian.due_for_retransmit(Millis(1_000_000)).is_empty());
}

#[test]
fn revoking_a_guardian_before_its_ack_unsecures_and_rearms_for_remaining_guardians() {
    let mut policy =
        make_retransmit_policy(ME, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 7));
    let op1 = meta(2, DataClass::State, ME);
    let op2 = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op1, &node(ME), Millis(0)));
    assert!(policy.take_custody(&op2, &node(ME), Millis(0)));

    policy.on_custody_ack(&op1.id, &node(G1), Hlc::from_raw(200));
    policy.on_custody_ack(&op1.id, &node(G2), Hlc::from_raw(200));
    policy.on_custody_ack(&op2.id, &node(G1), Hlc::from_raw(200));
    policy.on_custody_ack(&op2.id, &node(G2), Hlc::from_raw(200));
    assert!(policy.is_secured(&op1.id));
    assert!(policy.is_secured(&op2.id));
    assert_eq!(policy.next_retransmit_deadline(), None);

    let unsecured = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(150));
    assert_eq!(unsecured, vec![op2.id, op1.id], "triées par OpId");
    assert!(!policy.is_secured(&op1.id));
    assert!(!policy.is_secured(&op2.id));
    assert_eq!(policy.pending_guardians(&op1.id), vec![node(G3)]);
    assert_eq!(policy.pending_guardians(&op2.id), vec![node(G3)]);
    assert!(policy.next_retransmit_deadline().is_some());
    assert_eq!(
        policy.due_for_retransmit(Millis(500)),
        vec![op2.id, op1.id],
        "réarmement immédiat après révocation"
    );

    // Une seconde révocation au même horizon ou plus grand n'a aucun effet.
    assert!(policy
        .on_guardian_revoked(&node(G1), Hlc::from_raw(150))
        .is_empty());
    assert!(policy
        .on_guardian_revoked(&node(G1), Hlc::from_raw(300))
        .is_empty());

    // Un LinkUp du gardien révoqué ne réarme pas.
    let deadline_before = policy.next_retransmit_deadline();
    policy.on_link_up(&node(G1), Millis(50_000));
    assert_eq!(policy.next_retransmit_deadline(), deadline_before);

    // Un accusé de G3 re-sécurise.
    policy.on_custody_ack(&op1.id, &node(G3), Hlc::from_raw(250));
    assert!(policy.is_secured(&op1.id));
    assert!(policy.pending_guardians(&op1.id).is_empty());

    // Un gardien ne réarme jamais la réémission d'une opération d'autrui devenue non sécurisée.
    let mut guardian =
        make_retransmit_policy(G3, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 7));
    let foreign = meta(3, DataClass::State, AUTHOR);
    assert!(guardian.take_custody(&foreign, &node(AUTHOR), Millis(0)));
    guardian.on_custody_ack(&foreign.id, &node(G1), Hlc::from_raw(200));
    guardian.on_custody_ack(&foreign.id, &node(G2), Hlc::from_raw(200));
    assert!(guardian.is_secured(&foreign.id));
    assert_eq!(
        guardian.on_guardian_revoked(&node(G1), Hlc::from_raw(100)),
        vec![foreign.id]
    );
    assert_eq!(guardian.next_retransmit_deadline(), None);
}

#[test]
fn acks_at_or_before_horizon_survive_while_horizon_zero_drops_all() {
    let mut policy = make_policy(ME, &[G1, G2, G3], 2);
    let op = meta(1, DataClass::State, ME);
    let _ = policy.take_custody(&op, &node(ME), Millis(0));

    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(100));
    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(100));
    assert!(policy.is_secured(&op.id));

    assert!(policy
        .on_guardian_revoked(&node(G1), Hlc::from_raw(100))
        .is_empty());
    assert!(
        policy.is_secured(&op.id),
        "accusé à l'horizon exact reste valide"
    );

    // Abaisser ensuite l'horizon sous l'accusé retire l'accusé et rend l'opération non sécurisée.
    assert_eq!(
        policy.on_guardian_revoked(&node(G1), Hlc::from_raw(99)),
        vec![op.id]
    );
    assert!(!policy.is_secured(&op.id));
    policy.on_custody_ack(&op.id, &node(G3), Hlc::from_raw(100));
    assert!(policy.is_secured(&op.id));

    // Horizon abaissé à 0 : coupure totale, même pour HLC 0.
    let op_zero = meta(2, DataClass::State, ME);
    let _ = policy.take_custody(&op_zero, &node(ME), Millis(0));
    policy.on_custody_ack(&op_zero.id, &node(G2), Hlc::from_raw(0));
    policy.on_custody_ack(&op_zero.id, &node(G3), Hlc::from_raw(0));
    assert!(policy.is_secured(&op_zero.id));

    let dropped = policy.on_guardian_revoked(&node(G2), Hlc::from_raw(0));
    assert_eq!(dropped, vec![op.id, op_zero.id]);
    assert!(!policy.is_secured(&op.id));
    assert!(!policy.is_secured(&op_zero.id));
}

#[test]
fn ack_and_revocation_order_does_not_change_final_custody_state() {
    let scenarios = [
        (100_u64, 150_u64, true),
        (150_u64, 150_u64, true),
        (151_u64, 150_u64, false),
        (0_u64, 0_u64, false),
    ];
    for (ack_hlc, horizon, expected_secured) in scenarios {
        let mut ack_first = make_policy(ME, &[G1, G2], 2);
        let mut revoke_first = make_policy(ME, &[G1, G2], 2);
        let op = meta(1, DataClass::State, ME);
        let _ = ack_first.take_custody(&op, &node(ME), Millis(0));
        let _ = revoke_first.take_custody(&op, &node(ME), Millis(0));

        ack_first.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(ack_hlc));
        ack_first.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(50));
        let _ = ack_first.on_guardian_revoked(&node(G1), Hlc::from_raw(horizon));

        let _ = revoke_first.on_guardian_revoked(&node(G1), Hlc::from_raw(horizon));
        revoke_first.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(ack_hlc));
        revoke_first.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(50));

        assert_eq!(ack_first.is_secured(&op.id), expected_secured);
        assert_eq!(revoke_first.is_secured(&op.id), expected_secured);
        assert_eq!(
            ack_first.pending_guardians(&op.id),
            revoke_first.pending_guardians(&op.id)
        );
    }

    // Deux accusés du même gardien à deux HLC différents + révocation entre les deux.
    let orders = [
        vec![("ack", 100_u64), ("ack", 200), ("rev", 150)],
        vec![("ack", 200), ("ack", 100), ("rev", 150)],
        vec![("rev", 150), ("ack", 200), ("ack", 100)],
        vec![("ack", 200), ("rev", 150), ("ack", 100)],
    ];
    for steps in orders {
        let mut policy = make_policy(ME, &[G1, G2], 2);
        let op = meta(1, DataClass::State, ME);
        let _ = policy.take_custody(&op, &node(ME), Millis(0));
        policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(50));
        for (kind, value) in steps {
            if kind == "ack" {
                policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(value));
            } else {
                let _ = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(value));
            }
        }
        assert!(
            policy.is_secured(&op.id),
            "l'accusé antérieur à l'horizon doit prévaloir quel que soit l'ordre"
        );
    }
}

#[test]
fn k_unreachable_becomes_true_when_fewer_than_k_valid_guardians_remain() {
    let mut policy = make_policy(ME, &[G1, G2, G3], 2);
    assert!(!policy.is_k_unreachable());

    // Un non-gardien révoqué ne change rien.
    let _ = policy.on_guardian_revoked(&node(OUTSIDER), Hlc::from_raw(0));
    assert!(!policy.is_k_unreachable());

    // 2 gardiens valides restants pour k = 2 : atteignable.
    let _ = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(100));
    assert!(!policy.is_k_unreachable());

    // Révocation répétée du même gardien : toujours 2 valides.
    let _ = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(50));
    assert!(!policy.is_k_unreachable());

    // 1 gardien valide restant pour k = 2 : inatteignable.
    let _ = policy.on_guardian_revoked(&node(G2), Hlc::from_raw(100));
    assert!(policy.is_k_unreachable());

    // 0 gardien valide restant : toujours inatteignable.
    let _ = policy.on_guardian_revoked(&node(G3), Hlc::from_raw(100));
    assert!(policy.is_k_unreachable());

    // k = 0 n'est jamais inatteignable.
    let zero = StaticPolicy::unsecured();
    assert!(!zero.is_k_unreachable());
}

#[test]
fn revoking_a_guardian_only_reports_ops_that_transition_from_secured_to_unsecured() {
    let mut policy =
        make_retransmit_policy(ME, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 7));

    // Opération déjà non sécurisée (1 accusé sur k = 2) : pas signalée par on_guardian_revoked.
    let partial = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&partial, &node(ME), Millis(0)));
    policy.on_custody_ack(&partial.id, &node(G1), Hlc::from_raw(200));
    assert!(!policy.is_secured(&partial.id));

    // Opération sur-sécurisée (3 accusés sur k = 2) : reste sécurisée après perte d'un gardien.
    let over_secured = meta(2, DataClass::State, ME);
    assert!(policy.take_custody(&over_secured, &node(ME), Millis(0)));
    policy.on_custody_ack(&over_secured.id, &node(G1), Hlc::from_raw(200));
    policy.on_custody_ack(&over_secured.id, &node(G2), Hlc::from_raw(200));
    policy.on_custody_ack(&over_secured.id, &node(G3), Hlc::from_raw(200));
    assert!(policy.is_secured(&over_secured.id));

    let dropped = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(100));
    assert!(
        dropped.is_empty(),
        "ni l'opération déjà non sécurisée ni celle à 2 accusés restants ne basculent"
    );
    assert!(!policy.is_secured(&partial.id));
    assert!(policy.is_secured(&over_secured.id));
    assert!(policy.pending_guardians(&over_secured.id).is_empty());
    assert_eq!(
        policy.pending_guardians(&partial.id),
        vec![node(G2), node(G3)]
    );
}

#[test]
fn expired_guardian_is_excluded_from_pending_and_updates_k_unreachable_until_renewed() {
    let mut policy =
        make_retransmit_policy(ME, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 7));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    assert_eq!(
        policy.pending_guardians(&op.id),
        vec![node(G1), node(G2), node(G3)]
    );
    assert!(!policy.is_k_unreachable());

    // Un non-gardien expiré n'a aucun effet.
    policy.set_guardian_expired(&node(OUTSIDER), true);
    assert!(!policy.is_k_unreachable());

    // G1 expire : exclu de pending_guardians, on_link_up ignoré, k=2 toujours atteignable (G2, G3).
    let before_link_up = policy.next_retransmit_deadline();
    policy.set_guardian_expired(&node(G1), true);
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G2), node(G3)]);
    assert!(!policy.is_k_unreachable());
    policy.on_link_up(&node(G1), Millis(50_000));
    assert_eq!(
        policy.next_retransmit_deadline(),
        before_link_up,
        "un LinkUp d'un gardien expiré ne réarme pas"
    );

    // G2 expire aussi : seul G3 reste valide, k = 2 devient inatteignable.
    policy.set_guardian_expired(&node(G2), true);
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G3)]);
    assert!(policy.is_k_unreachable());

    // Révoquer G1 déjà expiré ne le compte pas deux fois : renouveler G2 suffit à retrouver k = 2.
    let _ = policy.on_guardian_revoked(&node(G1), Hlc::from_raw(0));
    assert!(policy.is_k_unreachable());
    policy.set_guardian_expired(&node(G2), false);
    assert!(!policy.is_k_unreachable());
    assert_eq!(policy.pending_guardians(&op.id), vec![node(G2), node(G3)]);

    // Un accusé antérieur à l'expiration reste valide et sécurise l'opération.
    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(50));
    policy.on_custody_ack(&op.id, &node(G3), Hlc::from_raw(50));
    assert!(policy.is_secured(&op.id));
    policy.set_guardian_expired(&node(G2), true);
    assert!(
        policy.is_secured(&op.id),
        "expirer un gardien n'invalide pas un accusé déjà reçu avant expiration"
    );
    assert!(policy.is_k_unreachable());
}

#[test]
fn deadline_index_and_compacted_secured_handle_k_zero_one_two_and_multiple_revocations() {
    // k = 0 : aucune échéance.
    let mut zero = StaticPolicy::unsecured();
    assert_eq!(zero.next_retransmit_deadline(), None);
    let op0 = meta(0, DataClass::State, ME);
    assert!(!zero.take_custody(&op0, &node(ME), Millis(0)));
    assert_eq!(zero.next_retransmit_deadline(), None);

    // k = 1, 1 op : échéance -> Secured (None) -> Unsecured (Millis(0)) -> Secured (None).
    let mut one = make_retransmit_policy(ME, &[G1, G2], 1, retransmit_config(1_000, 4_000, 3));
    assert_eq!(one.next_retransmit_deadline(), None);
    let op1 = meta(1, DataClass::State, ME);
    assert!(one.take_custody(&op1, &node(ME), Millis(0)));
    let d1 = one.next_retransmit_deadline().expect("échéance armée");
    assert!((1_000..=1_500).contains(&d1.0));
    one.on_custody_ack(&op1.id, &node(G1), Hlc::from_raw(100));
    assert!(one.is_secured(&op1.id));
    assert_eq!(one.next_retransmit_deadline(), None);
    assert_eq!(
        one.on_guardian_revoked(&node(G1), Hlc::from_raw(50)),
        vec![op1.id]
    );
    assert!(!one.is_secured(&op1.id));
    assert_eq!(one.next_retransmit_deadline(), Some(Millis(0)));
    assert_eq!(one.due_for_retransmit(Millis(10)), vec![op1.id]);
    assert!(one.next_retransmit_deadline().is_some_and(|d| d.0 > 10));
    one.on_custody_ack(&op1.id, &node(G2), Hlc::from_raw(200));
    assert!(one.is_secured(&op1.id));
    assert_eq!(one.next_retransmit_deadline(), None);

    // k = 2, plusieurs ops + sur-sécurisation après compactage + révocations multiples.
    let mut two = make_retransmit_policy(ME, &[G1, G2, G3], 2, retransmit_config(1_000, 4_000, 9));
    let a = meta(10, DataClass::State, ME);
    let b = meta(20, DataClass::State, ME);
    assert!(two.take_custody(&a, &node(ME), Millis(0)));
    let due_a = two.next_retransmit_deadline().expect("échéance a");
    assert!(two.take_custody(&b, &node(ME), Millis(10_000)));
    assert_eq!(
        two.next_retransmit_deadline(),
        Some(due_a),
        "a reste la plus proche échéance"
    );

    // Sécuriser a (compactage) fait passer la plus proche échéance à b.
    two.on_custody_ack(&a.id, &node(G1), Hlc::from_raw(200));
    two.on_custody_ack(&a.id, &node(G2), Hlc::from_raw(200));
    assert!(two.is_secured(&a.id));
    let due_b = two.next_retransmit_deadline().expect("échéance b");
    assert!(due_b.0 >= 11_000);

    // Un 3e accusé reçu après compactage est conservé (et un doublon garde le min HLC).
    two.on_custody_ack(&a.id, &node(G3), Hlc::from_raw(200));
    two.on_custody_ack(&a.id, &node(G3), Hlc::from_raw(150));

    // Sécuriser b : plus aucune échéance active.
    two.on_custody_ack(&b.id, &node(G1), Hlc::from_raw(200));
    two.on_custody_ack(&b.id, &node(G2), Hlc::from_raw(200));
    assert!(two.is_secured(&b.id));
    assert_eq!(two.next_retransmit_deadline(), None);

    // Révocation 1 (G1) : a survit (G2 + G3), b bascule Secured -> Unsecured.
    assert_eq!(
        two.on_guardian_revoked(&node(G1), Hlc::from_raw(100)),
        vec![b.id]
    );
    assert!(two.is_secured(&a.id));
    assert!(!two.is_secured(&b.id));
    assert_eq!(two.next_retransmit_deadline(), Some(Millis(0)));

    // Révocation 2 (G2) : a bascule Secured -> Unsecured aussi (seul G3 reste).
    assert_eq!(
        two.on_guardian_revoked(&node(G2), Hlc::from_raw(100)),
        vec![a.id]
    );
    assert!(!two.is_secured(&a.id));
    assert!(two.is_k_unreachable());
    assert_eq!(two.pending_guardians(&a.id), Vec::<NodeId>::new());
    assert_eq!(two.pending_guardians(&b.id), vec![node(G3)]);
    assert_eq!(two.due_for_retransmit(Millis(0)), Vec::<OpId>::new());
    assert_eq!(two.next_retransmit_deadline(), None);
}

#[test]
fn multiple_revocations_index_every_operation_that_can_still_reach_k() {
    let mut two =
        make_retransmit_policy(ME, &[G1, G2, G3, G4], 2, retransmit_config(1_000, 4_000, 9));
    let a = meta(10, DataClass::State, ME);
    let b = meta(20, DataClass::State, ME);
    assert!(two.take_custody(&a, &node(ME), Millis(0)));
    assert!(two.take_custody(&b, &node(ME), Millis(10_000)));
    for (op, guardian, hlc) in [
        (&a, G1, 200),
        (&a, G2, 200),
        (&a, G3, 200),
        (&a, G3, 150),
        (&b, G1, 200),
        (&b, G2, 200),
    ] {
        two.on_custody_ack(&op.id, &node(guardian), Hlc::from_raw(hlc));
    }
    assert_eq!(two.next_retransmit_deadline(), None);

    assert_eq!(
        two.on_guardian_revoked(&node(G1), Hlc::from_raw(100)),
        vec![b.id]
    );
    assert_eq!(
        two.on_guardian_revoked(&node(G2), Hlc::from_raw(100)),
        vec![a.id]
    );
    assert!(!two.is_k_unreachable());
    assert_eq!(two.due_for_retransmit(Millis(0)), vec![a.id, b.id]);
}

#[test]
fn an_operation_is_stopped_only_while_k_is_out_of_its_reach() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, 9));
    let op = meta(1, DataClass::State, ME);
    assert!(!policy.is_retransmit_stopped(&op.id), "inconnue");
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    assert!(!policy.is_retransmit_stopped(&op.id));
    policy.set_guardian_expired(&node(G1), true);
    assert!(policy.is_retransmit_stopped(&op.id));
    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(50));
    assert!(!policy.is_retransmit_stopped(&op.id));
    policy.on_custody_ack(&op.id, &node(G2), Hlc::from_raw(50));
    assert!(policy.is_secured(&op.id));
    assert!(!policy.is_retransmit_stopped(&op.id), "sécurisée");
}

#[test]
fn a_late_ack_of_an_expired_guardian_resumes_a_stopped_operation() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 4_000, 9));
    let op = meta(1, DataClass::State, ME);
    policy.set_guardian_expired(&node(G1), true);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    assert_eq!(policy.next_retransmit_deadline(), None);

    policy.on_custody_ack(&op.id, &node(G1), Hlc::from_raw(50));
    assert!(policy.next_retransmit_deadline().is_some());
    assert_eq!(policy.due_for_retransmit(Millis(2_000)), vec![op.id]);
}

#[test]
fn a_link_up_brings_the_date_of_a_stopped_operation_closer() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 60_000, 7));
    assert!(policy.take_custody(&meta(1, DataClass::State, ME), &node(ME), Millis(0)));
    let mut last = 0;
    for _ in 0..5 {
        last = next_due(&mut policy, last + 1, 200_000);
    }
    policy.set_guardian_expired(&node(G1), true);

    policy.on_link_up(&node(G2), Millis(last + 1));
    assert_eq!(policy.next_retransmit_deadline(), None);
    policy.set_guardian_expired(&node(G1), false);
    let resumed = policy.next_retransmit_deadline().expect("reprise");
    assert!(resumed.0 <= last + 1 + 1_500, "{resumed:?}");
}

#[test]
fn due_for_retransmit_with_zero_delay_terminates_without_looping() {
    let mut policy = make_retransmit_policy(ME, &[G1], 1, retransmit_config(0, 0, 1));
    let op = meta(1, DataClass::State, ME);
    assert!(policy.take_custody(&op, &node(ME), Millis(0)));
    assert_eq!(policy.next_retransmit_deadline(), Some(Millis(0)));
    assert_eq!(policy.due_for_retransmit(Millis(0)), vec![op.id]);
    assert_eq!(policy.next_retransmit_deadline(), Some(Millis(0)));
}

/// Premier instant de réémission de `policy` entre `from` et `to`, à la milliseconde.
fn next_due(policy: &mut StaticPolicy, from: u64, to: u64) -> u64 {
    (from..=to)
        .find(|&t| !policy.due_for_retransmit(Millis(t)).is_empty())
        .expect("échéance")
}

#[test]
fn a_link_up_brings_a_far_date_closer_and_restarts_the_wait_from_the_minimum() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 60_000, 7));
    assert!(policy.take_custody(&meta(1, DataClass::State, ME), &node(ME), Millis(0)));
    let mut last = 0;
    for _ in 0..5 {
        last = next_due(&mut policy, last + 1, 200_000);
    }

    policy.on_link_up(&node(G1), Millis(last + 1));
    let due = next_due(&mut policy, last + 2, last + 100_000);
    assert!(due <= last + 1_501, "échéance rapprochée : {due}");
    let next = next_due(&mut policy, due + 1, due + 100_000);
    assert!(next <= due + 3_000, "attente repartie du minimum : {next}");
}

#[test]
fn a_link_up_keeps_a_nearer_date_and_restarts_the_wait_from_the_minimum() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(1_000, 60_000, 7));
    assert!(policy.take_custody(&meta(1, DataClass::State, ME), &node(ME), Millis(0)));
    let mut last = 0;
    for _ in 0..5 {
        last = next_due(&mut policy, last + 1, 200_000);
    }
    let kept = policy.next_retransmit_deadline().expect("échéance");

    policy.on_link_up(&node(G1), Millis(kept.0 - 100));
    assert_eq!(policy.next_retransmit_deadline(), Some(kept));
    assert_eq!(next_due(&mut policy, kept.0 - 99, kept.0 + 100_000), kept.0);
    let next = next_due(&mut policy, kept.0 + 1, kept.0 + 100_000);
    assert!(
        next <= kept.0 + 3_000,
        "attente repartie du minimum : {next}"
    );
}

#[test]
fn a_link_flapping_every_two_seconds_does_not_postpone_the_retransmission_forever() {
    let mut policy = make_retransmit_policy(ME, &[G1, G2], 2, retransmit_config(5_000, 60_000, 7));
    assert!(policy.take_custody(&meta(1, DataClass::State, ME), &node(ME), Millis(0)));
    let mut sent_at = None;
    for t in 1..=20_000 {
        if t % 2_000 == 0 {
            policy.on_link_up(&node(G1), Millis(t));
        }
        if !policy.due_for_retransmit(Millis(t)).is_empty() {
            sent_at = Some(t);
            break;
        }
    }
    assert!(sent_at.is_some_and(|t| t <= 7_500), "{sent_at:?}");
}
