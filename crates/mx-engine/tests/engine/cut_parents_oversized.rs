//! Une entité dont les listes dépassent la borne : gardée jusqu'à la fin de l'événement, une seule à
//! la fois.

use std::cell::Cell;
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_core::Priority;
use mx_core::{NodeId, OpId};
use mx_crypto::name_short_id;
use mx_engine::{
    encode_name_hint_frame, encode_parents_request_frame, EngineConfig, EngineError, Event, LinkId,
    NameHint, Output, ParentsRequest,
};
use mx_ports::{AllowAll, LocalWrite, Store};
use mx_store_mem::MemStore;

use crate::cut_parents::{
    drain, inserted, key, revoke_at, TestEngine, BASE, CAPTURED as REVOKED, HONEST, NODE_SEED,
};
use crate::cut_parents_retained::{at, deliver, ENTITIES};
use crate::support::{
    name, open_link, registry_enrolling, revocation_op, set, signer, state_at, stored_ops,
    verified, CountingStore, FlakyStore, ADMIN_SEED,
};

const FROM: LinkId = LinkId(7);

fn registry() -> mx_registry::Registry {
    registry_enrolling(&[key(NODE_SEED), key(HONEST), key(REVOKED)])
}

/// Un nœud qui ne retient qu'une entité : seize identifiants.
fn one_place<S: Store>(store: S, registry: mx_registry::Registry) -> TestEngine<S> {
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    mx_engine::Engine::with_access(
        store,
        signer(NODE_SEED),
        registry,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    )
}

fn put<S: Store>(
    engine: &mut TestEngine<S>,
    entity: &str,
    seed: [u8; 32],
    offset: u64,
    on: Vec<OpId>,
) -> OpId {
    let value = offset.to_be_bytes().to_vec();
    let op = state_at(seed, entity, BASE + offset, on, value);
    inserted(&deliver(engine, &op, seed, at(offset)))
}

/// Sur `entity`, `cut` écritures de la clé révoquée empilées sur une valide, et dix-sept écritures
/// honnêtes concurrentes sur la même : plus d'identifiants que la borne d'une place. Rend la
/// dernière de la pile et les dix-sept.
fn oversized<S: Store>(
    engine: &mut TestEngine<S>,
    entity: &str,
    first: u64,
    cut: u64,
) -> (OpId, Vec<OpId>) {
    let valid = put(engine, entity, HONEST, first, Vec::new());
    let top = (0..cut).fold(valid, |on, rank| {
        put(engine, entity, REVOKED, 100 + first + rank, vec![on])
    });
    let honest = (0..17u8)
        .map(|rank| {
            // Deux auteurs : chacun est borné à seize têtes.
            let seed = [HONEST, NODE_SEED][usize::from(rank % 2 == 0)];
            put(
                engine,
                entity,
                seed,
                200 + first + u64::from(rank),
                vec![valid],
            )
        })
        .collect();
    (top, honest)
}

/// Une demande de parents pour `ids`, servie dans un seul événement.
fn ask<S: Store>(
    engine: &mut TestEngine<S>,
    ids: &[OpId],
    step: u64,
) -> Result<Output, EngineError> {
    let prefixes = ids.iter().map(|id| id.prefix()).collect();
    let request = ParentsRequest::new(prefixes, Vec::new()).expect("demande");
    engine.handle(Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame: encode_parents_request_frame(&request, 200).expect("tient"),
        now: at(step),
    })
}

/// Deux entités trop grosses ; rend le nœud, son compteur et leurs écritures.
fn two_oversized() -> (
    TestEngine<CountingStore>,
    Rc<crate::support::Reads>,
    [Vec<OpId>; 2],
) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    // Recalcul étalé : sans `Tick`, chaque envoi doit relire l'historique.
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(1);
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine = mx_engine::Engine::with_access(
        store,
        signer(NODE_SEED),
        registry(),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, FROM);
    let (_, first) = oversized(&mut engine, ENTITIES[0], 10, 1);
    let (_, second) = oversized(&mut engine, ENTITIES[1], 30, 1);
    revoke_at(&mut engine, REVOKED, BASE + 50, 2_000);
    reads.reset();
    (engine, reads, [first, second])
}

