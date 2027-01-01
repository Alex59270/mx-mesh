//! Une écriture retirée redonnée sur demande : à qui, et quand.

use std::rc::Rc;

use mx_core::{NodeId, OpId, Operation, Priority, UnixMillis};
use mx_crypto::compress;
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_frame_body, encode_parents_request_frame,
    encode_registry_fingerprint_frame, Action, EngineConfig, Event, FrameBody, LinkId,
    ParentsRequest, ReleasedBytes, MAX_REQUEST_REFS,
};
use mx_ports::{Frame, LocalWrite, Store};
use mx_registry::RegistryFingerprint;
use mx_store_mem::MemStore;

use crate::cut_parents::{
    engine_on, inserted, key, node, receive, revoke, revoke_at, TestEngine, BASE, CAPTURED, ENTITY,
    FROM, HONEST, HORIZON, NODE_SEED, NOW,
};
use crate::cut_parents_retained::{base_registry, engine_with};
use crate::support::{
    host, name, open_link, read_sent_all, revocation_op, sealed, set, state_at, CountingStore,
    Observer, ADMIN_SEED,
};

/// Une écriture et son identifiant.
type Written = (Operation, OpId);

/// Reçoit une écriture de `seed`, datée `BASE + offset`, sur `parents`.
fn write<S: Store>(
    engine: &mut TestEngine<S>,
    seed: [u8; 32],
    offset: u64,
    parents: &[OpId],
) -> Written {
    let value = set(&offset.to_be_bytes());
    let op = state_at(seed, ENTITY, BASE + offset, parents.to_vec(), value);
    let id = inserted(&receive(engine, &op, seed));
    (op, id)
}

/// `V` valide, `len` écritures retirées dessus, puis `X` de `author` ; la révocation connue, le
/// lien ouvert. Rend `(les retirées, X)`.
fn scene_by<S: Store>(
    engine: &mut TestEngine<S>,
    len: u64,
    author: [u8; 32],
) -> (Vec<Written>, Written) {
    let (_, mut top) = write(engine, HONEST, 10, &[]);
    let mut cut = Vec::new();
    for rank in 0..len {
        cut.push(write(engine, CAPTURED, 100 + rank, &[top]));
        top = cut.last().expect("poussée").1;
    }
    let above = write(engine, author, 900, &[top]);
    open_link(engine, FROM);
    revoke(engine);
    (cut, above)
}

fn scene<S: Store>(engine: &mut TestEngine<S>, len: u64) -> (Vec<Written>, Written) {
    scene_by(engine, len, HONEST)
}

fn deliver<S: Store>(engine: &mut TestEngine<S>, from: LinkId, frame: Frame) -> Vec<Action> {
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame,
            now: host(NOW),
        })
        .expect("réception")
        .actions
}

/// L'empreinte que le nœud émet à l'ouverture d'un lien de côté.
fn own_fingerprint<S: Store>(engine: &mut TestEngine<S>) -> RegistryFingerprint {
    let output = engine
        .handle(Event::LinkUp {
            link: LinkId(99),
            now: host(NOW),
        })
        .expect("LinkUp");
    let fingerprint = output.actions.iter().find_map(|action| match action {
        Action::Send { to, frame } if *to == LinkId(99) => match decode_frame(frame) {
            Ok(FrameBody::RegistryFingerprint(fingerprint)) => Some(fingerprint),
            _ => None,
        },
        _ => None,
    });
    engine
        .handle(Event::LinkDown { link: LinkId(99) })
        .expect("LinkDown");
    fingerprint.expect("une empreinte à l'ouverture")
}

/// Le voisin annonce `fingerprint`, ou à défaut le registre du nœud.
fn hear<S: Store>(engine: &mut TestEngine<S>, fingerprint: Option<RegistryFingerprint>) {
    let fingerprint = match fingerprint {
        Some(fingerprint) => fingerprint,
        None => own_fingerprint(engine),
    };
    let frame = encode_registry_fingerprint_frame(&fingerprint, 400).expect("tient");
    deliver(engine, FROM, frame);
}

