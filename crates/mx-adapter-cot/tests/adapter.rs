//! Les règles de réception, sans nœud : le test joue `poll_write` puis `publish`.

use std::cell::{Cell, OnceCell};
use std::num::NonZeroUsize;
use std::rc::Rc;

use mx_adapter_cot::{
    ConnectionId, CotAdapter, CotInput, CotLimits, CotObservation, CotType, EntityArea, Latitude,
    Longitude, QueueFull, Refusals, Uid,
};
use mx_core::{EntityName, Hlc, OpId, Priority, UnixMillis, VerifiedOp};
use mx_ports::{Adapter, EntityUpdate, Inserted, LocalWrite, Store, StoreError, SyncKey};
use mx_store_mem::MemStore;
use proptest::prelude::*;

const NOW: u64 = 1_700_000_000_000;
const MINUTES_10: u64 = 600_000;

type Clock = Box<dyn Fn() -> UnixMillis>;

struct Host {
    adapter: CotAdapter<Clock>,
    input: CotInput,
    now: Rc<Cell<u64>>,
}

fn area() -> EntityArea {
    EntityArea::new("t1", "c42").expect("espace")
}

fn limits(tracked_uids: usize, queued: usize) -> CotLimits {
    let mut limits = CotLimits::default();
    limits.tracked_uids = NonZeroUsize::new(tracked_uids).expect("borne");
    limits.queued = NonZeroUsize::new(queued).expect("borne");
    limits
}

fn host_with(limits: CotLimits) -> Host {
    let now = Rc::new(Cell::new(NOW));
    let read = Rc::clone(&now);
    let clock: Clock = Box::new(move || UnixMillis(read.get()));
    let adapter = CotAdapter::new(area(), clock, limits, &MemStore::new()).expect("adaptateur");
    let input = adapter.input();
    Host {
        adapter,
        input,
        now,
    }
}

fn host() -> Host {
    host_with(CotLimits::default())
}

/// Événement de `uid` à `time`, qui expire bien après.
fn event(uid: &str, time: u64) -> CotObservation {
    CotObservation {
        uid: Uid::new(uid).expect("UID"),
        connection: ConnectionId::new("tak").expect("connexion"),
        cot_type: CotType::new("a-f-G-U-C").expect("type"),
        time: UnixMillis(time),
        stale: UnixMillis(u64::MAX),
        lat: Latitude::from_e7(0).expect("latitude"),
        lon: Longitude::from_e7(0).expect("longitude"),
        hae: None,
        ce: None,
        le: None,
    }
}

fn name(uid: &str) -> EntityName {
    area().entity(&Uid::new(uid).expect("UID")).expect("nom")
}

fn update(entity: EntityName, value: Vec<u8>) -> EntityUpdate {
    EntityUpdate {
        entity,
        hlc: Hlc::from_raw(1),
        value,
    }
}

impl Host {
    /// Offre `observation` et rend l'écriture qu'elle donne, sans la publier.
    fn write(&mut self, observation: CotObservation) -> Option<LocalWrite> {
        self.input.offer(observation).expect("file");
        self.adapter.poll_write()
    }

    /// Comme le nœud quand le moteur accepte : écrit puis publie. Vrai si écrit.
    fn accept(&mut self, observation: CotObservation) -> bool {
        match self.write(observation) {
            Some(write) => {
                self.adapter.publish(update(write.entity, write.payload));
                true
            }
            None => false,
        }
    }

    fn publish(&mut self, entity: EntityName, observation: &CotObservation) {
        let value = observation.encode().expect("contenu");
        self.adapter.publish(update(entity, value));
    }

    fn refusals(&self) -> Refusals {
        self.input.refusals()
    }
}

#[test]
fn an_accepted_event_is_a_routine_write_of_its_content_under_its_name() {
    let mut host = host();
    let observation = event("a", NOW);
    let write = host.write(observation.clone()).expect("écriture");
    assert_eq!(write.entity, name("a"));
    assert_eq!(write.priority, Priority::Routine);
    assert_eq!(CotObservation::decode(&write.payload), Ok(observation));
    assert_eq!(host.adapter.poll_write(), None);
    assert_eq!(host.refusals(), Refusals::default());
}

fn typed(cot_type: &str, uid: &str, time: u64) -> CotObservation {
    let mut observation = event(uid, time);
    observation.cot_type = CotType::new(cot_type).expect("type");
    observation
}

