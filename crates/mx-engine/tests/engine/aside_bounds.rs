//! Bornes de la réception d'une écriture retirée : lectures du journal quand des écritures
//! attendent sur une longue pile, et deux chaînes de retirées qui se disputent l'antichambre.

use std::cell::Cell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use mx_core::{NodeId, OpId, Operation, UnixMillis};
use mx_crypto::compress;
use mx_engine::{
    decode_frame, encode_compressed_frame, encode_envelope_frame, Action, EngineConfig, Event,
    FrameBody, Ingestion, LinkId, Output, Refusal, ReleasedBytes,
};
use mx_ports::{Frame, Store};
use mx_store_mem::MemStore;

use crate::cut_parents::{
    engine_on, receive, revoke, TestEngine, BASE, CAPTURED, FROM, HONEST, NOW,
};
use crate::cut_parents_retained::{base_registry, engine_with};
use crate::support::{
    host, open_link, sealed, set, state_at, verified, CountingStore, FlakyStore, Reads,
};

fn write_on(seed: [u8; 32], entity: &str, offset: u64, parents: &[OpId]) -> (Operation, OpId) {
    let value = set(&offset.to_be_bytes());
    let op = state_at(seed, entity, BASE + offset, parents.to_vec(), value);
    let id = verified(&op, seed).id();
    (op, id)
}

const PILE: u64 = 1_000;
const WAITING: u64 = 16;
const TRACK: &str = "/t1/c42/state/track/7f3a";
const OTHER: &str = "/t1/c42/state/track/autre";

/// Un nœud informé dont le journal porte [`PILE`] écritures retirées sur `TRACK` ; rend le
/// sommet de la pile.
fn piled() -> (TestEngine<CountingStore>, Rc<Reads>, OpId) {
    let mut store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let (valid, mut top) = write_on(HONEST, TRACK, 10, &[]);
    store.insert(verified(&valid, HONEST)).expect("range");
    for rank in 0..PILE {
        let (op, id) = write_on(CAPTURED, TRACK, 100 + rank, &[top]);
        store.insert(verified(&op, CAPTURED)).expect("range");
        top = id;
    }
    let mut engine = engine_on(store);
    revoke(&mut engine);
    (engine, reads, top)
}

/// Met [`WAITING`] écritures en attente de `top` et de `other`, et rend leurs issues.
fn park(engine: &mut TestEngine<CountingStore>, top: OpId, other: OpId) {
    for rank in 0..WAITING {
        let (op, _) = write_on(HONEST, TRACK, 2_000 + rank, &[top, other]);
        let output = receive(engine, &op, HONEST);
        assert!(
            matches!(
                output.ingestions.as_slice(),
                [Ingestion::AwaitingParents { .. }]
            ),
            "{:?}",
            output.ingestions
        );
    }
}

/// Lectures du journal pendant la réception d'une écriture sans rapport, qui fait réexaminer
/// chaque attente.
fn reads_of_an_unrelated_write(engine: &mut TestEngine<CountingStore>, reads: &Reads) -> usize {
    let (unrelated, _) = write_on(HONEST, OTHER, 9_000, &[]);
    reads.reset();
    let output = receive(engine, &unrelated, HONEST);
    assert!(matches!(
        output.ingestions.as_slice(),
        [Ingestion::Inserted(_)]
    ));
    reads.totals().0
}

/// Deux lectures de parent par attente, et celles de l'écriture reçue.
const DIRECT_READS: usize = 40;

#[test]
fn a_waiting_write_over_a_long_pile_reads_its_direct_parents_only_while_nothing_is_aside() {
    let (mut engine, reads, top) = piled();
    let (_, never) = write_on(HONEST, TRACK, 90_000, &[]);
    park(&mut engine, top, never);

    let read = reads_of_an_unrelated_write(&mut engine, &reads);

    assert!(read <= DIRECT_READS, "{read}");
}

