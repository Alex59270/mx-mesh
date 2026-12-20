use mx_core::{DataClass, EntityName, Hlc, OpId, OpMeta, Priority, PublicKey};
use mx_ports::{Frame, Outgoing, Scheduler};
use mx_sched::{LinkScheduler, RoutineReserve};
use proptest::prelude::*;

const TYPE_ENVELOPE: u8 = 0x00;
const TYPE_COMPOSITE: u8 = 0x02;

fn entity(text: &str) -> EntityName {
    text.parse().expect("nom conforme")
}

fn operation(priority: Priority, entity_text: &str, id_byte: u8, body_len: usize) -> Outgoing {
    let bytes = vec![id_byte; body_len];
    let entity = entity(entity_text);
    Outgoing::Operation {
        meta: OpMeta {
            id: OpId([id_byte; 32]),
            class: entity.class(),
            entity,
            priority,
            hlc: Hlc::default(),
            author: PublicKey([0; 32]),
            encoded_len: bytes.len(),
        },
        bytes,
    }
}

fn obs(priority: Priority, entity_text: &str, id_byte: u8, body_len: usize) -> Outgoing {
    let item = operation(priority, entity_text, id_byte, body_len);
    match &item {
        Outgoing::Operation { meta, .. } => assert_eq!(meta.class, DataClass::Obs),
        _ => unreachable!(),
    }
    item
}

fn scheduler(percent: u8) -> LinkScheduler {
    LinkScheduler::new(RoutineReserve::new(percent).expect("réserve dans les bornes"))
}

fn items(frame: &Frame) -> Vec<(u8, Vec<u8>)> {
    let bytes = &frame.bytes;
    assert!(!bytes.is_empty(), "trame vide");
    if bytes[0] != TYPE_COMPOSITE {
        return vec![(bytes[0], bytes[1..].to_vec())];
    }
    let mut out = Vec::new();
    let mut at = 1;
    while at < bytes.len() {
        let tag = bytes[at];
        at += 1;
        assert!(at + 2 <= bytes.len(), "longueur tronquée");
        let len = usize::from(u16::from_be_bytes([bytes[at], bytes[at + 1]]));
        at += 2;
        assert!(at + len <= bytes.len(), "corps tronqué");
        out.push((tag, bytes[at..at + len].to_vec()));
        at += len;
    }
    out
}

fn bodies(frame: &Frame) -> Vec<u8> {
    items(frame)
        .into_iter()
        .map(|(tag, body)| {
            assert_eq!(tag, TYPE_ENVELOPE);
            body[0]
        })
        .collect()
}

#[test]
fn strict_priority_orders_flash_then_immediate_then_routine_and_keeps_fifo_within_a_priority() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(Priority::Routine, "/t1/c42/state/track/a", 1, 10));
    sched.enqueue(operation(
        Priority::Immediate,
        "/t1/c42/state/track/b",
        2,
        10,
    ));
    sched.enqueue(operation(Priority::Flash, "/t1/c42/state/track/c", 3, 10));
    sched.enqueue(operation(Priority::Routine, "/t1/c42/state/track/d", 4, 10));
    sched.enqueue(operation(Priority::Flash, "/t1/c42/state/track/e", 5, 10));

    let frame = sched.next_frame(1_000).expect("une trame");
    assert!(frame.bytes.len() <= 1_000);
    assert_eq!(bodies(&frame), vec![3, 5, 2, 1, 4]);
    assert!(sched.next_frame(1_000).is_none());
}

#[test]
fn next_frame_packs_a_composite_frame_up_to_the_byte_budget() {
    let mut sched = scheduler(5);
    for id in 0..10_u8 {
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/{id}"),
            id,
            90,
        ));
    }
    let mut frames = Vec::new();
    while let Some(frame) = sched.next_frame(200) {
        assert!(frame.bytes.len() <= 200);
        frames.push(frame);
    }
    assert!(frames.len() >= 2, "plusieurs trames attendues");
    let total_items: usize = frames.iter().map(|frame| items(frame).len()).sum();
    assert_eq!(total_items, 10);
    for (tag, body) in frames.iter().flat_map(items) {
        assert_eq!(tag, TYPE_ENVELOPE);
        assert_eq!(body.len(), 90);
    }
}