#[test]
fn a_tak_service_message_is_discarded_and_counted() {
    let mut host = host();
    for cot_type in ["t-x-takp-v", "t-x-c-t-r", "t-x-"] {
        assert_eq!(host.write(typed(cot_type, "a", NOW)), None, "{cot_type}");
    }
    let mut expected = Refusals::default();
    expected.service = 3;
    assert_eq!(host.refusals(), expected);
    assert!(host.accept(event("a", NOW)));
}

#[test]
fn a_type_close_to_a_service_message_is_accepted() {
    let mut host = host();
    for (uid, cot_type) in [("a", "t-x"), ("b", "t-xa"), ("c", "a-f-G"), ("d", "a-t-x-")] {
        assert!(host.accept(typed(cot_type, uid, NOW)), "{cot_type}");
    }
    assert_eq!(host.refusals(), Refusals::default());
}

#[test]
fn a_service_message_moves_no_reference_and_takes_no_uid_place() {
    let mut host = host_with(limits(1, 8));
    assert!(!host.accept(typed("t-x-c-t", "ping", NOW)));
    assert!(host.accept(event("a", NOW)));
    assert!(!host.accept(typed("t-x-d-d", "a", NOW + 10)));
    assert!(host.accept(event("a", NOW + 1)));
    assert_eq!(host.refusals().service, 2);
    assert_eq!(host.refusals().too_many_uids, 0);
}

#[test]
fn a_service_observation_already_present_is_a_reference_like_any_other() {
    let mut host = host();
    host.publish(name("a"), &typed("t-x-c-t", "a", NOW));
    assert!(!host.accept(event("a", NOW)));
    assert!(host.accept(event("a", NOW + 1)));
}

#[test]
fn an_event_whose_stale_is_now_or_past_is_refused() {
    let mut host = host();
    for (stale, accepted) in [(0, false), (NOW - 1, false), (NOW, false), (NOW + 1, true)] {
        let mut observation = event("a", NOW);
        observation.stale = UnixMillis(stale);
        assert_eq!(host.write(observation).is_some(), accepted, "{stale}");
    }
    assert_eq!(host.refusals().expired, 3);
}

#[test]
fn a_time_more_than_ten_minutes_ahead_is_refused() {
    let mut host = host();
    assert!(host.write(event("a", NOW + MINUTES_10)).is_some());
    assert_eq!(host.write(event("a", NOW + MINUTES_10 + 1)), None);
    assert_eq!(host.write(event("a", u64::MAX)), None);
    assert_eq!(host.refusals().future, 2);
}

#[test]
fn the_ten_minutes_saturate_at_the_end_of_time() {
    let mut host = host();
    host.now.set(u64::MAX - 1);
    assert!(host.write(event("a", u64::MAX)).is_some());
}

#[test]
fn only_a_later_time_replaces_the_reference_and_uids_do_not_interfere() {
    let mut host = host();
    assert!(host.accept(event("a", NOW)));
    assert!(!host.accept(event("a", NOW - 1)));
    assert!(!host.accept(event("a", NOW)));
    assert!(host.accept(event("b", NOW - 1)));
    assert!(host.accept(event("a", NOW + 1)));
    assert!(!host.accept(event("a", NOW + 1)));
    assert_eq!(host.refusals().not_newer, 3);
}

proptest! {
    #[test]
    fn the_accepted_times_of_a_uid_are_its_strict_records(
        times in proptest::collection::vec(0..8_u64, 0..40),
    ) {
        let mut host = host();
        let mut last = None;
        for time in times {
            let expected = last.is_none_or(|last| time > last);
            prop_assert_eq!(host.accept(event("a", time)), expected);
            if expected {
                last = Some(time);
            }
        }
    }
}

#[test]
fn a_write_that_is_never_published_does_not_move_the_reference() {
    let mut host = host();
    assert!(host.write(event("a", NOW)).is_some());
    assert!(host.write(event("a", NOW)).is_some());
}

#[test]
fn the_reference_follows_the_present_observation_even_when_its_time_is_older() {
    let mut host = host();
    assert!(host.accept(event("a", NOW)));
    host.publish(name("a"), &event("a", NOW - 10));
    assert!(!host.accept(event("a", NOW - 10)));
    assert!(host.accept(event("a", NOW - 9)));
}

#[test]
fn an_unreadable_publication_keeps_the_last_readable_reference() {
    let mut host = host();
    assert!(host.accept(event("a", NOW)));
    host.adapter.publish(update(name("a"), vec![0xff]));
    assert!(!host.accept(event("a", NOW)));
    assert_eq!(host.refusals().not_newer, 1);
}