/// Les opérations que portent les envois de `actions`, dont les parents sont au journal `held`.
fn sent<S: Store>(actions: &[Action], held: &S) -> Vec<Operation> {
    let mut journal = MemStore::new();
    for key in held.sync_keys(None, usize::MAX).expect("journal") {
        let op = held.get(&key.id).expect("lecture").expect("détenue");
        journal.insert(op).expect("copie");
    }
    let observer = Observer {
        keys: vec![key(ADMIN_SEED), key(HONEST), key(CAPTURED), key(NODE_SEED)],
        names: vec![name(ENTITY)],
        store: &journal,
    };
    actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .filter(|frame| !matches!(decode_frame(frame), Ok(FrameBody::RegistryFingerprint(_))))
        .flat_map(|frame| read_sent_all(frame, &observer))
        .map(|sent| sent.op().clone())
        .collect()
}

/// Vide la file des réponses du lien : tics, puis crédit rendu.
fn drain<S: Store>(engine: &mut TestEngine<S>, actions: &mut Vec<Action>) {
    let mut turns = 0;
    while engine.next_deadline() == Some(NOW) {
        let tick = engine.handle(Event::Tick { now: host(NOW) }).expect("tic");
        actions.extend(tick.actions);
        turns += 1;
        assert!(turns < 8, "les réponses attendues ne se vident pas");
    }
    // Sans crédit rendu, la file du lien cesse de sortir.
    let bytes: usize = actions
        .iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame.bytes.len()),
            _ => None,
        })
        .sum();
    let ready = Event::LinkReady {
        link: FROM,
        bytes: ReleasedBytes(bytes),
        now: host(NOW),
    };
    actions.extend(engine.handle(ready).expect("crédit").actions);
}

/// Celles de `asked` que le nœud envoie quand le voisin les demande.
fn given<S: Store>(engine: &mut TestEngine<S>, asked: &[Written]) -> Vec<OpId> {
    let mut actions = Vec::new();
    // Une demande porte `MAX_REQUEST_REFS` références au plus.
    for some in asked.chunks(MAX_REQUEST_REFS) {
        let prefixes = some.iter().map(|(_, id)| id.prefix()).collect();
        let request = ParentsRequest::new(prefixes, Vec::new()).expect("demande valide");
        let frame = encode_parents_request_frame(&request, 400).expect("tient");
        actions.extend(deliver(engine, FROM, frame));
        drain(engine, &mut actions);
    }
    let sent = sent(&actions, engine.store());
    let mut given: Vec<OpId> = asked
        .iter()
        .filter(|(op, _)| sent.contains(op))
        .map(|(_, id)| *id)
        .collect();
    given.sort();
    given
}

fn ids(written: &[Written]) -> Vec<OpId> {
    let mut ids: Vec<OpId> = written.iter().map(|(_, id)| *id).collect();
    ids.sort();
    ids
}

#[test]
fn a_cut_write_a_valid_one_descends_from_is_given_to_a_neighbor_of_the_same_registry() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 2);
    hear(&mut engine, None);

    assert_eq!(given(&mut engine, &cut), ids(&cut));
}

#[test]
fn twelve_cut_writes_are_given_and_thirteen_are_not() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 12);
    hear(&mut engine, None);
    assert_eq!(given(&mut engine, &cut[..4]), ids(&cut[..4]));

    let mut engine = node();
    let (cut, _) = scene(&mut engine, 12);
    hear(&mut engine, None);
    assert_eq!(given(&mut engine, &cut[8..]), ids(&cut[8..]));

    let mut engine = node();
    let (cut, above) = scene(&mut engine, 13);
    hear(&mut engine, None);

    assert!(given(&mut engine, &cut[..4]).is_empty());
    assert!(given(&mut engine, &[above]).is_empty(), "bloquée");
}

/// Comme [`scene`], la révocation connue avant l'ouverture du lien, où le voisin n'a rien dit.
fn scene_before_the_link(engine: &mut TestEngine) -> Vec<Written> {
    let (_, valid) = write(engine, HONEST, 10, &[]);
    let cut = write(engine, CAPTURED, 100, &[valid]);
    write(engine, HONEST, 900, &[cut.1]);
    revoke(engine);
    engine
        .handle(Event::LinkUp {
            link: FROM,
            now: host(NOW),
        })
        .expect("LinkUp");
    vec![cut]
}

