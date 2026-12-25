use mx_core::{Hlc, Millis, Operation, Priority, UnixMillis};
use mx_crypto::{seal, Ed25519Signer, OpenError};
use mx_engine::{encode_envelope_frame, EngineConfig, Ingestion, LinkId, RetryLimit};
use mx_ports::{EntityUpdate, LocalWrite, Signer};
use mx_sim::{SimError, Simulation, TraceEntry, START};
use mx_transport_sim::{LinkParams, Permille};

const ENTITY: &str = "/t1/c42/obs/track/7f3a";

fn params(latency: u64, loss: u16) -> LinkParams {
    LinkParams {
        latency: Millis(latency),
        loss: Permille::try_from(loss).expect("au plus 1000"),
    }
}

fn obs(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: ENTITY.parse().expect("nom conforme"),
        priority: Priority::Routine,
        payload: vec![payload; 32],
    }
}

fn two_nodes(seed: u64, loss: u16) -> Simulation {
    let mut sim = Simulation::new(seed, 2).expect("simulation");
    sim.connect(0, 1, params(5, loss)).expect("lien");
    sim
}

fn two_nodes_without_reconciliation(seed: u64, loss: u16) -> Simulation {
    let mut config = EngineConfig::default();
    config.reconcile = false;
    let mut sim = Simulation::with_config(seed, 2, config).expect("simulation");
    sim.connect(0, 1, params(5, loss)).expect("lien");
    sim
}

fn update(payload: u8, hlc: Hlc) -> EntityUpdate {
    EntityUpdate {
        entity: ENTITY.parse().expect("nom conforme"),
        hlc,
        value: vec![payload; 32],
    }
}

fn kinds(trace: &[TraceEntry]) -> Vec<(&'static str, u64, usize)> {
    trace
        .iter()
        .map(|entry| match entry {
            TraceEntry::Published { at, node, .. } => ("published", at.0, *node),
            TraceEntry::Sent { at, node, .. } => ("sent", at.0, *node),
            TraceEntry::Lost { at, node, .. } => ("lost", at.0, *node),
            TraceEntry::Delivered { at, node, .. } => ("delivered", at.0, *node),
            TraceEntry::Ingested { at, node, .. } => ("ingested", at.0, *node),
            TraceEntry::Ticked { at, node } => ("ticked", at.0, *node),
            _ => ("other", 0, 0),
        })
        .collect()
}