#[test]
fn a_publication_outside_the_area_is_ignored() {
    let mut host = host_with(limits(1, 8));
    let elsewhere: EntityName = "/t1/c43/obs/cot/x".parse().expect("nom");
    host.publish(elsewhere, &event("b", NOW));
    let other_type: EntityName = "/t1/c42/obs/track/x".parse().expect("nom");
    host.publish(other_type, &event("b", NOW));
    assert!(host.accept(event("a", NOW)));
}

/// Contenus à l'UID `intrus`, publiés sous le nom de `a` : passé, expiré, en avance de 10 minutes
/// et à la fin des temps.
fn intruders() -> [CotObservation; 4] {
    [
        event("intrus", NOW - 1),
        expiring("intrus", NOW - 1, NOW),
        event("intrus", NOW + MINUTES_10),
        event("intrus", u64::MAX),
    ]
}

#[test]
fn a_content_whose_uid_does_not_give_the_name_is_ignored() {
    for intruder in intruders() {
        let mut host = host();
        host.publish(name("a"), &intruder);
        assert!(host.accept(event("a", NOW)), "{intruder:?}");
        assert_eq!(host.refusals().other_uid, 1);
        assert_eq!(host.refusals().not_newer, 0);
    }
}

#[test]
fn an_ignored_content_leaves_the_reference_as_it_was() {
    for intruder in intruders() {
        let mut host = host();
        assert!(host.accept(event("a", NOW)));
        host.publish(name("a"), &intruder);
        assert!(!host.accept(event("a", NOW - 1)), "{intruder:?}");
        assert!(!host.accept(event("a", NOW)), "{intruder:?}");
        assert_eq!(host.refusals().not_newer, 2);
        assert!(host.accept(event("a", NOW + 1)), "{intruder:?}");
    }
}

#[test]
fn every_ignored_content_is_counted() {
    let mut host = host();
    host.publish(name("a"), &event("intrus", NOW));
    host.publish(name("a"), &event("intrus", NOW));
    host.publish(name("b"), &event("autre", NOW));
    assert_eq!(host.refusals().other_uid, 3);
}

#[test]
fn an_ignored_content_takes_no_uid_place() {
    let mut host = host_with(limits(1, 8));
    host.publish(name("b"), &event("intrus", NOW));
    assert!(host.accept(event("a", NOW)));
    assert_eq!(host.refusals().too_many_uids, 0);
}

#[test]
fn an_ignored_content_frees_no_uid_place() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    host.publish(name("b"), &event("intrus", NOW));
    assert!(!host.accept(event("a", NOW)));
    assert_eq!(host.refusals().not_newer, 1);
}

#[test]
fn a_reference_more_than_ten_minutes_ahead_does_not_block_its_uid() {
    for (ahead, blocks) in [
        (NOW + MINUTES_10, true),
        (NOW + MINUTES_10 + 1, false),
        (u64::MAX, false),
    ] {
        let mut host = host();
        host.publish(name("a"), &event("a", ahead));
        assert_eq!(host.accept(event("a", NOW)), !blocks, "{ahead}");
        assert_eq!(host.refusals().not_newer, u64::from(blocks));
    }
}

#[test]
fn a_far_reference_is_judged_again_at_each_event() {
    let mut host = host();
    let ahead = NOW + MINUTES_10 + 1;
    host.publish(name("a"), &event("a", ahead));
    assert!(host.write(event("a", NOW)).is_some());
    host.now.set(NOW + 1);
    assert_eq!(host.write(event("a", NOW)), None);
    assert_eq!(host.refusals().not_newer, 1);
}

#[test]
fn the_normal_event_after_a_far_reference_becomes_the_reference() {
    let mut host = host_with(limits(1, 8));
    host.publish(name("a"), &event("a", u64::MAX));
    assert!(host.accept(event("a", NOW)));
    assert!(!host.accept(event("a", NOW)));
    assert!(host.accept(event("a", NOW + 1)));
}

#[test]
fn at_the_uid_limit_a_new_uid_is_refused_and_a_known_one_accepted() {
    let mut host = host_with(limits(2, 8));
    assert!(host.accept(event("a", NOW)));
    assert!(host.accept(event("b", NOW)));
    assert!(!host.accept(event("c", NOW)));
    assert!(host.accept(event("a", NOW + 1)));
    assert!(host.accept(event("b", NOW + 1)));
    assert_eq!(host.refusals().too_many_uids, 1);
}

