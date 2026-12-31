//! Antichambre en mode feuille : un voisin servi à la fois.

use mx_core::{NodeId, OpId, Operation, UnixMillis};
use mx_engine::{encode_envelope_frame, EngineConfig, Event, Ingestion, LinkId};
use mx_store_mem::MemStore;

use crate::aside::{cramped, cut_chain, write_at};
use crate::cut_parents::{put, receive, revoke, TestEngine, CAPTURED, FROM, HONEST, NOW};
use crate::cut_parents_retained::{base_registry, engine_with};
use crate::support::{host, sealed};

const SECOND: LinkId = LinkId(8);
const THIRD: LinkId = LinkId(9);

/// Réglage par défaut, hors mode feuille, après la révocation.
fn informed() -> (TestEngine, OpId) {
    let config = EngineConfig::default();
    let mut engine = engine_with(MemStore::new(), base_registry(), config);
    let valid = put(&mut engine, HONEST, 10, &[]);
    revoke(&mut engine);
    (engine, valid)
}

/// Livre `op` de la part de `from`, `after` millisecondes après [`NOW`].
fn give(
    engine: &mut TestEngine,
    op: &Operation,
    seed: [u8; 32],
    from: LinkId,
    after: u64,
) -> Vec<Ingestion> {
    let frame = encode_envelope_frame(&sealed(op, seed), 400).expect("tient");
    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from,
            frame,
            now: host(UnixMillis(NOW.0 + after)),
        })
        .expect("réception")
        .ingestions
}

/// Une chaîne de retirées qu'un seul voisin donne, et l'écriture posée dessus.
struct Pile {
    from: LinkId,
    above: Operation,
    above_id: OpId,
    /// De la plus haute à la plus basse.
    cuts: Vec<Operation>,
}

impl Pile {
    fn new(valid: OpId, len: u64, offset: u64, from: LinkId) -> Self {
        Self::standing_on(valid, len, offset, from, Vec::new())
    }

    /// Une chaîne que rien ne complète : l'écriture posée dessus attend aussi un parent que
    /// personne n'envoie.
    fn endless(valid: OpId, len: u64, offset: u64, from: LinkId) -> Self {
        let (_, never) = write_at(CAPTURED, offset + 600, &[valid]);
        Self::standing_on(valid, len, offset, from, vec![never])
    }

    fn standing_on(
        valid: OpId,
        len: u64,
        offset: u64,
        from: LinkId,
        mut parents: Vec<OpId>,
    ) -> Self {
        let chain = cut_chain(valid, len, offset);
        parents.push(chain.last().expect("non vide").1);
        parents.sort();
        let (above, above_id) = write_at(HONEST, offset + 500, &parents);
        let cuts = chain.into_iter().rev().map(|(op, _)| op).collect();
        Self {
            from,
            above,
            above_id,
            cuts,
        }
    }
}