#[test]
fn a_write_missing_a_direct_parent_reads_no_pile_while_another_write_is_kept_aside() {
    let (mut engine, reads, top) = piled();
    let (_, valid) = write_on(HONEST, TRACK, 10, &[]);
    let (cut, cut_id) = write_on(CAPTURED, TRACK, 5_000, &[valid]);
    let (_, never) = write_on(HONEST, TRACK, 90_000, &[]);
    let (above, _) = write_on(HONEST, TRACK, 6_000, &[cut_id, never]);
    receive(&mut engine, &above, HONEST);
    let kept = receive(&mut engine, &cut, CAPTURED);
    assert_eq!(kept.ingestions, [Ingestion::KeptAside(cut_id)]);
    park(&mut engine, top, never);

    let read = reads_of_an_unrelated_write(&mut engine, &reads);

    assert!(read <= DIRECT_READS, "{read}");
}

/// La descente s'arrête à la treizième retirée, et l'attente est refusée, pas rouverte à chaque
/// passage.
#[test]
fn a_descent_through_a_long_pile_stops_and_refuses_each_waiting_write_once() {
    let (mut engine, reads, top) = piled();
    let (_, valid) = write_on(HONEST, TRACK, 10, &[]);
    let (cut, cut_id) = write_on(CAPTURED, TRACK, 5_000, &[valid]);
    park(&mut engine, top, cut_id);
    reads.reset();

    let output = receive(&mut engine, &cut, CAPTURED);

    let refused = output.ingestions.iter().filter(|ingestion| {
        matches!(
            ingestion,
            Ingestion::Refused(Refusal::TooManyCutParents { .. })
        )
    });
    assert_eq!(refused.count(), 16, "{:?}", output.ingestions);
    // Treize retirées et leurs parents au plus, par attente et par passage.
    let read = reads.totals().0;
    assert!(read <= 16 * 80, "{read}");
    assert!(reads_of_an_unrelated_write(&mut engine, &reads) <= DIRECT_READS);
}

/// La pile du journal ne fait pas refuser une écriture dont un parent direct manque encore.
#[test]
fn a_write_over_a_long_pile_still_waits_for_its_missing_direct_parent() {
    let (mut engine, _, top) = piled();
    let (late, late_id) = write_on(HONEST, TRACK, 3_000, &[]);
    let (_, valid) = write_on(HONEST, TRACK, 10, &[]);
    let (cut, cut_id) = write_on(CAPTURED, TRACK, 5_000, &[valid]);
    let (_, never) = write_on(HONEST, TRACK, 90_000, &[]);
    let (holder, _) = write_on(HONEST, TRACK, 6_000, &[cut_id, never]);
    receive(&mut engine, &holder, HONEST);
    receive(&mut engine, &cut, CAPTURED);
    let (above, above_id) = write_on(HONEST, TRACK, 7_000, &[top, late_id]);
    let waiting = receive(&mut engine, &above, HONEST);
    assert!(
        matches!(
            waiting.ingestions.as_slice(),
            [Ingestion::AwaitingParents { .. }]
        ),
        "{:?}",
        waiting.ingestions
    );

    let output = receive(&mut engine, &late, HONEST);

    assert!(
        output.ingestions.contains(&Ingestion::Inserted(above_id)),
        "{:?}",
        output.ingestions
    );
}

/// Un voisin qui répond à chaque demande de parents, une trame à la fois.
struct Neighbor {
    held: BTreeMap<OpId, Frame>,
    queue: VecDeque<(LinkId, Frame)>,
}