#[test]
fn a_neighbor_does_not_add_a_uid_past_the_limit() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(event("a", NOW)));
    host.publish(name("b"), &event("b", NOW));
    assert_eq!(host.refusals().too_many_uids, 0);
    assert!(!host.accept(event("b", NOW + 1)));
    assert!(host.accept(event("a", NOW + 1)));
    assert_eq!(host.refusals().too_many_uids, 1);
}

fn expiring(uid: &str, time: u64, stale: u64) -> CotObservation {
    let mut observation = event(uid, time);
    observation.stale = UnixMillis(stale);
    observation
}

#[test]
fn at_the_uid_limit_a_reference_gives_its_place_once_its_stale_is_reached() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    assert!(!host.accept(event("b", NOW)));
    assert_eq!(host.refusals().too_many_uids, 1);
    host.now.set(NOW + 1);
    assert!(host.accept(event("b", NOW)));
    assert_eq!(host.refusals().too_many_uids, 1);
}

#[test]
fn under_the_uid_limit_an_expired_reference_still_orders_its_uid() {
    let mut host = host_with(limits(2, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    assert!(!host.accept(event("a", NOW - 1)));
    assert_eq!(host.refusals().not_newer, 1);
    assert!(host.accept(event("b", NOW)));
    assert!(!host.accept(event("a", NOW - 1)));
    assert_eq!(host.refusals().not_newer, 2);
}

#[test]
fn a_uid_whose_place_was_taken_accepts_an_older_unexpired_event() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    assert!(host.accept(expiring("b", NOW, NOW + 2)));
    host.now.set(NOW + 2);
    assert!(host.accept(event("a", NOW - 1)));
}

#[test]
fn a_write_that_is_never_published_frees_no_place() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    assert!(host.write(event("b", NOW)).is_some());
    assert!(!host.accept(event("a", NOW)));
    assert_eq!(host.refusals().not_newer, 1);
}

#[test]
fn only_one_place_is_taken_from_the_oldest_stale() {
    // Chaque hôte a sa propre graine de `HashMap` : le choix ne doit pas en dépendre.
    for _ in 0..16 {
        let mut host = host_with(limits(3, 8));
        assert!(host.accept(expiring("a", NOW, NOW + 2)));
        assert!(host.accept(expiring("b", NOW, NOW + 3)));
        assert!(host.accept(expiring("c", NOW, NOW + 1)));
        host.now.set(NOW + 10);
        assert!(host.accept(event("d", NOW)));
        assert!(!host.accept(event("a", NOW - 1)));
        assert!(!host.accept(event("b", NOW - 1)));
        assert!(host.write(event("c", NOW - 1)).is_some());
    }
}

#[test]
fn of_two_equal_stales_the_place_of_the_first_name_is_taken() {
    let mut uids = ["a", "b"];
    uids.sort_by_key(|uid| name(uid));
    let [first, second] = uids;
    for _ in 0..16 {
        let mut host = host_with(limits(2, 8));
        assert!(host.accept(expiring(first, NOW, NOW + 1)));
        assert!(host.accept(expiring(second, NOW, NOW + 1)));
        host.now.set(NOW + 1);
        assert!(host.accept(event("d", NOW)));
        assert!(!host.accept(event(second, NOW - 1)));
        assert!(host.write(event(first, NOW - 1)).is_some());
    }
}

#[test]
fn a_neighbor_uid_takes_the_place_of_an_expired_reference() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    host.publish(name("b"), &event("b", NOW));
    assert!(!host.accept(event("b", NOW)));
    assert_eq!(host.refusals().not_newer, 1);
    assert!(!host.accept(event("a", NOW + 1)));
    assert_eq!(host.refusals().too_many_uids, 1);
}

#[test]
fn an_expired_neighbor_observation_takes_no_place() {
    let mut host = host_with(limits(1, 8));
    assert!(host.accept(expiring("a", NOW, NOW + 1)));
    host.now.set(NOW + 1);
    host.publish(name("b"), &expiring("b", NOW, NOW + 1));
    assert!(!host.accept(event("a", NOW)));
    assert_eq!(host.refusals().not_newer, 1);
}