/// Une écriture de `first`, une de `second` puis une de `first`, dans l'ordre où la demande les
/// sert : celui de leurs préfixes.
fn alternating(first: &[OpId], second: &[OpId]) -> [OpId; 3] {
    let mut all: Vec<(OpId, bool)> = first.iter().map(|id| (*id, true)).collect();
    all.extend(second.iter().map(|id| (*id, false)));
    all.sort_by_key(|(id, _)| id.prefix());
    let mut found: Vec<OpId> = Vec::new();
    for (id, in_first) in all {
        if found.len() < 3 && in_first != (found.len() == 1) {
            found.push(id);
        }
    }
    found.try_into().expect("les deux entités alternent")
}

#[test]
fn one_reading_serves_several_sends_of_one_event() {
    let (mut engine, reads, [first, _]) = two_oversized();

    ask(&mut engine, &first[..3], 500).expect("demande");

    assert_eq!(reads.totals().2, 1);
}

#[test]
fn only_the_last_oversized_entity_is_kept() {
    let (mut engine, reads, [first, second]) = two_oversized();

    ask(&mut engine, &alternating(&first, &second), 500).expect("demande");

    assert_eq!(reads.totals().2, 3);
}

#[test]
fn an_oversized_entity_is_forgotten_at_the_end_of_the_event() {
    let (mut engine, reads, [first, _]) = two_oversized();
    ask(&mut engine, &first[..1], 500).expect("demande");
    reads.reset();

    ask(&mut engine, &first[1..2], 501).expect("demande");

    assert_eq!(reads.totals().2, 1);
}

/// La demande échoue après `served` lectures ; le journal refuse ensuite de parcourir ses
/// écritures.
fn after_an_event_that_fails(served: usize) -> bool {
    let store = FlakyStore::new(Rc::new(Cell::new(false)));
    let gets_left = Rc::clone(&store.gets_left);
    let fail_scan = Rc::clone(&store.fail_scan);
    let mut engine = one_place(store, registry());
    open_link(&mut engine, FROM);
    let (_, honest) = oversized(&mut engine, ENTITIES[0], 10, 1);
    revoke_at(&mut engine, REVOKED, BASE + 50, 2_000);

    gets_left.set(served);
    let failed = ask(&mut engine, &honest[..3], 500).is_err();
    gets_left.set(usize::MAX);
    fail_scan.set(true);

    // Une écriture locale n'aboutit que si l'entité est encore gardée.
    let write = engine.handle(Event::LocalWrite {
        write: LocalWrite {
            entity: name(ENTITIES[0]),
            priority: Priority::Routine,
            payload: set(b"y"),
        },
        now: at(501),
    });
    assert!(write.is_err(), "{served} lectures : encore gardée");
    failed
}

#[test]
fn an_oversized_entity_is_forgotten_when_its_event_fails() {
    let failed: Vec<bool> = (0..160).map(after_an_event_that_fails).collect();

    assert_eq!(failed.first(), Some(&true));
    assert_eq!(failed.last(), Some(&false));
}

#[test]
fn a_registry_change_forgets_an_oversized_entity() {
    let mut engine = one_place(MemStore::new(), registry());
    let (top, _) = oversized(&mut engine, ENTITIES[0], 10, 13);
    let above = put(&mut engine, ENTITIES[0], HONEST, 900, vec![top]);
    let mut store = MemStore::new();
    for op in stored_ops(engine.store()) {
        store.insert(op).expect("insertion");
    }
    // Sous cet horizon, huit écritures sont retirées : rien n'est bloqué.
    let held = revocation_op(&key(REVOKED), BASE + 115, 2_000, Vec::new());
    let mut known = registry();
    known
        .admit(&verified(&held, ADMIN_SEED))
        .expect("révocation valide");
    let mut engine = one_place(store, known);

    // Le démarrage lit l'entité, puis le même événement abaisse l'horizon.
    let lower = revocation_op(&key(REVOKED), BASE + 50, 3_000, Vec::new());
    let output = deliver(&mut engine, &lower, ADMIN_SEED, at(1_000));

    let blocked: Vec<OpId> = output
        .actions
        .iter()
        .filter_map(|action| match action {
            mx_engine::Action::WriteBlocked { op, .. } => Some(*op),
            _ => None,
        })
        .collect();
    assert_eq!(blocked, vec![above]);
}