#[test]
fn nothing_is_given_before_the_neighbor_said_its_registry() {
    let mut engine = node();
    let cut = scene_before_the_link(&mut engine);

    assert!(given(&mut engine, &cut).is_empty());
}

/// La première empreinte du voisin libère le lien de l'amorçage : elle est retenue quand même.
#[test]
fn the_registry_said_while_the_link_was_bootstrapping_counts() {
    let mut engine = node();
    let cut = scene_before_the_link(&mut engine);
    hear(&mut engine, None);

    assert_eq!(given(&mut engine, &cut), ids(&cut));
}

#[test]
fn nothing_is_given_to_a_neighbor_of_another_registry() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 1);
    hear(&mut engine, Some(RegistryFingerprint::new([0xab; 32])));

    assert!(given(&mut engine, &cut).is_empty());
}

#[test]
fn a_cut_write_is_given_to_a_neighbor_that_caught_up_with_the_registry() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 1);
    hear(&mut engine, Some(RegistryFingerprint::new([0xab; 32])));
    assert!(given(&mut engine, &cut).is_empty());

    hear(&mut engine, None);

    assert_eq!(given(&mut engine, &cut), ids(&cut));
}

#[test]
fn the_registry_is_compared_at_the_time_of_the_answer() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 1);
    hear(&mut engine, None);
    // Toute révocation change l'empreinte, même d'une clé sans rapport.
    revoke_at(&mut engine, [0x55; 32], HORIZON, 3_000);

    assert!(given(&mut engine, &cut).is_empty());
}

#[test]
fn a_reopened_link_forgets_the_registry_the_neighbor_said() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 1);
    hear(&mut engine, None);
    engine
        .handle(Event::LinkDown { link: FROM })
        .expect("LinkDown");
    engine
        .handle(Event::LinkUp {
            link: FROM,
            now: host(NOW),
        })
        .expect("LinkUp");

    assert!(given(&mut engine, &cut).is_empty());
}

#[test]
fn a_cut_write_nothing_valid_descends_from_is_not_given() {
    let mut engine = node();
    let (_, valid) = write(&mut engine, HONEST, 10, &[]);
    let top = write(&mut engine, CAPTURED, 100, &[valid]);
    let second = write(&mut engine, CAPTURED, 200, &[top.1]);
    open_link(&mut engine, FROM);
    revoke(&mut engine);
    hear(&mut engine, None);

    assert!(given(&mut engine, &[top, second]).is_empty());
}

#[test]
fn a_cut_write_is_given_once_a_valid_write_lands_above_it() {
    let mut engine = node();
    let (_, valid) = write(&mut engine, HONEST, 10, &[]);
    let cut = write(&mut engine, CAPTURED, 100, &[valid]);
    open_link(&mut engine, FROM);
    revoke(&mut engine);
    hear(&mut engine, None);
    assert!(given(&mut engine, std::slice::from_ref(&cut)).is_empty());

    let above = state_at(HONEST, ENTITY, BASE + 900, vec![cut.1], set(b"x"));
    inserted(&receive(&mut engine, &above, HONEST));

    assert_eq!(given(&mut engine, std::slice::from_ref(&cut)), vec![cut.1]);
}

/// Les éléments d'une seule trame composite, donc d'un seul événement.
fn receive_together(engine: &mut TestEngine, items: Vec<FrameBody>) -> Vec<Operation> {
    let mut bytes = vec![2];
    for item in items {
        let single = encode_frame_body(&item, 1_200).expect("tient").bytes;
        let (tag, body) = single.split_first().expect("type");
        let len = u16::try_from(body.len()).expect("courte");
        bytes.push(*tag);
        bytes.extend(len.to_be_bytes());
        bytes.extend(body);
    }
    let mut actions = deliver(engine, FROM, Frame { bytes });
    drain(engine, &mut actions);
    sent(&actions, engine.store())
}

fn asking(written: &Written) -> FrameBody {
    let request = ParentsRequest::new(vec![written.1.prefix()], Vec::new()).expect("demande");
    FrameBody::ParentsRequest(request)
}

