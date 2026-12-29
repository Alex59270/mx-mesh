//! Chaîne A–B–C à graine fixe : un administrateur révoque C, A reçoit la révocation, B
//! l'apprend par le lien A–B et ferme son lien avec C. Liaisons simulées (20 ms, 10 % de
//! pertes), temps virtuel, modes `noise` et clé partagée.
//!
//! L'administrateur est une clé distincte, hors de la chaîne : une clé d'administration n'écrit
//! pas hors de `_mx`, A ne pourrait donc pas être publié par les autres s'il l'était.
//!
//! L'horizon de la révocation est une heure dans le futur : passé, le registre refuserait à lui
//! seul l'écriture que C fait après la fermeture, et elle ne prouverait rien.
//!
//! **Ce que l'essai en clé partagée ne prouve pas** : C garde la clé et peut encore lire ce qu'il
//! capte. L'essai compte seulement ce que B émet vers C.

#[path = "revocation_link/harness.rs"]
mod harness;

use harness::{Crossing, Mode, Target, World, A, B, C, STEP};

const SEED_1: u64 = 1;
const SEED_2: u64 = 2;
const SEED_3: u64 = 3;
/// Pas au plus pour une convergence, ou pour que la révocation arrive.
const STEPS: u64 = 3_000;
/// Temps laissé à C sur la session de lien qu'il croit ouverte.
const OLD_SESSION_MS: u64 = 10_000;
/// Temps laissé ensuite : au-delà des huit envois d'une demande de poignée de main.
const AFTER_MS: u64 = 200_000;
/// Délai après lequel plus aucune trame émise avant la fermeture n'est en route.
const IN_FLIGHT_MS: u64 = 1_000;
/// Octet de type d'une demande de poignée de main `noise`.
const HANDSHAKE_REQUEST: u8 = 1;

/// Vrai si `done` le devient en [`STEPS`] pas au plus.
fn run_until(world: &mut World, done: impl Fn(&World) -> bool) -> bool {
    for _ in 0..STEPS {
        if done(world) {
            return true;
        }
        world.step();
    }
    done(world)
}

fn count(log: &[Crossing], from: usize, to: usize, since: u64) -> usize {
    log.iter()
        .filter(|c| c.from == from && c.to == to && c.at >= since)
        .count()
}

/// Chacun publie la valeur des deux autres.
fn converged(world: &World, values: &[Vec<u8>; 3]) -> bool {
    [A, B, C].into_iter().all(|side| {
        [A, B, C]
            .into_iter()
            .all(|other| other == side || world.published(side, &values[other]))
    })
}

/// Les trois écrivent et convergent.
fn start(mode: Mode, seed: u64) -> World {
    let mut world = World::new(mode, seed);
    let values = [
        world.put(A, "a1").value,
        world.put(B, "b1").value,
        world.put(C, "c1").value,
    ];
    assert!(
        run_until(&mut world, |w| converged(w, &values)),
        "{mode:?}, graine {seed} : pas de convergence avant la révocation"
    );
    assert!(
        count(&world.emitted, B, C, 0) > 0,
        "{mode:?}, graine {seed} : B n'a rien émis vers C"
    );
    world
}

/// Les compteurs d'un essai de fermeture.
#[derive(Debug, PartialEq, Eq)]
struct Report {
    revoked_at: u64,
    closed_at: u64,
    emitted: Vec<Crossing>,
    arrived: Vec<Crossing>,
    handshake_requests: usize,
}