#[test]
fn a_full_queue_refuses_and_counts_without_blocking() {
    let mut host = host_with(limits(8, 2));
    assert_eq!(host.input.offer(event("a", NOW)), Ok(()));
    assert_eq!(host.input.offer(event("b", NOW)), Ok(()));
    assert_eq!(host.input.offer(event("c", NOW)), Err(QueueFull));
    assert_eq!(host.input.offer(event("d", NOW)), Err(QueueFull));
    assert_eq!(host.refusals().queue_full, 2);
    assert_eq!(host.adapter.poll_write().expect("a").entity, name("a"));
    assert_eq!(host.input.offer(event("c", NOW)), Ok(()));
    assert_eq!(host.adapter.poll_write().expect("b").entity, name("b"));
    assert_eq!(host.adapter.poll_write().expect("c").entity, name("c"));
    assert_eq!(host.adapter.poll_write(), None);
}

#[test]
fn poll_write_skips_the_refused_events_up_to_the_next_accepted_one() {
    let mut host = host();
    let mut expired = event("a", NOW);
    expired.stale = UnixMillis(NOW);
    host.input.offer(expired).expect("file");
    host.input.offer(event("b", u64::MAX)).expect("file");
    host.input.offer(event("c", NOW)).expect("file");
    assert_eq!(host.adapter.poll_write().expect("c").entity, name("c"));
    assert_eq!(host.refusals().expired, 1);
    assert_eq!(host.refusals().future, 1);
}

#[test]
fn the_default_limits_are_1024_uids_and_256_queued_observations() {
    let mut host = host();
    for index in 0..256 {
        assert_eq!(host.input.offer(event(&format!("q{index}"), NOW)), Ok(()));
    }
    assert_eq!(host.input.offer(event("q256", NOW)), Err(QueueFull));
    // Rien n'est publié : la file se vide sans occuper de place parmi les UID.
    let drained = std::iter::from_fn(|| host.adapter.poll_write()).take(257);
    assert_eq!(drained.count(), 256);
    for index in 0..1024 {
        assert!(host.accept(event(&format!("u{index}"), NOW)), "{index}");
    }
    assert!(!host.accept(event("u1024", NOW)));
}

/// Journal dont toute lecture échoue.
struct Broken;

impl Store for Broken {
    fn commit(&mut self) -> Result<(), StoreError> {
        Err(StoreError::Corrupted)
    }

    fn remove_obs(&mut self, _entity: &EntityName) -> Result<(), StoreError> {
        Err(StoreError::Corrupted)
    }

    fn insert(&mut self, _op: VerifiedOp) -> Result<Inserted, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn get(&self, _id: &OpId) -> Result<Option<VerifiedOp>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn heads(&self, _entity: &EntityName) -> Result<Vec<OpId>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn latest_obs(&self, _entity: &EntityName) -> Result<Option<VerifiedOp>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn missing_parents(&self) -> Result<Vec<OpId>, StoreError> {
        Err(StoreError::Corrupted)
    }
    fn sync_keys(
        &self,
        _after: Option<&SyncKey>,
        _limit: usize,
    ) -> Result<Vec<SyncKey>, StoreError> {
        Err(StoreError::Corrupted)
    }
}

#[test]
fn an_unreadable_journal_refuses_the_construction() {
    let built = CotAdapter::new(area(), || UnixMillis(NOW), CotLimits::default(), &Broken);
    assert_eq!(built.err(), Some(StoreError::Corrupted));
}

#[test]
fn a_poll_judges_only_what_was_queued_when_it_began() {
    let expired = || {
        let mut event = event("a", NOW);
        event.stale = UnixMillis(NOW);
        event
    };
    // L'horloge, appelée hors du verrou, tient lieu d'hôte qui offre pendant l'appel.
    let feeder: Rc<OnceCell<CotInput>> = Rc::default();
    let offers = Rc::new(Cell::new(0));
    let (input, made) = (Rc::clone(&feeder), Rc::clone(&offers));
    let clock: Clock = Box::new(move || {
        if let Some(input) = input.get() {
            made.set(made.get() + 1);
            assert!(made.get() <= 100, "poll_write ne rend pas la main");
            input.offer(expired()).expect("file");
        }
        UnixMillis(NOW)
    });
    let mut adapter =
        CotAdapter::new(area(), clock, CotLimits::default(), &MemStore::new()).expect("adaptateur");
    let input = adapter.input();
    for _ in 0..3 {
        input.offer(expired()).expect("file");
    }
    feeder.set(input.clone()).expect("une fois");
    // Trois jugées, et les trois arrivées pendant l'appel attendent le suivant.
    assert_eq!(adapter.poll_write(), None);
    assert_eq!((input.refusals().expired, offers.get()), (3, 3));
    assert_eq!(adapter.poll_write(), None);
    assert_eq!((input.refusals().expired, offers.get()), (6, 6));
}