// Les deux demandes visent deux retirées distinctes : la file des réponses n'en garde qu'une
// d'une même écriture.
#[test]
fn a_valid_write_of_the_same_frame_counts_for_the_next_request() {
    let mut engine = node();
    let (_, valid) = write(&mut engine, HONEST, 10, &[]);
    let first = write(&mut engine, CAPTURED, 100, &[valid]);
    let second = write(&mut engine, CAPTURED, 101, &[first.1]);
    open_link(&mut engine, FROM);
    revoke(&mut engine);
    hear(&mut engine, None);
    let above = state_at(HONEST, ENTITY, BASE + 900, vec![second.1], set(b"x"));

    let sent = receive_together(
        &mut engine,
        vec![
            asking(&first),
            FrameBody::Envelope(sealed(&above, HONEST)),
            asking(&second),
        ],
    );

    // Rien avant l'écriture du dessus, donnée après.
    assert!(!sent.contains(&first.0), "{sent:?}");
    assert!(sent.contains(&second.0), "{sent:?}");
}

#[test]
fn a_revocation_of_the_same_frame_counts_for_the_next_request() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 2);
    hear(&mut engine, None);
    let second = revocation_op(&key(HONEST), HORIZON, 3_000, Vec::new());
    // Le voisin annonce le registre qui en résulte.
    let mut other = node();
    revoke(&mut other);
    receive(&mut other, &second, ADMIN_SEED);
    let after = own_fingerprint(&mut other);

    let sent = receive_together(
        &mut engine,
        vec![
            asking(&cut[0]),
            FrameBody::Envelope(sealed(&second, ADMIN_SEED)),
            FrameBody::RegistryFingerprint(after),
            asking(&cut[1]),
        ],
    );

    // Donnée avant, pas après : plus aucune écriture servie n'en descend.
    assert!(sent.contains(&cut[0].0), "{sent:?}");
    assert!(!sent.contains(&cut[1].0), "{sent:?}");
}

#[test]
fn a_leaf_node_gives_no_cut_write() {
    let mut config = EngineConfig::default();
    config.leaf = true;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    // Sa propre écriture, qu'il sert, ne suffit pas.
    let (cut, _) = scene_by(&mut engine, 1, NODE_SEED);
    hear(&mut engine, None);

    assert!(given(&mut engine, &cut).is_empty());
}

#[test]
fn a_request_for_several_cut_writes_of_one_entity_reads_its_history_once() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let (cut, _) = scene(&mut engine, 4);
    hear(&mut engine, None);
    reads.reset();

    assert_eq!(given(&mut engine, &cut), ids(&cut));

    assert_eq!(reads.totals().2, 1);
}

/// Seules les écritures posées sur une retirée sont rejugées : le reste de l'historique n'est lu
/// qu'une fois.
#[test]
fn a_long_valid_history_is_read_once_to_give_the_cut_write_above_it() {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut engine = engine_on(store);
    let (_, mut top) = write(&mut engine, HONEST, 10, &[]);
    for rank in 1..20 {
        top = write(&mut engine, HONEST, 10 + rank, &[top]).1;
    }
    let cut = write(&mut engine, CAPTURED, 100, &[top]);
    write(&mut engine, HONEST, 900, &[cut.1]);
    open_link(&mut engine, FROM);
    revoke(&mut engine);
    hear(&mut engine, None);
    reads.reset();

    let request = ParentsRequest::new(vec![cut.1.prefix()], Vec::new()).expect("demande valide");
    let frame = encode_parents_request_frame(&request, 400).expect("tient");
    let actions = deliver(&mut engine, FROM, frame);

    // Les 22 écritures de l'entité, puis celle demandée et celle du dessus. Lu avant tout
    // décodage, qui relit le journal.
    let read = reads.totals().0;
    assert!(read <= 30, "{read}");
    assert!(sent(&actions, engine.store()).contains(&cut.0));
}