#[test]
fn an_obs_written_on_a_is_published_on_b() {
    let mut sim = two_nodes(1, 0);
    sim.write(0, obs(0x22)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let hlc = Hlc::from_raw(START.0 << 16);
    assert_eq!(sim.published(0), [update(0x22, hlc)]);
    assert_eq!(sim.published(1), [update(0x22, hlc)]);
}

#[test]
fn simulation_write_does_not_force_an_immediate_tick_for_routine() {
    let mut sim = two_nodes(1, 0);
    sim.run_until_idle().expect("échange des empreintes");
    let mark = sim.trace().len();
    sim.write(0, obs(0x22)).expect("écriture Routine");
    assert!(
        !sim.trace()[mark..]
            .iter()
            .any(|entry| matches!(entry, TraceEntry::Sent { .. })),
        "Simulation::write ne doit pas forcer de Tick ni d'envoi immédiat pour Routine : {:?}",
        &sim.trace()[mark..]
    );
    sim.run_until_idle().expect("exécution");
    assert_eq!(sim.published(1).len(), 1);
}

#[test]
fn the_trace_of_the_balle_tracante_is_write_send_delivery_ingestion_publication() {
    let mut sim = two_nodes(1, 0);
    sim.run_until_idle().expect("échange des empreintes");
    let mark = sim.trace().len();
    let start = sim.now().0;
    sim.write(0, obs(0x22)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert_eq!(
        kinds(&sim.trace()[mark..]),
        vec![
            ("ingested", start, 0),
            ("published", start, 0),
            ("ticked", start + 100, 0),
            ("sent", start + 100, 0),
            ("delivered", start + 105, 1),
            ("ingested", start + 105, 1),
            ("published", start + 105, 1),
        ]
    );
}

#[test]
fn the_same_seed_gives_the_same_trace_and_another_seed_another_one() {
    let run = |seed| {
        let mut sim = two_nodes(seed, 0);
        sim.write(0, obs(0x22)).expect("écriture");
        sim.write(1, obs(0x33)).expect("écriture");
        sim.run_until_idle().expect("exécution");
        sim.trace().to_vec()
    };
    assert_eq!(run(1), run(1));
    assert_ne!(run(1), run(2));
}

#[test]
fn an_obs_written_on_b_reaches_a_too_and_the_newest_wins_on_both() {
    let mut sim = two_nodes(3, 0);
    sim.write(0, obs(0x22)).expect("écriture");
    sim.run_until(UnixMillis(START.0 + 10)).expect("exécution");
    sim.write(1, obs(0x33)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let last = |node| {
        sim.published(node)
            .last()
            .map(|update| update.value.clone())
    };
    assert_eq!(last(0), Some(vec![0x33; 32]));
    assert_eq!(last(1), Some(vec![0x33; 32]));
}

#[test]
fn a_dead_link_delivers_nothing_and_the_trace_says_lost() {
    let mut config = EngineConfig::default();
    config.parents_retry_limit = RetryLimit(0);
    config.parents_retry_delay = Millis(10);
    let mut sim = Simulation::with_config(1, 2, config).expect("simulation");
    sim.connect(0, 1, params(5, 1_000)).expect("lien");
    sim.write(0, obs(0x22)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert!(sim.published(1).is_empty());
    assert_eq!(
        kinds(sim.trace()),
        vec![
            ("lost", START.0, 0),
            ("lost", START.0, 1),
            ("ingested", START.0, 0),
            ("published", START.0, 0),
            ("ticked", START.0, 0),
            ("ticked", START.0, 1),
            ("ticked", START.0 + 10, 0),
            ("lost", START.0 + 10, 0),
            ("ticked", START.0 + 10, 1),
        ]
    );
}

#[test]
fn run_until_stops_before_a_frame_still_in_flight() {
    let mut sim = two_nodes(1, 0);
    sim.run_until_idle().expect("échange des empreintes");
    let start = sim.now().0;
    sim.write(0, obs(0x22)).expect("écriture");
    sim.run_until(UnixMillis(start + 104)).expect("exécution");
    assert!(sim.published(1).is_empty());
    sim.run_until(UnixMillis(start + 105)).expect("exécution");
    assert_eq!(sim.published(1).len(), 1);
}

#[test]
fn a_node_or_a_link_that_does_not_exist_is_an_error() {
    let mut sim = two_nodes(1, 0);
    assert!(sim.write(2, obs(1)).is_err());
    assert!(sim.connect(0, 2, params(1, 0)).is_err());
}

#[test]
fn the_errors_of_the_enrolment_keep_their_typed_cause() {
    assert_eq!(
        SimError::from(OpenError::InvalidSignature),
        SimError::Open(OpenError::InvalidSignature)
    );
}

const STATE_ENTITY: &str = "/t1/c42/state/track/7f3a";

fn state(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: STATE_ENTITY.parse().expect("nom conforme"),
        priority: Priority::Routine,
        payload: set(&[payload]),
    }
}

fn set(value: &[u8]) -> Vec<u8> {
    mx_crdt::Mutation::Set(value.to_vec())
        .encode()
        .expect("encodable")
}

fn heads(sim: &Simulation, node: usize) -> Vec<mx_core::OpId> {
    mx_ports::Store::heads(
        sim.engine(node).expect("nœud").store(),
        &STATE_ENTITY.parse().expect("nom conforme"),
    )
    .expect("têtes")
}

#[test]
fn concurrent_state_writes_on_a_and_b_give_the_same_two_heads_on_both() {
    let mut sim = two_nodes(4, 0);
    sim.write(0, state(1)).expect("écriture");
    sim.write(1, state(2)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert_eq!(heads(&sim, 0).len(), 2);
    assert_eq!(heads(&sim, 0), heads(&sim, 1));
    assert_eq!(sim.published(0).last(), sim.published(1).last());
    assert!(sim.published(0).last().is_some());
}

fn state_of(payload: u8) -> LocalWrite {
    LocalWrite {
        entity: STATE_ENTITY.parse().expect("nom conforme"),
        priority: Priority::Routine,
        payload: set(&[payload; 32]),
    }
}

fn sent_lens(sim: &Simulation, node: usize, since: usize) -> Vec<usize> {
    sim.trace()
        .get(since..)
        .expect("trace")
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Sent {
                node: from, len, ..
            } if *from == node => Some(*len),
            _ => None,
        })
        .collect()
}

#[test]
fn successive_writes_travel_in_form_3_with_the_full_name_and_are_published_on_both_nodes() {
    let mut sim = two_nodes(1, 0);
    sim.run_until_idle().expect("échange des empreintes");
    let mark = sim.trace().len();
    for payload in [0x22, 0x33, 0x44] {
        sim.write(0, obs(payload)).expect("écriture");
        sim.run_until_idle().expect("exécution");
    }
    let lens = sent_lens(&sim, 0, mark);
    let [first, second, third] = lens.as_slice() else {
        panic!("trois trames émises, obtenu {lens:?}");
    };
    assert_eq!(
        first, second,
        "le nom complet de 22 o tient : il reste complet"
    );
    assert_eq!(second, third);
    assert!(*first <= 200);
    for node in [0, 1] {
        let values: Vec<_> = sim.published(node).iter().map(|u| u.value[0]).collect();
        assert_eq!(values, [0x22, 0x33, 0x44], "nœud {node}");
    }
}

#[test]
fn a_merge_after_a_fork_converges_within_the_default_frame_budget() {
    let mut sim = two_nodes(4, 0);
    sim.write(0, state_of(1)).expect("écriture");
    sim.write(1, state_of(2)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert_eq!(heads(&sim, 0).len(), 2);
    assert_eq!(heads(&sim, 0), heads(&sim, 1));

    sim.write(0, state_of(3)).expect("fusion");
    sim.run_until_idle().expect("exécution");

    let merged = heads(&sim, 0);
    assert_eq!(merged.len(), 1);
    assert_eq!(heads(&sim, 1), merged);
    let merge_len = *sent_lens(&sim, 0, 0).last().expect("trame de la fusion");
    assert_eq!(merge_len, 185);
    for node in [0, 1] {
        let last = sim.published(node).last().expect("publication");
        assert_eq!(last.value, vec![3; 32], "nœud {node}");
    }
}

fn author_frame(seed: [u8; 32], payload: u8) -> (mx_core::PublicKey, mx_ports::Frame) {
    let author = Ed25519Signer::from_seed(seed);
    let op = Operation::new(
        ENTITY.parse().expect("nom conforme"),
        Vec::new(),
        Hlc::from_raw(START.0 << 16),
        author.public_key(),
        Priority::Routine,
        vec![payload; 32],
    )
    .expect("obs sans parent");
    let frame = encode_envelope_frame(&seal(&op, &author).expect("auteur du signataire"), 200)
        .expect("tient");
    (author.public_key(), frame)
}

fn ingestions(sim: &Simulation, node: usize) -> Vec<&Ingestion> {
    sim.trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Ingested {
                node: at,
                ingestion,
                ..
            } if *at == node => Some(ingestion),
            _ => None,
        })
        .collect()
}

#[test]
fn an_author_enrolled_by_the_administrator_on_a_is_accepted_on_b_after_waiting() {
    let mut sim = Simulation::with_administrator(1, 2, 0).expect("simulation");
    sim.connect(0, 1, params(5, 0)).expect("lien");
    let (author, frame) = author_frame([0x42; 32], 7);

    sim.inject(1, LinkId(0), mx_core::NodeId([0; 32]), frame.clone())
        .expect("injection");
    assert!(matches!(
        ingestions(&sim, 1).as_slice(),
        [Ingestion::AwaitingReferences { missing, .. }]
            if missing.authors == [mx_crypto::author_fingerprint(&author)]
    ));
    assert!(sim.published(1).is_empty());

    sim.enrol(0, &author).expect("enrôlement");
    sim.run_until_idle().expect("exécution");
    assert!(matches!(
        ingestions(&sim, 1).as_slice(),
        [
            Ingestion::AwaitingReferences { .. },
            Ingestion::Inserted(_),
            Ingestion::Inserted(_)
        ]
    ));
    assert_eq!(sim.published(1).len(), 1);

    sim.inject(1, LinkId(0), mx_core::NodeId([0; 32]), frame)
        .expect("injection");
    assert!(matches!(
        ingestions(&sim, 1).last(),
        Some(Ingestion::AlreadyPresent(_))
    ));
    assert_eq!(sim.published(1).len(), 1);
}

#[test]
fn only_the_administrator_node_can_write_an_enrolment() {
    let mut sim = Simulation::with_administrator(1, 2, 0).expect("simulation");
    let target = Ed25519Signer::from_seed([0x42; 32]).public_key();
    let refused = sim.enrol(1, &target);
    assert!(matches!(
        refused,
        Err(SimError::Engine(mx_engine::EngineError::Registry(_)))
    ));
    assert_eq!(sim.enrol(2, &target), Err(SimError::NoSuchNode(2)));
    assert_eq!(
        Simulation::with_administrator(1, 2, 2).err(),
        Some(SimError::NoSuchNode(2))
    );
    assert_eq!(
        sim.inject(
            2,
            LinkId(0),
            mx_core::NodeId([0; 32]),
            mx_ports::Frame { bytes: Vec::new() }
        ),
        Err(SimError::NoSuchNode(2))
    );
}

#[test]
fn the_other_nodes_keep_their_keys_when_a_node_holds_the_administrator_key() {
    let plain = Simulation::new(1, 3).expect("simulation");
    let with_admin = Simulation::with_administrator(1, 3, 1).expect("simulation");
    assert_eq!(plain.key(0), with_admin.key(0));
    assert_eq!(plain.key(2), with_admin.key(2));
    assert_ne!(plain.key(1), with_admin.key(1));
}

const LOST_PARENT_SEED: u64 = 2;

#[test]
fn a_lost_parent_is_requested_and_published_before_its_child() {
    let mut sim = two_nodes_without_reconciliation(LOST_PARENT_SEED, 500);
    sim.run_until_idle().expect("échange des empreintes");
    let mark = sim.trace().len();
    let start = sim.now().0;
    sim.write(0, state(1)).expect("écriture");
    sim.write(0, state(2)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    assert_eq!(
        kinds(&sim.trace()[mark..]),
        vec![
            ("ingested", start, 0),
            ("published", start, 0),
            ("ingested", start, 0),
            ("published", start, 0),
            ("ticked", start + 100, 0),
            ("lost", start + 100, 0),
            ("sent", start + 100, 0),
            ("delivered", start + 105, 1),
            ("ingested", start + 105, 1),
            ("sent", start + 105, 1),
            ("delivered", start + 110, 0),
            ("sent", start + 110, 0),
            ("delivered", start + 115, 1),
            ("ingested", start + 115, 1),
            ("ingested", start + 115, 1),
            ("published", start + 115, 1),
            ("published", start + 115, 1),
        ]
    );
    let waiting = ingestions(&sim, 1);
    assert!(matches!(
        waiting.first(),
        Some(Ingestion::AwaitingReferences { missing, .. }) if missing.parents.len() == 1
    ));
    let values: Vec<_> = sim.published(1).iter().map(|u| u.value.clone()).collect();
    assert_eq!(values, [vec![1], vec![2]]);
    assert_eq!(heads(&sim, 1), heads(&sim, 0));
}

#[test]
fn a_revocation_written_on_the_administrator_retracts_the_obs_of_the_revoked_node_on_both() {
    let mut sim = Simulation::with_administrator(1, 2, 0).expect("simulation");
    sim.connect(0, 1, params(5, 0)).expect("lien");
    sim.write(1, obs(0x22)).expect("écriture");
    sim.run_until_idle().expect("exécution");
    let revoked = sim.key(1).expect("nœud");
    let (entity, payload) =
        mx_registry::revocation("t1", &revoked, Hlc::from_raw(0)).expect("révocation");
    sim.write(
        0,
        LocalWrite {
            entity,
            priority: Priority::Flash,
            payload,
        },
    )
    .expect("écriture");
    sim.run_until_idle().expect("exécution");
    let retracted: Vec<usize> = sim
        .trace()
        .iter()
        .filter_map(|entry| match entry {
            TraceEntry::Retracted { node, entity, .. } if entity.as_str() == ENTITY => Some(*node),
            _ => None,
        })
        .collect();
    assert_eq!(retracted, vec![0, 1]);
}