fn closure(mode: Mode, seed: u64) -> Report {
    let case = format!("{mode:?}, graine {seed}");
    let mut world = start(mode, seed);

    let revoked_at = world.now;
    world.revoke(Target::C);
    assert!(
        world.knows_revoked(A, Target::C) && !world.knows_revoked(B, Target::C),
        "{case} : seul A connaît la révocation à l'injection"
    );
    let closed = run_until(&mut world, |w| !w.closings(B).is_empty());
    assert!(
        closed,
        "{case} : pas de fermeture en {} ms ; B a émis {} trames vers C depuis la révocation",
        STEPS * STEP,
        count(&world.emitted, B, C, revoked_at)
    );
    let closing = world.closings(B)[0];
    assert_eq!(closing.peer, C, "{case}");

    let after_a = world.put(A, "a2");
    let after_b = world.put(B, "b2");
    let after_c = world.put(C, "c2");
    let written_at = world.now;
    world.run(OLD_SESSION_MS);
    // Deux pas : le premier émet, le second livre.
    assert!(
        count(&world.arrived, C, B, written_at + 2 * STEP) > 0,
        "{case} : rien de C n'arrive chez B après son écriture"
    );
    if mode == Mode::Noise {
        world.reopen(C, B);
    }
    world.run(AFTER_MS);

    // B a fermé une fois et n'a pas rouvert.
    assert_eq!(world.closings(B).len(), 1, "{case}");
    assert_eq!(world.tally(B, C).downs, 1, "{case}");
    assert_eq!(world.tally(B, C).ups, 1, "{case}");
    assert!(!world.has_link(B, C), "{case}");

    // Plus rien de B vers C.
    assert_eq!(
        count(&world.emitted, B, C, closing.at),
        0,
        "{case} : B émet encore vers C"
    );
    assert_eq!(world.tally(B, C).asked, closing.asked, "{case}");
    assert!(
        count(&world.emitted, B, A, closing.at) > 0,
        "{case} : B n'émet plus du tout"
    );

    // Rien de C ne revient.
    assert!(
        count(&world.arrived, C, B, closing.at + IN_FLIGHT_MS) > 0,
        "{case} : plus rien de C n'arrive chez B"
    );
    assert_eq!(world.tally(B, C).given, closing.given, "{case}");
    assert!(!world.published(B, &after_c.value), "{case} : B publie C");
    assert!(!world.published(A, &after_c.value), "{case} : A publie C");

    // A et B continuent.
    assert!(world.published(B, &after_a.value), "{case} : A vers B");
    assert!(world.published(A, &after_b.value), "{case} : B vers A");

    let handshake_requests = world
        .arrived
        .iter()
        .filter(|c| c.from == C && c.to == B && c.at >= closing.at)
        .filter(|c| mode == Mode::Noise && c.kind == HANDSHAKE_REQUEST)
        .count();
    if mode == Mode::Noise {
        assert!(
            handshake_requests >= 2,
            "{case} : {handshake_requests} demandes de C après la fermeture"
        );
    }

    println!(
        "SIMULÉ, {case} : fermeture {} ms après la révocation",
        closing.at - revoked_at
    );
    let report = Report {
        revoked_at,
        closed_at: closing.at,
        emitted: world.emitted.clone(),
        arrived: world.arrived.clone(),
        handshake_requests,
    };

    // Seul le lien fermé arrêtait l'écriture de C : donnée autrement, B l'admet et la publie.
    assert!(
        world.hand_over_from_c(B, after_c.id),
        "{case} : le registre de B n'admet pas l'écriture de C"
    );
    assert!(world.published(B, &after_c.value), "{case}");

    report
}

/// L'administrateur révoque un nœud absent de la chaîne : le lien B–C reste ouvert.
fn witness(mode: Mode, seed: u64) {
    let case = format!("{mode:?}, graine {seed}");
    let mut world = start(mode, seed);

    let revoked_at = world.now;
    world.revoke(Target::Third);
    assert!(
        world.knows_revoked(A, Target::Third) && !world.knows_revoked(B, Target::Third),
        "{case} : seul A connaît la révocation à l'injection"
    );
    assert!(
        run_until(&mut world, |w| w.knows_revoked(B, Target::Third)),
        "{case} : la révocation n'arrive pas chez B"
    );
    let values = [
        world.put(A, "a2").value,
        world.put(B, "b2").value,
        world.put(C, "c2").value,
    ];
    assert!(
        run_until(&mut world, |w| converged(w, &values)),
        "{case} : pas de convergence après la révocation d'un tiers"
    );

    assert!(world.closings(B).is_empty(), "{case}");
    assert!(world.has_link(B, C), "{case}");
    assert_eq!(world.tally(B, C).ups, 1, "{case}");
    assert_eq!(world.tally(B, C).downs, 0, "{case}");
    assert!(count(&world.emitted, B, C, revoked_at) > 0, "{case}");
}

#[test]
fn in_noise_at_seed_1_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Noise, SEED_1);
}

#[test]
fn in_noise_at_seed_2_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Noise, SEED_2);
}

// Même si l'hôte, après LinkDown, gardait le lien et lui passait encore les trames de C, l'écriture
// de C n'arriverait pas à B sur cette graine : sa non-publication ne prouve rien ici. Ce sont les
// trames émises vers C et `given` qui montrent la fermeture.
#[test]
fn in_noise_at_seed_3_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Noise, SEED_3);
}

#[test]
fn with_a_shared_key_at_seed_1_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Psk, SEED_1);
}

#[test]
fn with_a_shared_key_at_seed_2_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Psk, SEED_2);
}

#[test]
fn with_a_shared_key_at_seed_3_the_relay_closes_its_link_to_the_revoked_node() {
    closure(Mode::Psk, SEED_3);
}

#[test]
fn in_noise_at_seed_1_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Noise, SEED_1);
}

#[test]
fn in_noise_at_seed_2_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Noise, SEED_2);
}

#[test]
fn in_noise_at_seed_3_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Noise, SEED_3);
}

#[test]
fn with_a_shared_key_at_seed_1_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Psk, SEED_1);
}

#[test]
fn with_a_shared_key_at_seed_2_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Psk, SEED_2);
}

#[test]
fn with_a_shared_key_at_seed_3_revoking_an_absent_node_leaves_the_link_open() {
    witness(Mode::Psk, SEED_3);
}

#[test]
fn in_noise_the_same_seed_gives_the_same_run() {
    assert_eq!(closure(Mode::Noise, SEED_1), closure(Mode::Noise, SEED_1));
}

#[test]
fn with_a_shared_key_the_same_seed_gives_the_same_run() {
    assert_eq!(closure(Mode::Psk, SEED_1), closure(Mode::Psk, SEED_1));
}