#[test]
fn a_cut_write_is_not_sent_with_a_local_write_above_it() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 1);
    hear(&mut engine, None);

    let output = engine
        .handle(Event::LocalWrite {
            write: LocalWrite {
                entity: name(ENTITY),
                priority: Priority::Routine,
                payload: set(b"y"),
            },
            now: host(UnixMillis(NOW.0 + 1)),
        })
        .expect("écriture");

    let sent = sent(&output.actions, engine.store());
    assert!(cut.iter().all(|(op, _)| !sent.contains(op)), "{sent:?}");
}

/// Les opérations retirées de `cut` que portent les envois de `actions`, une par envoi.
fn cut_sends<S: Store>(actions: &[Action], held: &S, cut: &[Written]) -> usize {
    sent(actions, held)
        .iter()
        .filter(|sent| cut.iter().any(|(op, _)| op == *sent))
        .count()
}

/// Un nœud d'avant cette règle refuse la retirée qu'il a demandée et la redemande : ce voisin est
/// imité ici par la même demande répétée.
#[test]
fn a_neighbor_that_refuses_a_cut_write_gets_it_once_per_request_and_never_unasked() {
    let mut engine = node();
    let (cut, _) = scene(&mut engine, 2);
    hear(&mut engine, None);
    let prefixes = cut.iter().map(|(_, id)| id.prefix()).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("demande valide");
    let frame = encode_parents_request_frame(&request, 400).expect("tient");

    for round in 0..3 {
        let mut actions = deliver(&mut engine, FROM, frame.clone());
        drain(&mut engine, &mut actions);

        let sends = cut_sends(&actions, engine.store(), &cut);
        assert_eq!(sends, cut.len(), "demande {round}");
    }
    let later = engine
        .handle(Event::Tick {
            now: host(UnixMillis(NOW.0 + 3_600_000)),
        })
        .expect("tic");
    assert_eq!(cut_sends(&later.actions, engine.store(), &cut), 0);
}

fn frames(actions: Vec<Action>) -> Vec<Frame> {
    actions
        .into_iter()
        .filter_map(|action| match action {
            Action::Send { frame, .. } => Some(frame),
            _ => None,
        })
        .collect()
}

fn holds(engine: &TestEngine, id: &OpId) -> bool {
    engine.store().get(id).expect("lecture").is_some()
}

/// Deux moteurs : la demande du receveur, les réponses en forme compressée, la retirée la plus
/// haute gardée à part jusqu'à ce que l'autre arrive.
#[test]
fn a_cut_off_node_gets_cut_writes_and_their_child_in_compressed_frames() {
    let mut giver = node();
    let (cut, above) = scene(&mut giver, 2);
    hear(&mut giver, None);
    let mut taker = node();
    let (_, valid) = write(&mut taker, HONEST, 10, &[]);
    open_link(&mut taker, FROM);
    revoke(&mut taker);
    hear(&mut taker, None);
    let child = compress(&sealed(&above.0, HONEST)).expect("compressible");
    let child = encode_compressed_frame(&child, 400).expect("tient");

    let mut asked = frames(deliver(&mut taker, FROM, child));
    let mut answered = Vec::new();
    let mut kept_aside = false;
    let mut turns = 0;
    while !asked.is_empty() {
        turns += 1;
        assert!(turns <= 8, "les demandes ne s'arrêtent pas");
        let mut replies = Vec::new();
        for frame in std::mem::take(&mut asked) {
            if matches!(decode_frame(&frame), Ok(FrameBody::ParentsRequest(_))) {
                replies.extend(deliver(&mut giver, FROM, frame));
                drain(&mut giver, &mut replies);
            }
        }
        for frame in frames(replies) {
            answered.push(decode_frame(&frame).expect("trame"));
            asked.extend(frames(deliver(&mut taker, FROM, frame)));
            kept_aside |= answered.len() == 1 && !holds(&taker, &cut[1].1);
        }
    }

    assert!(
        answered
            .iter()
            .all(|body| matches!(body, FrameBody::CompressedUnit(_))),
        "{answered:?}"
    );
    assert!(kept_aside, "la première retirée reçue reste à part");
    for id in [valid, cut[0].1, cut[1].1, above.1] {
        assert!(holds(&taker, &id), "{id:?}");
    }
}
