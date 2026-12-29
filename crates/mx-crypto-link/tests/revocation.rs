//! La fermeture par l'hôte du lien d'un voisin révoqué, sur trois moteurs A, B, C et les liens
//! A–B et B–C, à temps et fil simulés. C est le voisin de B qu'on révoque. L'administrateur est
//! une clé distincte, celle d'aucun moteur (sauf dans le test du seuil), et ses révocations sont
//! injectées chez A (chez B dans l'essai du `Tick`).
//!
//! Là où un essai dit que rien de C n'est publié, l'horizon est dans le futur : l'écriture de C
//! reste valable et seule la fermeture l'arrête.

#[path = "revocation/harness.rs"]
mod harness;

use mx_core::{Hlc, OpId, Priority, PublicKey};
use mx_crypto_link::{LinkEvent, NOISE_OVERHEAD};
use mx_ports::LocalWrite;

use harness::{at, enrolment, key, registry, revocation, Mode, World, A, B, C, HOUR_MS};

const SEED_A: [u8; 32] = [0x0a; 32];
const SEED_B: [u8; 32] = [0x0b; 32];
/// La clé d'administration. Une clé d'ancre n'écrit pas de données : ce n'est la clé d'aucun
/// moteur, sauf mention.
const ADMIN: [u8; 32] = [0xa1; 32];
/// Administrateurs d'une ancre de 3 qui n'ont pas d'hôte.
const ADMIN_X: [u8; 32] = [0xa2; 32];
const ADMIN_Y: [u8; 32] = [0xa3; 32];
/// Un tiers enrôlé nulle part, sans hôte.
const SEED_D: [u8; 32] = [0x0d; 32];
/// Type d'une trame de données `noise`.
const DATA: u8 = 4;

/// Une clé pour C de part ou d'autre de celle de B : l'ordre des `NodeId` décide qui ouvre la
/// poignée de main.
fn seed_c(smaller_than_b: bool) -> [u8; 32] {
    let b = key(SEED_B).0;
    (0x40..=0xff_u8)
        .map(|byte| [byte; 32])
        .find(|&seed| (key(seed).0 < b) == smaller_than_b)
        .expect("une clé de chaque côté")
}

fn now_ms(world: &World) -> i64 {
    i64::try_from(world.now).expect("temps simulé")
}

/// L'horizon d'une heure avant l'instant présent.
fn recent(world: &World) -> Hlc {
    at(now_ms(world) - i64::try_from(HOUR_MS).expect("une heure"))
}

/// L'administrateur de clé `seed` signe `write` à l'instant présent, sur le poste de A.
fn admin_issues(world: &mut World, seed: [u8; 32], write: LocalWrite) -> OpId {
    let hlc = at(now_ms(world));
    world.inject(A, seed, write, hlc)
}

/// Un horizon dans un mois.
fn next_month(world: &World) -> Hlc {
    let month = 30 * 24 * i64::try_from(HOUR_MS).expect("une heure");
    at(now_ms(world) + month)
}

/// Trois hôtes aux registres ancrés sur `anchor`, qui enrôlent ceux de A, B et `seed_c` qui n'y
/// sont pas.
fn world_anchored(mode: Mode, anchor: &[[u8; 32]], seed_c: [u8; 32]) -> World {
    let seeds = [SEED_A, SEED_B, seed_c];
    let enrolments: Vec<_> = [SEED_A, SEED_B, seed_c]
        .into_iter()
        .filter(|seed| !anchor.contains(seed))
        .map(|seed| (ADMIN, enrolment(key(seed))))
        .collect();
    let registries = seeds.map(|_| registry(anchor, &enrolments));
    World::new(mode, seeds, registries)
}

fn world(mode: Mode, seed_c: [u8; 32]) -> World {
    world_anchored(mode, &[ADMIN], seed_c)
}

fn assert_all_up(world: &World) {
    for (side, peer) in [(A, B), (B, A), (B, C), (C, B)] {
        assert!(world.is_up(side, peer), "lien {side}->{peer} pas ouvert");
    }
}

fn settled(mut world: World) -> World {
    world.run(30_000);
    assert_all_up(&world);
    world
}

/// Tourne jusqu'à la fermeture du lien de B vers C.
fn turn_until_closed(world: &mut World) {
    for _ in 0..100 {
        if !world.has_link(B, C) {
            return;
        }
        world.turn();
    }
    panic!("B n'a pas fermé son lien vers C");
}

/// Tourne jusqu'à ce que B tienne la clé de `seed` pour révoquée.
fn turn_until_known(world: &mut World, seed: [u8; 32]) {
    for _ in 0..100 {
        if world.revoked(B, key(seed)) {
            return;
        }
        world.turn();
    }
    panic!("B n'a pas reçu la révocation");
}