impl Neighbor {
    fn answer(&mut self, output: &Output) {
        for action in &output.actions {
            let Action::Send { to, frame } = action else {
                continue;
            };
            let mut bodies = vec![decode_frame(frame).expect("trame")];
            while let Some(body) = bodies.pop() {
                match body {
                    FrameBody::Composite(composite) => bodies.extend(composite),
                    FrameBody::ParentsRequest(request) => {
                        for prefix in request.prefixes() {
                            for (id, frame) in &self.held {
                                if id.prefix() == *prefix {
                                    self.queue.push_back((*to, frame.clone()));
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Rend le crédit de chaque trame émise, et réunit les sorties.
fn credited(engine: &mut TestEngine, mut output: Output, now: u64) -> Output {
    let mut from = 0;
    while let Some(action) = output.actions.get(from) {
        from += 1;
        if let Action::Send { to, frame } = action {
            let event = Event::LinkReady {
                link: *to,
                bytes: ReleasedBytes(frame.bytes.len()),
                now: host(UnixMillis(now)),
            };
            let more = engine.handle(event).expect("crédit");
            output.actions.extend(more.actions);
            output.ingestions.extend(more.ingestions);
        }
    }
    output
}

/// Deux écritures sur deux entités, chacune sur `len` retirées qu'un voisin redonne une trame
/// toutes les `latency` ms, la seconde arrivant `gap` ms après la première ; chacune est
/// redonnée toutes les deux minutes. `links` : le voisin qui donne chacune. Rend la durée au
/// bout de laquelle les deux sont au journal, ou `None` après une heure.
fn two_chains(len: u64, latency: u64, gap: u64, links: [LinkId; 2]) -> Option<u64> {
    let mut config = EngineConfig::class_0();
    config.admission = EngineConfig::default().admission;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    open_link(&mut engine, links[0]);
    if links[1] != links[0] {
        open_link(&mut engine, links[1]);
    }
    revoke(&mut engine);
    let mut neighbor = Neighbor {
        held: BTreeMap::new(),
        queue: VecDeque::new(),
    };
    let mut tops = Vec::new();
    for (entity, link) in ["/t1/c42/state/track/aa", "/t1/c42/state/track/bb"]
        .into_iter()
        .zip(links)
    {
        let (valid, mut top) = write_on(HONEST, entity, 10, &[]);
        receive(&mut engine, &valid, HONEST);
        for rank in 0..len {
            let (op, id) = write_on(CAPTURED, entity, 100 + rank, &[top]);
            let frame = encode_envelope_frame(&sealed(&op, CAPTURED), 400).expect("tient");
            neighbor.held.insert(id, frame);
            top = id;
        }
        let (above, id) = write_on(HONEST, entity, 900, &[top]);
        let frame = encode_envelope_frame(&sealed(&above, HONEST), 400).expect("tient");
        tops.push((link, frame, id));
    }
    let start = NOW.0;
    let mut due = [start, start + gap];
    let mut now = start;
    while now - start <= 3_600_000 {
        for (due, (link, frame, _)) in due.iter_mut().zip(&tops) {
            if now >= *due {
                *due += 120_000;
                neighbor.queue.push_back((*link, frame.clone()));
            }
        }
        let event = if let Some((from, frame)) = neighbor.queue.pop_front() {
            now += latency;
            Event::FrameReceived {
                peer: NodeId([0; 32]),
                from,
                frame,
                now: host(UnixMillis(now)),
            }
        } else {
            now += 100;
            Event::Tick {
                now: host(UnixMillis(now)),
            }
        };
        let output = engine.handle(event).expect("événement");
        let output = credited(&mut engine, output, now);
        neighbor.answer(&output);
        let stored =
            |(_, _, id): &(LinkId, Frame, OpId)| engine.store().get(id).expect("lecture").is_some();
        if tops.iter().all(stored) {
            return Some(now - start);
        }
    }
    None
}

#[test]
fn two_chains_of_twelve_from_one_neighbor_both_enter() {
    assert!(two_chains(12, 300, 0, [FROM, FROM]).is_some());
}

#[test]
fn two_chains_of_eight_on_a_slower_link_both_enter() {
    assert!(two_chains(8, 500, 0, [FROM, FROM]).is_some());
}

#[test]
fn two_chains_of_twelve_that_start_apart_both_enter() {
    assert!(two_chains(12, 1_000, 5_000, [FROM, FROM]).is_some());
}

#[test]
fn two_chains_from_two_neighbors_both_enter() {
    assert!(two_chains(12, 1_000, 0, [FROM, LinkId(8)]).is_some());
}

/// Une chaîne de `len` retirées de `entity`, que le voisin sait redonner en forme compressée,
/// et l'écriture posée dessus et sur `beside`.
fn compressed_chain(
    neighbor: &mut Neighbor,
    engine: &mut TestEngine,
    entity: &str,
    len: u64,
    beside: &[OpId],
) -> (Operation, OpId) {
    let (valid, mut top) = write_on(HONEST, entity, 10, &[]);
    receive(engine, &valid, HONEST);
    for rank in 0..len {
        let (op, id) = write_on(CAPTURED, entity, 100 + rank, &[top]);
        neighbor.held.insert(id, compressed(&op, CAPTURED));
        top = id;
    }
    let parents: Vec<OpId> = std::iter::once(top).chain(beside.iter().copied()).collect();
    write_on(HONEST, entity, 900, &parents)
}

fn compressed(op: &Operation, seed: [u8; 32]) -> Frame {
    let form = compress(&sealed(op, seed)).expect("compressible");
    encode_compressed_frame(&form, 1_200).expect("tient")
}

/// Une seule file pour deux voisins, forme compressée, tampon de seize trames non vérifiées :
/// l'un donne une chaîne de neuf, l'autre une nouvelle chaîne de douze toutes les cinq secondes,
/// chacune sous une écriture qui attend aussi un parent pas encore reçu.
#[test]
fn a_compressed_chain_from_the_less_loaded_neighbor_enters() {
    let other = LinkId(8);
    let config = EngineConfig::default();
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    open_link(&mut engine, FROM);
    open_link(&mut engine, other);
    revoke(&mut engine);
    let mut neighbor = Neighbor {
        held: BTreeMap::new(),
        queue: VecDeque::new(),
    };
    let (above, above_id) = compressed_chain(&mut neighbor, &mut engine, TRACK, 9, &[]);
    let above = compressed(&above, HONEST);
    let (_, late) = write_on(HONEST, OTHER, 90_000, &[]);
    let start = NOW.0;
    let (mut now, mut own_due, mut other_due, mut given) = (start, start, start, 0);
    while engine.store().get(&above_id).expect("lecture").is_none() {
        assert!(now - start < 600_000, "pas entrée en dix minutes");
        if now >= other_due {
            other_due = now + 5_000;
            given += 1;
            let entity = format!("/t1/c42/state/track/n{given}");
            let (top, _) = compressed_chain(&mut neighbor, &mut engine, &entity, 12, &[late]);
            let frame = encode_envelope_frame(&sealed(&top, HONEST), 400).expect("tient");
            neighbor.queue.push_back((other, frame));
        }
        if now >= own_due {
            own_due += 120_000;
            neighbor.queue.push_back((FROM, above.clone()));
        }
        let event = if let Some((from, frame)) = neighbor.queue.pop_front() {
            now += 100;
            Event::FrameReceived {
                peer: NodeId([0; 32]),
                from,
                frame,
                now: host(UnixMillis(now)),
            }
        } else {
            now += 100;
            Event::Tick {
                now: host(UnixMillis(now)),
            }
        };
        let output = engine.handle(event).expect("événement");
        let output = credited(&mut engine, output, now);
        neighbor.answer(&output);
    }
}

/// Huit voisins occupent les 96 places de retirées que plus rien n'attend ; la chaîne d'un
/// neuvième entre quand même.
#[test]
fn cut_writes_that_nothing_waits_for_any_more_never_keep_a_chain_out() {
    let mut config = EngineConfig::default();
    // Cent écritures au même instant.
    config.admission.verif_budget = None;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    let (valid, valid_id) = write_on(HONEST, TRACK, 10, &[]);
    receive(&mut engine, &valid, HONEST);
    revoke(&mut engine);
    let links: Vec<LinkId> = (20..28).map(LinkId).collect();
    for link in &links {
        open_link(&mut engine, *link);
    }
    for (rank, link) in (0..96).zip(links.iter().cycle()) {
        let (cut, cut_id) = write_on(CAPTURED, TRACK, 100 + rank, &[valid_id]);
        let (_, never) = write_on(CAPTURED, TRACK, 300 + rank, &[valid_id]);
        let (waiting, _) = write_on(HONEST, TRACK, 500 + rank, &[cut_id, never]);
        receive(&mut engine, &waiting, HONEST);
        let output = receive_on(&mut engine, &cut, CAPTURED, *link);
        assert_eq!(output.ingestions, [Ingestion::KeptAside(cut_id)]);
    }
    for second in 1..=1_200 {
        let now = host(UnixMillis(NOW.0 + second * 1_000));
        engine.handle(Event::Tick { now }).expect("tic");
    }

    let mut top = valid_id;
    let chain: Vec<Operation> = (0..12)
        .map(|rank| {
            let (op, id) = write_on(CAPTURED, TRACK, 700 + rank, &[top]);
            top = id;
            op
        })
        .collect();
    let (above, above_id) = write_on(HONEST, TRACK, 900, &[top]);
    receive(&mut engine, &above, HONEST);
    for op in chain.iter().rev() {
        receive(&mut engine, op, CAPTURED);
    }

    assert!(engine.store().get(&above_id).expect("lecture").is_some());
}

/// Quatre retirées d'un voisin dont l'attente est abandonnée cèdent leur place à la chaîne d'un
/// autre, pourtant plus chargé.
#[test]
fn a_cut_write_that_nothing_waits_for_any_more_gives_up_its_place_first() {
    // En classe 0 : douze places.
    let mut config = EngineConfig::class_0();
    config.admission = EngineConfig::default().admission;
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    let (valid, valid_id) = write_on(HONEST, TRACK, 10, &[]);
    receive(&mut engine, &valid, HONEST);
    revoke(&mut engine);
    let other = LinkId(8);
    // Sans lien ouvert, aucune relance n'est comptée.
    open_link(&mut engine, FROM);
    open_link(&mut engine, other);
    for rank in 0..4 {
        let (cut, cut_id) = write_on(CAPTURED, TRACK, 100 + rank, &[valid_id]);
        let (_, never) = write_on(CAPTURED, TRACK, 200 + rank, &[valid_id]);
        let (waiting, _) = write_on(HONEST, TRACK, 300 + rank, &[cut_id, never]);
        receive(&mut engine, &waiting, HONEST);
        let output = receive_on(&mut engine, &cut, CAPTURED, other);
        assert_eq!(output.ingestions, [Ingestion::KeptAside(cut_id)]);
    }
    for second in 1..=1_200 {
        let now = host(UnixMillis(NOW.0 + second * 1_000));
        engine.handle(Event::Tick { now }).expect("tic");
    }
    assert_eq!(engine.abandoned(), 4);

    let mut top = valid_id;
    let chain: Vec<Operation> = (0..12)
        .map(|rank| {
            let (op, id) = write_on(CAPTURED, TRACK, 400 + rank, &[top]);
            top = id;
            op
        })
        .collect();
    let (above, above_id) = write_on(HONEST, TRACK, 900, &[top]);
    receive(&mut engine, &above, HONEST);
    for op in chain.iter().rev() {
        receive(&mut engine, op, CAPTURED);
    }

    assert!(engine.store().get(&above_id).expect("lecture").is_some());
}

fn receive_on(engine: &mut TestEngine, op: &Operation, seed: [u8; 32], from: LinkId) -> Output {
    let event = Event::FrameReceived {
        peer: NodeId([0; 32]),
        from,
        frame: encode_envelope_frame(&sealed(op, seed), 400).expect("tient"),
        now: host(NOW),
    };
    engine.handle(event).expect("réception")
}

#[test]
fn a_storage_error_between_cut_writes_is_repaired_by_a_new_delivery() {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let inserts_left = Rc::clone(&store.inserts_left);
    let mut engine = engine_on(store);
    let (valid, valid_id) = write_on(HONEST, TRACK, 10, &[]);
    receive(&mut engine, &valid, HONEST);
    revoke(&mut engine);
    let (low, low_id) = write_on(CAPTURED, TRACK, 100, &[valid_id]);
    let (high, high_id) = write_on(CAPTURED, TRACK, 101, &[low_id]);
    let (above, above_id) = write_on(HONEST, TRACK, 900, &[high_id]);
    receive(&mut engine, &above, HONEST);
    receive(&mut engine, &high, CAPTURED);
    let held = |engine: &TestEngine<FlakyStore>| {
        [low_id, high_id, above_id].map(|id| {
            let found = engine.store().get(&id).expect("lecture");
            found.is_some()
        })
    };
    inserts_left.set(1);

    let failed = engine.handle(Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame: encode_envelope_frame(&sealed(&low, CAPTURED), 400).expect("tient"),
        now: host(NOW),
    });

    assert!(failed.is_err());
    assert_eq!(held(&engine), [true, false, false]);
    inserts_left.set(usize::MAX);
    receive(&mut engine, &above, HONEST);
    receive(&mut engine, &high, CAPTURED);
    assert_eq!(held(&engine), [true, true, true]);
}