/// Livre les écritures posées sur `piles`, puis leurs retirées une à une à tour de rôle. Rend les
/// écritures entrées au journal.
fn together(engine: &mut TestEngine, piles: &[&Pile], after: u64) -> Vec<OpId> {
    let mut seen = Vec::new();
    for pile in piles {
        seen.extend(give(engine, &pile.above, HONEST, pile.from, after));
    }
    let longest = piles.iter().map(|pile| pile.cuts.len()).max().unwrap_or(0);
    for rank in 0..longest {
        for pile in piles {
            if let Some(cut) = pile.cuts.get(rank) {
                seen.extend(give(engine, cut, CAPTURED, pile.from, after));
            }
        }
    }
    seen.iter()
        .filter_map(|ingestion| match ingestion {
            Ingestion::Inserted(id) => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn two_neighbors_giving_seven_cut_writes_at_once_both_get_in() {
    let (mut engine, valid) = cramped();
    let first = Pile::new(valid, 7, 100, FROM);
    let second = Pile::new(valid, 7, 200, SECOND);

    let entered = together(&mut engine, &[&first, &second], 0);
    let later = together(&mut engine, &[&second], 0);

    assert_eq!(entered, [first.above_id]);
    assert_eq!(later, [second.above_id]);
}

#[test]
fn a_neighbor_that_never_ends_its_chain_keeps_the_turn_for_sixty_seconds() {
    let (mut engine, valid) = cramped();
    // Le premier servi a le plus grand lien : le tour revient ensuite au plus petit.
    let stuck = Pile::endless(valid, 12, 100, SECOND);
    let honest = Pile::new(valid, 7, 200, FROM);
    assert_eq!(together(&mut engine, &[&stuck], 0), []);

    assert_eq!(together(&mut engine, &[&honest], 60_000), []);
    assert_eq!(together(&mut engine, &[&honest], 60_001), [honest.above_id]);
}

#[test]
fn the_turn_goes_to_the_next_link_and_leaves_a_neighbor_that_holds_nothing() {
    let (mut engine, valid) = cramped();
    let stuck = Pile::endless(valid, 10, 100, FROM);
    let second = Pile::new(valid, 7, 200, SECOND);
    let third = Pile::new(valid, 7, 300, THIRD);
    let again = Pile::new(valid, 7, 400, SECOND);
    together(&mut engine, &[&stuck], 0);
    together(&mut engine, &[&third, &second], 0);

    // Le tour du premier a passé : le lien suivant est servi, même s'il donne après.
    let entered = together(&mut engine, &[&third, &second], 60_001);
    // Il n'a plus rien : son tour passe sans attendre, même s'il redonne aussitôt.
    let next = together(&mut engine, &[&again, &third], 60_001);

    assert_eq!(entered, [second.above_id]);
    assert_eq!(next, [third.above_id]);
}

#[test]
fn a_neighbor_whose_link_closes_during_its_turn_loses_it_within_sixty_seconds() {
    let (mut engine, valid) = cramped();
    let gone = Pile::endless(valid, 12, 100, SECOND);
    let honest = Pile::new(valid, 7, 200, FROM);
    together(&mut engine, &[&gone], 0);
    engine
        .handle(Event::LinkDown { link: SECOND })
        .expect("lien fermé");

    assert_eq!(together(&mut engine, &[&honest], 60_001), [honest.above_id]);
}

#[test]
fn a_neighbor_alone_gets_twelve_cut_writes_in_across_the_end_of_its_turn() {
    let (mut engine, valid) = cramped();
    let pile = Pile::new(valid, 12, 100, FROM);
    receive(&mut engine, &pile.above, HONEST);

    let (early, late) = pile.cuts.split_at(6);
    for cut in early {
        give(&mut engine, cut, CAPTURED, FROM, 0);
    }
    let seen: Vec<Ingestion> = late
        .iter()
        .flat_map(|cut| give(&mut engine, cut, CAPTURED, FROM, 61_000))
        .collect();

    assert_eq!(seen.last(), Some(&Ingestion::Inserted(pile.above_id)));
}

#[test]
fn outside_leaf_mode_the_neighbor_holding_the_most_still_gives_up_a_place() {
    let (mut engine, valid) = informed();
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (third, third_id) = write_at(CAPTURED, 102, &[valid]);
    let (_, never) = write_at(CAPTURED, 103, &[valid]);
    let mut parents = vec![third_id, never];
    parents.sort();
    let (waiting, _) = write_at(HONEST, 800, &parents);
    let (above, above_id) = write_at(HONEST, 900, &[first_id, second_id]);
    // Le gros voisin donne le premier : en mode feuille, il serait servi.
    let cuts: Vec<(Operation, OpId)> = (0..95)
        .map(|rank| write_at(CAPTURED, 1_000 + rank, &[valid]))
        .collect();
    for (offset, pair) in (3_000..).zip(cuts.chunks(2)) {
        let mut parents: Vec<OpId> = pair.iter().map(|(_, id)| *id).collect();
        parents.push(never);
        parents.sort();
        let (waiting, _) = write_at(HONEST, offset, &parents);
        receive(&mut engine, &waiting, HONEST);
    }
    for (cut, _) in &cuts {
        give(&mut engine, cut, CAPTURED, FROM, 0);
    }
    receive(&mut engine, &above, HONEST);
    receive(&mut engine, &waiting, HONEST);
    give(&mut engine, &first, CAPTURED, SECOND, 0);
    // La quatre-vingt-dix-septième vient d'un troisième voisin : la place est reprise au gros.
    give(&mut engine, &third, CAPTURED, THIRD, 0);

    let seen = give(&mut engine, &second, CAPTURED, SECOND, 0);

    assert_eq!(
        seen,
        [
            Ingestion::KeptAside(second_id),
            Ingestion::Inserted(above_id)
        ]
    );
}

#[test]
fn outside_leaf_mode_a_ninety_seventh_neighbor_takes_the_place_of_the_oldest_cut_write() {
    let (mut engine, valid) = informed();
    let (first, first_id) = write_at(CAPTURED, 100, &[valid]);
    let (second, second_id) = write_at(CAPTURED, 101, &[valid]);
    let (_, never) = write_at(CAPTURED, 102, &[valid]);
    let (above, _) = write_at(HONEST, 900, &[first_id, second_id]);
    receive(&mut engine, &above, HONEST);
    give(&mut engine, &first, CAPTURED, LinkId(20), 0);
    let cuts: Vec<(Operation, OpId)> = (0..95)
        .map(|rank| write_at(CAPTURED, 1_000 + rank, &[valid]))
        .collect();
    for (offset, pair) in (3_000..).zip(cuts.chunks(2)) {
        let mut parents: Vec<OpId> = pair.iter().map(|(_, id)| *id).collect();
        parents.push(never);
        parents.sort();
        let (waiting, _) = write_at(HONEST, offset, &parents);
        receive(&mut engine, &waiting, HONEST);
    }
    for (link, (cut, _)) in (21..).zip(&cuts) {
        give(&mut engine, cut, CAPTURED, LinkId(link), 0);
    }

    let seen = give(&mut engine, &second, CAPTURED, LinkId(200), 0);

    assert_eq!(seen, [Ingestion::KeptAside(second_id)]);
}

#[test]
fn a_served_neighbor_emptied_just_before_the_places_run_out_loses_its_turn() {
    let (mut engine, valid) = cramped();
    let served = Pile::new(valid, 2, 100, FROM);
    let older = Pile::new(valid, 7, 200, THIRD);
    let younger = Pile::new(valid, 7, 300, SECOND);
    for pile in [&served, &older, &younger] {
        receive(&mut engine, &pile.above, HONEST);
    }
    let (top, bottom) = served.cuts.split_at(1);
    let (early, late) = younger.cuts.split_at(5);
    for (pile, cuts) in [
        (&served, top),
        (&older, &older.cuts[..6]),
        (&younger, early),
    ] {
        for cut in cuts {
            give(&mut engine, cut, CAPTURED, pile.from, 0);
        }
    }
    // La treizième : le servi la prend au plus récent, range sa chaîne et n'a plus rien.
    give(&mut engine, &bottom[0], CAPTURED, served.from, 0);

    let seen: Vec<Ingestion> = [&early[4..], late]
        .concat()
        .iter()
        .flat_map(|cut| give(&mut engine, cut, CAPTURED, younger.from, 0))
        .collect();

    assert_eq!(seen.last(), Some(&Ingestion::Inserted(younger.above_id)));
}

/// Deux voisins qui redonnent toutes les deux minutes ; la chaîne du premier dépasse les places.
fn second_pass_of_two_neighbors(len: u64) -> (Vec<OpId>, Vec<OpId>, OpId) {
    let (mut engine, valid) = cramped();
    let long = Pile::new(valid, 13, 100, FROM);
    let other = Pile::new(valid, len, 200, SECOND);
    let pass = |engine: &mut TestEngine, after| {
        let mut entered = together(engine, &[&long], after);
        entered.extend(together(engine, &[&other], after));
        entered
    };
    let first = pass(&mut engine, 0);
    let second = pass(&mut engine, 120_000);
    (first, second, other.above_id)
}

#[test]
fn a_neighbor_that_gives_after_a_longer_chain_gets_the_next_turn() {
    let (first, second, above) = second_pass_of_two_neighbors(7);

    assert_eq!(first, []);
    assert_eq!(second, [above]);
}

#[test]
fn a_single_cut_write_given_after_a_longer_chain_gets_the_next_turn() {
    let (first, second, above) = second_pass_of_two_neighbors(1);

    assert_eq!(first, []);
    assert_eq!(second, [above]);
}

#[test]
fn a_neighbor_that_gets_the_turn_while_holding_cut_writes_keeps_it_for_sixty_seconds() {
    let (mut engine, valid) = cramped();
    let stuck = Pile::endless(valid, 10, 100, FROM);
    let next = Pile::new(valid, 7, 200, SECOND);
    let other = Pile::new(valid, 7, 300, THIRD);
    together(&mut engine, &[&stuck], 0);
    for pile in [&next, &other] {
        receive(&mut engine, &pile.above, HONEST);
        give(&mut engine, &pile.cuts[0], CAPTURED, pile.from, 0);
    }

    // Le tour du premier a passé : le lien suivant le reçoit, à la réception d'un autre.
    let early: Vec<Ingestion> = other.cuts[1..]
        .iter()
        .flat_map(|cut| give(&mut engine, cut, CAPTURED, other.from, 60_001))
        .collect();

    assert!(!early.contains(&Ingestion::Inserted(other.above_id)));
    assert_eq!(together(&mut engine, &[&next], 60_001), [next.above_id]);
}