#[test]
fn an_item_larger_than_the_budget_waits_for_a_larger_budget() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/a",
        1,
        250,
    ));
    assert!(sched.next_frame(200).is_none());
    let frame = sched.next_frame(400).expect("la trame tient dans 400 o");
    assert!(frame.bytes.len() <= 400);
    assert_eq!(bodies(&frame), vec![1]);
    assert!(sched.next_frame(400).is_none());
}

#[test]
fn routine_reserve_keeps_a_five_percent_share_under_high_priority_saturation() {
    let mut sched = scheduler(5);
    for id in 0..3_000_u32 {
        let byte = u8::try_from(id % 200).expect("petit");
        sched.enqueue(operation(
            Priority::Flash,
            &format!("/t1/c42/state/track/a{id}"),
            240,
            160,
        ));
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/b{id}"),
            byte,
            160,
        ));
    }
    let mut routine_frames = 0_usize;
    let mut total_frames = 0_usize;
    while total_frames < 2_000 {
        let frame = sched.next_frame(200).expect("saturation continue");
        assert!(frame.bytes.len() <= 200);
        let tags = items(&frame);
        assert_eq!(tags.len(), 1);
        total_frames += 1;
        if tags[0].1[0] != 240 {
            routine_frames += 1;
        }
    }
    assert!(
        routine_frames * 100 >= total_frames * 5,
        "{routine_frames} trames Routine sur {total_frames}"
    );
    assert!(
        routine_frames * 100 <= total_frames * 10,
        "réserve trop généreuse : {routine_frames} trames Routine sur {total_frames}"
    );
}

#[test]
fn routine_reserve_can_be_set_to_zero_and_then_routine_waits_for_high_priority_to_drain() {
    let mut sched = scheduler(0);
    for id in 0..100_u8 {
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            id,
            160,
        ));
    }
    for id in 0..100_u8 {
        sched.enqueue(operation(
            Priority::Flash,
            &format!("/t1/c42/state/track/f{id}"),
            200,
            160,
        ));
    }
    for _ in 0..100 {
        let frame = sched.next_frame(200).expect("une trame");
        assert_eq!(items(&frame)[0].1[0], 200);
    }
    let frame = sched.next_frame(200).expect("ensuite Routine");
    assert_ne!(items(&frame)[0].1[0], 200);
}

#[test]
fn routine_reserve_of_twenty_five_percent_serves_routine_every_four_frames_at_least() {
    let mut sched = scheduler(25);
    for id in 0..2_000_u32 {
        let byte = u8::try_from(id % 100).expect("petit");
        sched.enqueue(operation(
            Priority::Flash,
            &format!("/t1/c42/state/track/a{id}"),
            240,
            160,
        ));
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/b{id}"),
            byte,
            160,
        ));
    }
    let mut routine_frames = 0_usize;
    let mut total_frames = 0_usize;
    while total_frames < 800 {
        let frame = sched.next_frame(200).expect("saturation continue");
        total_frames += 1;
        if items(&frame)[0].1[0] != 240 {
            routine_frames += 1;
        }
    }
    assert!(routine_frames * 100 >= total_frames * 25);
    assert!(routine_frames * 100 <= total_frames * 35);
}

#[test]
fn promote_raises_the_priority_of_a_queued_operation_only() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/parent",
        1,
        10,
    ));
    sched.enqueue(operation(
        Priority::Immediate,
        "/t1/c42/state/track/other",
        2,
        10,
    ));
    sched.promote(&OpId([1; 32]), Priority::Flash);
    sched.promote(&OpId([1; 32]), Priority::Routine);
    sched.promote(&OpId([99; 32]), Priority::Flash);

    let frame = sched.next_frame(400).expect("une trame");
    assert_eq!(bodies(&frame), vec![1, 2]);

    sched.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/late",
        3,
        10,
    ));
    sched.promote(&OpId([3; 32]), Priority::Flash);
    let frame = sched.next_frame(400).expect("une trame");
    assert_eq!(bodies(&frame), vec![3]);
}