const SMALL: [&str; 2] = ["/t1/c42/state/track/7f3a", "/t1/c42/state/track/9b00"];
/// Entre les deux petites dans l'ordre des noms, qui est celui des avis.
const BIG: &str = "/t1/c42/state/track/8a00";

/// Un nœud à trois places, quarante-huit identifiants : deux petites entités et une dont une chaîne
/// bloquée dépasse seule la borne. Rend une écriture à demander pour chacune, deux pour la grosse,
/// et les lectures de la révocation.
fn two_small_and_one_big() -> (
    TestEngine<CountingStore>,
    Rc<crate::support::Reads>,
    [OpId; 2],
    [OpId; 2],
    usize,
) {
    let store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut config = EngineConfig::default();
    config.state_cache_capacity = NonZeroUsize::new(3);
    let mut engine = mx_engine::Engine::with_access(
        store,
        signer(NODE_SEED),
        registry(),
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    open_link(&mut engine, FROM);
    let small = [(SMALL[0], 10), (SMALL[1], 30)].map(|(entity, first)| {
        let valid = put(&mut engine, entity, HONEST, first, Vec::new());
        put(&mut engine, entity, REVOKED, 100 + first, vec![valid]);
        valid
    });
    let valid = put(&mut engine, BIG, HONEST, 50, Vec::new());
    let top = (0..13).fold(valid, |on, rank| {
        put(&mut engine, BIG, REVOKED, 150 + rank, vec![on])
    });
    (0..50).fold(top, |on, rank| {
        put(&mut engine, BIG, HONEST, 300 + rank, vec![on])
    });
    let other = put(&mut engine, BIG, HONEST, 400, vec![valid]);
    reads.reset();
    revoke_at(&mut engine, REVOKED, BASE + 50, 2_000);
    let at_revocation = reads.totals().2;
    (engine, reads, small, [valid, other], at_revocation)
}

fn reads_of(
    engine: &mut TestEngine<CountingStore>,
    reads: &crate::support::Reads,
    ids: &[OpId],
    step: u64,
) -> usize {
    reads.reset();
    ask(engine, ids, step).expect("demande");
    reads.totals().2
}

#[test]
fn an_oversized_entity_takes_the_place_of_every_other_one() {
    let (mut engine, reads, small, big, _) = two_small_and_one_big();
    // Les deux petites sont retenues.
    reads_of(&mut engine, &reads, &small[..1], 500);
    assert_eq!(reads_of(&mut engine, &reads, &small[..1], 501), 0);

    assert_eq!(reads_of(&mut engine, &reads, &big, 502), 1);

    assert_eq!(reads_of(&mut engine, &reads, &small[..1], 503), 1);
    assert_eq!(reads_of(&mut engine, &reads, &small[1..], 504), 1);
    assert_eq!(reads_of(&mut engine, &reads, &small, 505), 0);
}

#[test]
fn a_revocation_reads_for_its_notices_only_the_entity_it_may_block() {
    let (mut engine, reads, small, _, at_revocation) = two_small_and_one_big();

    // Trois recalculs de valeur, puis une lecture pour les avis, de la seule entité qui peut en
    // avoir une bloquée.
    assert_eq!(at_revocation, 4);
    // Les deux petites n'ont pas été lues pour les avis : rien n'est retenu d'elles.
    assert_eq!(reads_of(&mut engine, &reads, &small[..1], 500), 1);
    assert_eq!(reads_of(&mut engine, &reads, &small[1..], 501), 1);
}

#[test]
fn nothing_else_is_retained_while_a_big_entity_is_kept() {
    let (mut engine, reads, small, big, _) = two_small_and_one_big();
    // La demande sert dans l'ordre des préfixes : la grosse doit venir d'abord.
    let (big, small) = big
        .iter()
        .flat_map(|big| small.iter().map(move |small| (*big, *small)))
        .find(|(big, small)| big.prefix() < small.prefix())
        .expect("une grosse avant une petite");

    assert_eq!(reads_of(&mut engine, &reads, &[big, small], 500), 2);

    assert_eq!(reads_of(&mut engine, &reads, &[small], 501), 1);
}

/// Une demande de nom sur une entité dont les listes portent `ids` identifiants, sur un nœud de
/// `places` places : une écriture retirée et `ids` écritures concurrentes sur une valide. Le
/// journal est rempli avant le nœud, qui ne sert que deux listes pendant la réponse.
fn name_request_on_a_long_history(places: Option<usize>, ids: u64) {
    let mut store = CountingStore::default();
    let reads = Rc::clone(&store.reads);
    let mut add = |seed, offset: u64, on: Vec<OpId>| {
        let value = offset.to_be_bytes().to_vec();
        let op = verified(&state_at(seed, ENTITIES[0], BASE + offset, on, value), seed);
        let id = op.id();
        store.insert(op).expect("insertion");
        id
    };
    let valid = add(HONEST, 10, Vec::new());
    add(REVOKED, 100, vec![valid]);
    for rank in 0..ids {
        add(HONEST, 200 + rank, vec![valid]);
    }
    let mut known = registry();
    let revocation = revocation_op(&key(REVOKED), BASE + 50, 2_000, Vec::new());
    known
        .admit(&verified(&revocation, ADMIN_SEED))
        .expect("révocation valide");
    let mut config = EngineConfig::default();
    config.state_cache_capacity = places.and_then(NonZeroUsize::new);
    config.max_recalc_per_tick = NonZeroUsize::new(1);
    let mut engine = mx_engine::Engine::with_access(
        store,
        signer(NODE_SEED),
        known,
        config,
        mx_custody::StaticPolicy::unsecured(),
        AllowAll,
    );
    let first = engine.handle(Event::Tick { now: at(1) }).expect("tic");
    drain(&mut engine, first.actions, at(1));
    let link_up = Event::LinkUp {
        link: FROM,
        now: at(2),
    };
    let up = engine.handle(link_up).expect("lien");
    drain(&mut engine, up.actions, at(2));
    // Le nœud apprend le nom comme d'un voisin.
    let entity = name(ENTITIES[0]);
    let hint = NameHint::new(name_short_id(&entity), entity).expect("indice cohérent");
    let learnt = Event::FrameReceived {
        peer: NodeId([0; 32]),
        from: FROM,
        frame: encode_name_hint_frame(&hint, 200).expect("tient"),
        now: at(2),
    };
    let learnt = engine.handle(learnt).expect("nom appris");
    drain(&mut engine, learnt.actions, at(2));
    // Un horizon abaissé, et pas de `Tick` ensuite : le recalcul reste à faire, chaque envoi doit
    // relire l'historique.
    let lower = revocation_op(&key(REVOKED), BASE + 40, 3_000, Vec::new());
    deliver(&mut engine, &lower, ADMIN_SEED, at(2));
    let request =
        ParentsRequest::new(Vec::new(), vec![name_short_id(&name(ENTITIES[0]))]).expect("demande");
    let frame = encode_parents_request_frame(&request, 200).expect("tient");
    reads.reset();
    // La réponse liste les écritures, puis lit l'historique : une liste de plus échoue.
    reads.lists_left.set(Some(2));

    engine
        .handle(Event::FrameReceived {
            peer: NodeId([0; 32]),
            from: FROM,
            frame,
            now: at(3),
        })
        .expect("une seule lecture de l'historique");

    let (gets, _, lists) = reads.totals();
    let writes = usize::try_from(ids).expect("tient") + 2;
    assert_eq!(lists, 2);
    // Chaque écriture est lue une fois pour la réponse, deux fois au plus par l'historique.
    assert!(
        (writes..=3 * writes).contains(&gets),
        "{gets} lectures pour {writes} écritures"
    );
}

#[test]
fn a_name_request_on_a_history_of_129_writes_reads_it_once() {
    name_request_on_a_long_history(Some(8), 129);
}

#[test]
fn a_name_request_on_a_history_of_16400_writes_reads_it_once() {
    name_request_on_a_long_history(None, 16_400);
}