fn assert_passes(world: &mut World, from: usize, to: usize, name: &str) {
    let value = world.put(from, name);
    // Une observation traverse B par la réconciliation, à sa période.
    world.run(60_000);
    assert!(world.published(to, &value), "{name} n'est pas arrivée");
}

/// A révoque C : B reçoit, relaie, ferme, et plus rien ne passe entre B et C.
fn cut_off(mode: Mode, seed_c: [u8; 32]) {
    let mut world = settled(world(mode, seed_c));
    assert_passes(&mut world, A, C, "avant-a");
    assert_passes(&mut world, C, A, "avant-c");

    let horizon = next_month(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    turn_until_known(&mut world, seed_c);
    let (mark, given) = (world.crossed.len(), world.given(B, C));

    let from_c = world.put(C, "apres-c");
    let from_a = world.put(A, "apres-a");
    let from_b = world.put(B, "apres-b");
    world.run(120_000);

    assert!(!world.published(B, &from_c), "B a publié l'écriture de C");
    assert!(world.published(B, &from_a) && world.published(A, &from_b));
    assert!(!world.published(C, &from_a));
    assert!(!world.published(C, &from_b));
    assert_eq!(world.crossed_since(mark, B, C).len(), 0);
    assert_eq!(world.given(B, C), given);
    assert!(!world.has_link(B, C));
    // La réception qui ferme le lien avait relayé, avant que B demande.
    assert!(world.closing_sends(B, C) > 0, "B n'a rien relayé vers C");
    assert_eq!((world.ups(B, C), world.downs(B, C)), (1, 1));
    assert!(world.is_up(A, B) && world.is_up(B, A));
    assert_eq!(world.downs(B, A), 0);
}

#[test]
fn a_noise_neighbor_of_greater_id_revoked_by_a_third_node_is_cut_off() {
    cut_off(Mode::Noise, seed_c(false));
}

#[test]
fn a_noise_neighbor_of_smaller_id_revoked_by_a_third_node_is_cut_off() {
    cut_off(Mode::Noise, seed_c(true));
}

#[test]
fn a_shared_key_neighbor_revoked_by_a_third_node_is_cut_off() {
    cut_off(Mode::Psk, seed_c(false));
}

/// B a reçu la révocation de C à l'horizon donné par `horizon`, qui ferme son lien vers lui. Rend
/// le réseau.
fn closed(seed_c: [u8; 32], horizon: fn(&World) -> Hlc) -> World {
    let mut world = settled(world(Mode::Noise, seed_c));
    let horizon = horizon(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    turn_until_known(&mut world, seed_c);
    world.run(5_000);
    world
}

/// C repart avec un lien neuf.
fn restart_c(world: &mut World) {
    world.drop_link(C, B);
    world.open(C, B);
}

fn new_handshake_gets_no_answer(seed_c: [u8; 32]) {
    let mut world = closed(seed_c, recent);
    let (mark, ups) = (world.crossed.len(), world.ups(C, B));
    restart_c(&mut world);
    world.run(120_000);

    assert!(
        !world.crossed_since(mark, C, B).is_empty(),
        "C n'a rien tenté"
    );
    assert_eq!(world.crossed_since(mark, B, C).len(), 0);
    assert_eq!(world.ups(C, B), ups);
    assert_eq!(world.ups(B, C), 1);
}

#[test]
fn a_new_handshake_of_the_revoked_neighbor_of_greater_id_gets_no_answer() {
    new_handshake_gets_no_answer(seed_c(false));
}

#[test]
fn a_new_handshake_of_the_revoked_neighbor_of_smaller_id_gets_no_answer() {
    new_handshake_gets_no_answer(seed_c(true));
}

/// Un hôte qui a manqué la demande pendant la poignée de main ferme quand même à `Opened`.
fn listening_link_is_destroyed(seed_c: [u8; 32]) {
    let mut world = closed(seed_c, next_month);
    let (mark, given) = (world.crossed.len(), world.given(B, C));
    let events = world.events(B, C).len();
    world.listen_unwatched(B, C);
    restart_c(&mut world);
    let from_c = world.put(C, "de-c");
    let from_b = world.put(B, "de-b");
    world.run(120_000);

    assert!(!world.published(B, &from_c), "B a publié l'écriture de C");
    let after = world.events(B, C).split_off(events);
    assert!(
        matches!(after.as_slice(), [LinkEvent::Opened(_)]),
        "{after:?}"
    );
    assert!(!world.has_link(B, C));
    assert_eq!(world.ups(B, C), 1);
    assert_eq!(world.given(B, C), given);
    assert!(!world.published(C, &from_b));
    // La confirmation vide est la seule trame de données que B puisse avoir émise.
    for crossing in world.crossed_since(mark, B, C) {
        assert!(
            crossing.kind != DATA || crossing.len == NOISE_OVERHEAD.0,
            "{crossing:?}"
        );
    }
}

#[test]
fn a_listening_link_toward_a_greater_id_is_destroyed_when_its_session_opens() {
    listening_link_is_destroyed(seed_c(false));
}

#[test]
fn a_listening_link_toward_a_smaller_id_is_destroyed_when_its_session_opens() {
    listening_link_is_destroyed(seed_c(true));
}

/// La révocation d'un tiers, que l'administrateur émet pour voir si `_mx` atteint encore C.
fn assert_registry_reaches_c(world: &mut World) {
    let horizon = recent(world);
    let id = admin_issues(world, ADMIN, revocation(key(SEED_D), horizon));
    world.run(10_000);
    assert!(world.received(C, id), "_mx n'atteint pas C");
}

#[test]
fn a_neighbor_the_registry_does_not_know_opens_a_session_and_receives_the_registry() {
    let seed_c = seed_c(false);
    let seeds = [SEED_A, SEED_B, seed_c];
    let without_c = [SEED_A, SEED_B].map(|seed| (ADMIN, enrolment(key(seed))));
    let registries = seeds.map(|_| registry(&[ADMIN], &without_c));
    let mut world = settled(World::new(Mode::Noise, seeds, registries));

    assert_registry_reaches_c(&mut world);
    assert!(world.has_link(B, C));
}

#[test]
fn an_administrator_neighbor_is_cut_off_only_at_the_second_vote() {
    // L'ancre compte ici les clés de B et de C : B vote depuis son propre moteur.
    let seed_c = seed_c(false);
    let mut world = settled(world_anchored(
        Mode::Noise,
        &[ADMIN, SEED_B, seed_c],
        seed_c,
    ));

    let horizon = recent(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    world.run(10_000);
    assert!(world.has_link(B, C) && world.is_up(B, C));
    assert_eq!(world.downs(B, C), 0);

    let horizon = recent(&world);
    world.write(B, revocation(key(seed_c), horizon));
    assert!(!world.has_link(B, C), "pas fermé après l'écriture locale");
    let mark = world.crossed.len();
    world.run(30_000);
    assert_eq!(world.crossed_since(mark, B, C).len(), 0);
}

#[test]
fn a_revocation_dated_in_the_future_closes_the_link_at_its_reception() {
    let seed_c = seed_c(false);
    let mut world = settled(world(Mode::Noise, seed_c));

    let horizon = next_month(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    turn_until_known(&mut world, seed_c);
    let closed_at_reception = !world.has_link(B, C);
    let from_c = world.put(C, "apres-c");
    world.run(120_000);

    assert!(!world.published(B, &from_c), "B a publié l'écriture de C");
    assert!(!world.published(A, &from_c), "A a publié l'écriture de C");
    assert!(closed_at_reception);
}

fn keeps_the_link(anchor: &[[u8; 32]], ops: &[([u8; 32], LocalWrite)], seed_c: [u8; 32]) {
    let seeds = [SEED_A, SEED_B, seed_c];
    let registries = seeds.map(|_| registry(anchor, ops));
    let c = key(seed_c);
    assert!(
        !registry(anchor, ops).is_authorized(&c, at(0)),
        "C devrait ne plus être autorisé"
    );
    let mut world = settled(World::new(Mode::Noise, seeds, registries));

    assert_registry_reaches_c(&mut world);
    assert!(world.is_up(B, C));
    assert_eq!(world.downs(B, C), 0);
}

fn expired_enrolment(target: PublicKey) -> LocalWrite {
    let (entity, payload) =
        mx_registry::enrolment_with_expiry("t1", &target, at(-1_000)).expect("enrôlement expirant");
    LocalWrite {
        entity,
        priority: Priority::Flash,
        payload,
    }
}

#[test]
fn an_expired_enrolment_leaves_the_link_open() {
    let seed_c = seed_c(false);
    let ops = [
        (ADMIN, enrolment(key(SEED_A))),
        (ADMIN, enrolment(key(SEED_B))),
        (ADMIN, expired_enrolment(key(seed_c))),
    ];
    keeps_the_link(&[ADMIN], &ops, seed_c);
}

#[test]
fn an_enrolment_by_a_revoked_administrator_leaves_the_link_open() {
    let seed_c = seed_c(false);
    let x = key(ADMIN_X);
    let ops = [
        (ADMIN, enrolment(key(SEED_A))),
        (ADMIN, enrolment(key(SEED_B))),
        (ADMIN_X, enrolment(key(seed_c))),
        (ADMIN, revocation(x, Hlc::from_raw(0))),
        (ADMIN_Y, revocation(x, Hlc::from_raw(0))),
    ];
    keeps_the_link(&[ADMIN, ADMIN_X, ADMIN_Y], &ops, seed_c);
}

#[test]
fn a_revocation_that_stops_counting_lets_the_link_reopen() {
    let seed_c = seed_c(false);
    let anchor = [ADMIN, ADMIN_X, ADMIN_Y];
    let mut world = settled(world_anchored(Mode::Noise, &anchor, seed_c));

    let horizon = recent(&world);
    admin_issues(&mut world, ADMIN_X, revocation(key(seed_c), horizon));
    turn_until_closed(&mut world);
    world.run(5_000);
    assert!(!world.has_link(B, C));

    let earlier = at(now_ms(&world) - 3 * i64::try_from(HOUR_MS).expect("une heure"));
    let x = key(ADMIN_X);
    admin_issues(&mut world, ADMIN, revocation(x, earlier));
    admin_issues(&mut world, ADMIN_Y, revocation(x, earlier));
    world.run(60_000);

    assert!(!world.revoked(B, key(seed_c)));
    assert!(world.is_up(B, C) && world.is_up(C, B));
    assert_eq!(world.ups(B, C), 2);
    assert_passes(&mut world, A, C, "retour-a");
    assert_passes(&mut world, C, A, "retour-c");
}

#[test]
fn the_revocation_of_a_third_party_closes_no_link() {
    let mut world = settled(world(Mode::Noise, seed_c(false)));

    assert_registry_reaches_c(&mut world);
    world.run(60_000);
    assert_all_up(&world);
    for (side, peer) in [(A, B), (B, A), (B, C), (C, B)] {
        assert_eq!(world.downs(side, peer), 0, "lien {side}->{peer}");
    }
}

#[test]
fn a_revocation_during_the_handshake_destroys_the_link_before_link_up() {
    let seed_c = seed_c(false);
    let mut world = world(Mode::Noise, seed_c);
    world.cut.extend([(B, C), (C, B)]);
    world.run(10_000);
    assert!(world.is_up(A, B) && world.is_up(B, A));
    assert!(world.has_link(B, C) && !world.is_up(B, C));
    let tried = world.crossed_since(0, B, C).len() + world.crossed_since(0, C, B).len();
    assert!(tried > 0, "aucune poignée de main en cours");

    let horizon = recent(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    turn_until_closed(&mut world);
    world.cut.clear();
    let mark = world.crossed.len();
    world.run(120_000);

    assert_eq!(world.ups(B, C), 0);
    assert_eq!(world.events(B, C), Vec::new());
    assert_eq!(world.crossed_since(mark, B, C).len(), 0);
}

fn replacement_destroys_the_link(seed_c: [u8; 32]) {
    let mut world = settled(world(Mode::Noise, seed_c));
    let events = world.events(B, C).len();
    // Les réponses de B se perdent : le remplacement reste en cours.
    world.cut.insert((B, C));
    let mark = world.crossed.len();
    restart_c(&mut world);
    world.run(2_000);
    assert!(!world.crossed_since(mark, C, B).is_empty());
    assert_eq!(world.events(B, C).len(), events);

    let horizon = recent(&world);
    admin_issues(&mut world, ADMIN, revocation(key(seed_c), horizon));
    turn_until_closed(&mut world);
    world.cut.clear();
    let mark = world.crossed.len();
    world.run(120_000);

    assert_eq!(world.ups(B, C), 1);
    assert_eq!(world.events(B, C).len(), events);
    assert_eq!(world.crossed_since(mark, B, C).len(), 0);
}

#[test]
fn a_revocation_during_a_session_replacement_by_a_greater_id_destroys_the_link() {
    replacement_destroys_the_link(seed_c(false));
}

#[test]
fn a_revocation_during_a_session_replacement_by_a_smaller_id_destroys_the_link() {
    replacement_destroys_the_link(seed_c(true));
}

#[test]
fn a_deferred_revocation_processed_by_a_tick_closes_the_link() {
    let seed_c = seed_c(false);
    let mut world = world(Mode::Psk, seed_c);
    let horizon = recent(&world);
    // Plus que le seau de B n'accorde à un même instant.
    for _ in 0..256 {
        world.inject(B, ADMIN, revocation(key(SEED_D), horizon), at(0));
    }
    world.inject(B, ADMIN, revocation(key(seed_c), horizon), at(0));
    assert!(!world.revoked(B, key(seed_c)), "pas mise de côté");
    assert!(world.has_link(B, C));

    world.now += 1_000;
    world.tick(B);

    assert!(world.revoked(B, key(seed_c)));
    assert!(!world.has_link(B, C), "pas fermé après le Tick");
}