#[test]
fn coalescence_replaces_a_queued_obs_of_the_same_entity_by_the_newest() {
    let mut sched = scheduler(5);
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/a", 1, 10));
    sched.enqueue(operation(Priority::Routine, "/t1/c42/state/track/a", 2, 10));
    sched.enqueue(obs(Priority::Flash, "/t1/c42/obs/track/b", 3, 10));
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/a", 4, 10));

    let first = sched.next_frame(1_000).expect("une trame");
    assert_eq!(bodies(&first), vec![3, 2, 4]);

    sched.enqueue(obs(Priority::Flash, "/t1/c42/obs/track/a", 5, 10));
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/a", 6, 10));
    sched.enqueue(obs(Priority::Flash, "/t1/c42/obs/track/a", 7, 10));
    let second = sched.next_frame(1_000).expect("une trame");
    assert_eq!(bodies(&second), vec![7]);
    assert!(sched.next_frame(1_000).is_none());
}

#[test]
fn a_flash_enqueued_under_routine_saturation_is_in_the_next_frame() {
    let mut sched = scheduler(5);
    for id in 0..20_u8 {
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            id,
            90,
        ));
    }
    for _ in 0..3 {
        let frame = sched.next_frame(200).expect("Routine saturante");
        assert!(frame.bytes.len() <= 200);
    }
    sched.enqueue(operation(
        Priority::Flash,
        "/t1/c42/state/track/alert",
        200,
        20,
    ));
    let frame = sched.next_frame(200).expect("trame suivante");
    let mut parsed = items(&frame);
    assert!(
        parsed
            .iter()
            .any(|(tag, body)| *tag == TYPE_ENVELOPE && body[0] == 200),
        "la Flash doit être dans la prochaine trame"
    );
    assert_eq!(parsed.remove(0).1[0], 200, "la Flash passe avant Routine");
}

#[test]
fn a_flash_alone_does_not_wait_for_the_frame_to_fill() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(
        Priority::Flash,
        "/t1/c42/state/track/alert",
        1,
        20,
    ));
    let frame = sched.next_frame(200).expect("la Flash part sans attendre");
    assert_eq!(frame.bytes.len(), 21);
    assert_eq!(bodies(&frame), vec![1]);
}

#[test]
fn routine_reserve_rejects_more_than_fifty_percent() {
    assert!(RoutineReserve::new(50).is_ok());
    assert!(RoutineReserve::new(51).is_err());
    assert_eq!(RoutineReserve::default().percent(), 5);
}

proptest! {
    #[test]
    fn every_frame_respects_the_budget_and_preserves_queued_items(
        specs in prop::collection::vec((0_u8..3, 1_usize..80), 0..25),
        budget in 100_usize..=220,
    ) {
        let mut sched = scheduler(5);
        let mut priorities = Vec::new();
        for (index, (choice, len)) in specs.iter().enumerate() {
            let priority = match choice {
                0 => Priority::Routine,
                1 => Priority::Immediate,
                _ => Priority::Flash,
            };
            let marker = u8::try_from(index).expect("moins de 25");
            sched.enqueue(operation(
                priority,
                &format!("/t1/c42/state/track/{index}"),
                marker,
                *len,
            ));
            priorities.push(priority);
        }
        let mut emitted = Vec::new();
        while let Some(frame) = sched.next_frame(budget) {
            prop_assert!(frame.bytes.len() <= budget);
            let mut previous = Priority::Flash;
            for (_, body) in items(&frame) {
                let marker = usize::from(body[0]);
                let priority = priorities[marker];
                prop_assert!(priority <= previous);
                previous = priority;
                emitted.push(marker);
            }
        }
        emitted.sort_unstable();
        prop_assert_eq!(emitted, (0..specs.len()).collect::<Vec<_>>());
    }
}
