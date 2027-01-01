use mx_core::{DataClass, EntityName, Hlc, OpId, OpMeta, Priority, PublicKey};
use mx_ports::{Frame, Outgoing, Scheduler};
use mx_sched::{
    frame_wire_len, LinkScheduler, RoutineReserve, TYPE_COMPOSITE, TYPE_CUSTODY_ACK, TYPE_ENVELOPE,
    TYPE_NAME_HINT, TYPE_PARENTS_REQUEST, TYPE_SYNC,
};
use proptest::prelude::*;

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

/// Comme [`operation`], avec un identifiant tiré de l'entité : deux opérations de même marque
/// restent deux opérations.
fn filler(priority: Priority, entity_text: &str, marker: u8, body_len: usize) -> Outgoing {
    let mut item = operation(priority, entity_text, marker, body_len);
    if let Outgoing::Operation { meta, .. } = &mut item {
        for (byte, text) in meta.id.0.iter_mut().zip(entity_text.bytes()) {
            *byte = text;
        }
    }
    item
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
fn frame_wire_len_covers_simple_composite_and_the_item_limit() {
    assert_eq!(frame_wire_len(0, 0), None);
    assert_eq!(frame_wire_len(1, 10), Some(11));
    assert_eq!(frame_wire_len(2, 20), Some(27));
    assert_eq!(frame_wire_len(8, 8), Some(33));
    assert_eq!(frame_wire_len(9, 9), None);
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
fn an_oversized_item_is_dropped_and_counted() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/a",
        1,
        250,
    ));
    assert!(sched.next_frame(200).is_none());
    assert_eq!(sched.oversized_dropped(), 1);
    assert!(sched.next_frame(400).is_none());
}

#[test]
fn a_zero_budget_neither_emits_nor_drops() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/a",
        1,
        250,
    ));
    assert!(sched.next_frame(0).is_none());
    assert_eq!(sched.oversized_dropped(), 0);
    let frame = sched.next_frame(400).expect("la trame tient dans 400 o");
    assert_eq!(bodies(&frame), vec![1]);
}

#[test]
fn routine_reserve_keeps_a_five_percent_share_under_high_priority_saturation() {
    let mut sched = scheduler(5);
    for id in 0..3_000_u32 {
        let byte = u8::try_from(id % 200).expect("petit");
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/a{id}"),
            240,
            160,
        ));
        sched.enqueue(filler(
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
        sched.enqueue(filler(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            id,
            160,
        ));
    }
    for id in 0..100_u8 {
        sched.enqueue(filler(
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
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/a{id}"),
            240,
            160,
        ));
        sched.enqueue(filler(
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
    assert_eq!(bodies(&first), vec![3, 4, 2]);

    sched.enqueue(obs(Priority::Flash, "/t1/c42/obs/track/a", 5, 10));
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/a", 6, 10));
    sched.enqueue(obs(Priority::Flash, "/t1/c42/obs/track/a", 7, 10));
    let second = sched.next_frame(1_000).expect("une trame");
    assert_eq!(bodies(&second), vec![7]);
    assert!(sched.next_frame(1_000).is_none());
}

#[test]
fn coalesced_obs_keeps_its_queue_position_and_is_not_starved_by_routine_state() {
    let mut sched = scheduler(5);
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/pos", 1, 90));
    for id in 10..20_u8 {
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/s{id}"),
            id,
            90,
        ));
    }
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/pos", 2, 90));

    let first = sched.next_frame(150).expect("première trame");
    assert_eq!(
        bodies(&first),
        vec![2],
        "l'obs coalescée doit conserver sa position en tête et ne pas subir de famine"
    );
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

fn first_marker(frame: &Frame) -> u8 {
    items(frame)[0].1[0]
}

#[test]
fn outgoing_elements_other_than_operations_keep_their_wire_type_and_priority() {
    let mut sched = scheduler(5);
    sched.enqueue(Outgoing::ParentRequest {
        priority: Priority::Routine,
        bytes: vec![1; 3],
    });
    sched.enqueue(Outgoing::CustodyAck {
        priority: Priority::Immediate,
        bytes: vec![2; 4],
    });
    sched.enqueue(Outgoing::NameHint {
        priority: Priority::Flash,
        bytes: vec![3; 5],
    });
    sched.enqueue(Outgoing::Sync {
        priority: Priority::Immediate,
        bytes: vec![4; 6],
    });
    let frame = sched.next_frame(1_000).expect("une trame");
    assert_eq!(
        items(&frame),
        vec![
            (TYPE_NAME_HINT, vec![3; 5]),
            (TYPE_CUSTODY_ACK, vec![2; 4]),
            (TYPE_SYNC, vec![4; 6]),
            (TYPE_PARENTS_REQUEST, vec![1; 3]),
        ]
    );
}

#[test]
fn outgoing_sync_uses_frame_type_06_and_respects_priority_and_budget() {
    assert_eq!(TYPE_SYNC, 0x06);

    // Trame simple : étiquette 0x06 suivie du corps.
    let mut single = scheduler(5);
    single.enqueue(Outgoing::Sync {
        priority: Priority::Flash,
        bytes: vec![0xaa, 0xbb, 0xcc],
    });
    let frame = single.next_frame(200).expect("trame sync seule");
    assert_eq!(frame.bytes, vec![TYPE_SYNC, 0xaa, 0xbb, 0xcc]);

    // Priorité stricte dans le budget : Sync Flash passe avant Operation Immediate et Sync Routine.
    let mut sched = scheduler(5);
    sched.enqueue(Outgoing::Sync {
        priority: Priority::Routine,
        bytes: vec![0x01; 20],
    });
    sched.enqueue(operation(
        Priority::Immediate,
        "/t1/c42/state/track/i",
        0x02,
        20,
    ));
    sched.enqueue(Outgoing::Sync {
        priority: Priority::Flash,
        bytes: vec![0x03; 20],
    });
    // Budget suffisant pour 2 éléments composites (1 + 2*(3 + 20) = 47) mais pas 3 (70).
    let first = sched.next_frame(50).expect("première trame");
    assert!(first.bytes.len() <= 50);
    assert_eq!(
        items(&first),
        vec![(TYPE_SYNC, vec![0x03; 20]), (TYPE_ENVELOPE, vec![0x02; 20]),]
    );
    let second = sched.next_frame(50).expect("seconde trame");
    assert_eq!(items(&second), vec![(TYPE_SYNC, vec![0x01; 20])]);
    assert!(sched.next_frame(50).is_none());

    // Dépassement de budget : Sync trop grand écarté et compté sans bloquer la suite.
    let mut overflow = scheduler(5);
    overflow.enqueue(Outgoing::Sync {
        priority: Priority::Flash,
        bytes: vec![0xff; 200],
    });
    overflow.enqueue(Outgoing::Sync {
        priority: Priority::Routine,
        bytes: vec![0x42; 10],
    });
    assert!(overflow.next_frame(0).is_none());
    assert_eq!(overflow.oversized_dropped(), 0);
    let kept = overflow.next_frame(200).expect("élément suivant");
    assert_eq!(items(&kept), vec![(TYPE_SYNC, vec![0x42; 10])]);
    assert_eq!(overflow.oversized_dropped(), 1);
}

#[test]
fn coalescence_does_not_apply_to_state_operations_of_the_same_entity() {
    let mut sched = scheduler(5);
    sched.enqueue(operation(Priority::Routine, "/t1/c42/state/track/x", 1, 10));
    sched.enqueue(operation(Priority::Routine, "/t1/c42/state/track/x", 2, 10));
    let frame = sched.next_frame(1_000).expect("une trame");
    assert_eq!(bodies(&frame), vec![1, 2]);
}

#[test]
fn a_new_obs_removes_the_queued_one_from_any_priority() {
    let mut sched = scheduler(5);
    sched.enqueue(obs(Priority::Immediate, "/t1/c42/obs/track/imm", 1, 10));
    sched.enqueue(obs(Priority::Routine, "/t1/c42/obs/track/imm", 2, 10));
    let frame = sched.next_frame(1_000).expect("une trame");
    assert_eq!(bodies(&frame), vec![2]);
    assert!(sched.next_frame(1_000).is_none());
}

#[test]
fn a_composite_frame_carries_at_most_eight_items() {
    let mut sched = scheduler(5);
    for marker in 0..10_u8 {
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/{marker}"),
            marker,
            1,
        ));
    }
    let first = sched.next_frame(200).expect("première trame");
    assert_eq!(bodies(&first), vec![0, 1, 2, 3, 4, 5, 6, 7]);
    let second = sched.next_frame(200).expect("seconde trame");
    assert_eq!(bodies(&second), vec![8, 9]);
    assert!(sched.next_frame(200).is_none());
}

#[test]
fn oversized_bodies_are_never_packed_into_a_composite() {
    for order in [false, true] {
        let mut sched = scheduler(5);
        let huge = Outgoing::Operation {
            meta: OpMeta {
                id: OpId([7; 32]),
                class: DataClass::State,
                entity: entity("/t1/c42/state/track/h"),
                priority: Priority::Routine,
                hlc: Hlc::default(),
                author: PublicKey([0; 32]),
                encoded_len: 65_536,
            },
            bytes: vec![7; 65_536],
        };
        let small = operation(Priority::Routine, "/t1/c42/state/track/s", 8, 1);
        if order {
            sched.enqueue(huge);
            sched.enqueue(small);
        } else {
            sched.enqueue(small);
            sched.enqueue(huge);
        }
        let mut markers = Vec::new();
        let mut frames = 0_usize;
        while let Some(frame) = sched.next_frame(100_000) {
            assert!(frame.bytes.len() <= 100_000);
            frames += 1;
            markers.extend(bodies(&frame));
        }
        assert_eq!(frames, 2);
        if order {
            assert_eq!(markers, vec![7, 8]);
        } else {
            assert_eq!(markers, vec![8, 7]);
        }
    }
}

#[test]
fn a_frame_of_exactly_the_budget_is_emitted_and_one_byte_more_is_not() {
    let mut exact = scheduler(5);
    exact.enqueue(operation(Priority::Routine, "/t1/c42/state/track/e", 1, 99));
    let frame = exact.next_frame(100).expect("tient exactement");
    assert_eq!(frame.bytes.len(), 100);

    let mut too_big = scheduler(5);
    too_big.enqueue(operation(
        Priority::Routine,
        "/t1/c42/state/track/t",
        1,
        100,
    ));
    assert!(too_big.next_frame(100).is_none());
}

#[test]
fn routine_reserve_applies_under_immediate_saturation_too() {
    let mut sched = scheduler(25);
    for id in 0..1_500_u32 {
        let byte = u8::try_from(id % 100).expect("petit");
        sched.enqueue(filler(
            Priority::Immediate,
            &format!("/t1/c42/state/track/i{id}"),
            240,
            160,
        ));
        sched.enqueue(filler(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            byte,
            160,
        ));
    }
    let mut routine_frames = 0_usize;
    for _ in 0..400 {
        let frame = sched.next_frame(200).expect("saturation continue");
        if first_marker(&frame) != 240 {
            routine_frames += 1;
        }
    }
    assert!(routine_frames * 100 >= 400 * 25);
    assert!(routine_frames * 100 <= 400 * 35);
}

#[test]
fn routine_reserve_debt_resets_when_the_high_priority_queue_drains() {
    let mut sched = scheduler(25);
    sched.enqueue(filler(Priority::Flash, "/t1/c42/state/track/f0", 240, 160));
    sched.enqueue(filler(Priority::Routine, "/t1/c42/state/track/r0", 1, 160));
    assert_eq!(first_marker(&sched.next_frame(200).expect("trame 1")), 240);
    assert_eq!(first_marker(&sched.next_frame(200).expect("trame 2")), 1);
    for id in 0..10_u8 {
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/f{id}"),
            240,
            160,
        ));
    }
    for id in 0..5_u8 {
        sched.enqueue(filler(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            50 + id,
            160,
        ));
    }
    let markers: Vec<u8> = (0..4)
        .map(|_| first_marker(&sched.next_frame(200).expect("trame suivante")))
        .collect();
    assert_eq!(markers, vec![240, 50, 240, 240]);
}

#[test]
fn routine_reserve_debt_resets_when_the_routine_queue_drains() {
    let mut sched = scheduler(25);
    for id in 0..10_u8 {
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/f{id}"),
            240,
            160,
        ));
    }
    sched.enqueue(filler(Priority::Routine, "/t1/c42/state/track/r0", 1, 160));
    let markers: Vec<u8> = (0..3)
        .map(|_| first_marker(&sched.next_frame(200).expect("trame")))
        .collect();
    assert_eq!(markers, vec![240, 1, 240]);
    sched.enqueue(filler(Priority::Routine, "/t1/c42/state/track/r1", 50, 160));
    let after: Vec<u8> = (0..2)
        .map(|_| first_marker(&sched.next_frame(200).expect("trame")))
        .collect();
    assert_eq!(after, vec![240, 50]);
}

#[test]
fn a_flash_waits_at_most_one_routine_frame_whatever_the_routine_queue() {
    for percent in [5_u8, 25, 50] {
        let mut sched = scheduler(percent);
        for id in 0..2_000_u32 {
            let marker = u8::try_from(id % 200).expect("petit");
            sched.enqueue(operation(
                Priority::Routine,
                &format!("/t1/c42/state/track/r{id}"),
                marker,
                1,
            ));
        }
        sched.enqueue(operation(
            Priority::Flash,
            "/t1/c42/state/track/f0",
            240,
            199,
        ));
        let first = sched.next_frame(200).expect("première trame");
        assert_eq!(bodies(&first)[0], 240);

        sched.enqueue(operation(
            Priority::Flash,
            "/t1/c42/state/track/f1",
            200,
            20,
        ));
        let mut routine_frames = 0_usize;
        let mut flash_seen = false;
        for _ in 0..20 {
            let frame = sched.next_frame(200).expect("trame");
            let markers = bodies(&frame);
            if let Some(position) = markers.iter().position(|marker| *marker == 200) {
                assert_eq!(position, 0, "la Flash ouvre sa trame");
                flash_seen = true;
                break;
            }
            assert!(
                markers.iter().all(|marker| *marker < 200),
                "trame Routine attendue"
            );
            routine_frames += 1;
        }
        assert!(
            flash_seen,
            "réserve {percent} : la Flash n'est jamais partie"
        );
        assert!(
            routine_frames <= 1,
            "réserve {percent} : {routine_frames} trames Routine avant la Flash"
        );
    }
}

#[test]
fn with_zero_reserve_a_flash_is_in_the_next_frame_whatever_the_routine_queue() {
    let mut sched = scheduler(0);
    for id in 0..2_000_u32 {
        let marker = u8::try_from(id % 200).expect("petit");
        sched.enqueue(operation(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            marker,
            1,
        ));
    }
    for _ in 0..5 {
        let _ = sched.next_frame(200).expect("saturation Routine");
    }
    sched.enqueue(operation(Priority::Flash, "/t1/c42/state/track/f", 200, 20));
    let frame = sched.next_frame(200).expect("trame suivante");
    let markers = bodies(&frame);
    assert_eq!(markers[0], 200, "la Flash ouvre la prochaine trame");
}

#[test]
fn routine_reserve_share_holds_on_actual_wire_bytes_with_composite_frames() {
    for percent in [5_u8, 25, 50] {
        let mut sched = scheduler(percent);
        for id in 0..16_000_u32 {
            sched.enqueue(filler(
                Priority::Flash,
                &format!("/t1/c42/state/track/h{id}"),
                240,
                1,
            ));
        }
        for id in 0..600_u32 {
            sched.enqueue(filler(
                Priority::Routine,
                &format!("/t1/c42/state/track/r{id}"),
                1,
                160,
            ));
        }
        let mut routine_bytes = 0_usize;
        let mut total_bytes = 0_usize;
        for _ in 0..2_000 {
            let frame = sched.next_frame(200).expect("saturation continue");
            assert!(frame.bytes.len() <= 200);
            total_bytes += frame.bytes.len();
            if bodies(&frame)[0] != 240 {
                routine_bytes += frame.bytes.len();
            }
        }
        assert!(
            routine_bytes * 100 >= total_bytes * usize::from(percent),
            "réserve {percent} : {routine_bytes} o Routine sur {total_bytes} o"
        );
    }
}

#[test]
fn an_oversized_head_does_not_block_the_following_items() {
    for (huge_priority, small_priority) in [
        (Priority::Routine, Priority::Routine),
        (Priority::Flash, Priority::Routine),
    ] {
        let mut sched = scheduler(5);
        sched.enqueue(operation(huge_priority, "/t1/c42/state/track/huge", 1, 250));
        sched.enqueue(operation(
            small_priority,
            "/t1/c42/state/track/small",
            2,
            10,
        ));
        let frame = sched.next_frame(200).expect("l'élément suivant part");
        assert_eq!(bodies(&frame), vec![2]);
        assert_eq!(sched.oversized_dropped(), 1);
        assert!(sched.next_frame(200).is_none());
    }
}

#[test]
fn single_routine_frames_are_accounted_with_their_actual_wire_bytes() {
    let mut sched = scheduler(25);
    for id in 0..20_u32 {
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/f{id}"),
            240,
            147,
        ));
        sched.enqueue(filler(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            1,
            97,
        ));
    }
    let markers: Vec<Vec<u8>> = (0..4)
        .map(|_| bodies(&sched.next_frame(200).expect("trame")))
        .collect();
    assert_eq!(markers, vec![vec![240], vec![1], vec![240], vec![1]]);
}

#[test]
fn composite_frames_are_accounted_with_their_actual_wire_bytes() {
    let mut sched = scheduler(5);
    for id in 0..400_u32 {
        sched.enqueue(filler(
            Priority::Flash,
            &format!("/t1/c42/state/track/f{id}"),
            240,
            15,
        ));
        sched.enqueue(filler(
            Priority::Routine,
            &format!("/t1/c42/state/track/r{id}"),
            1,
            1,
        ));
    }
    let markers: Vec<Vec<u8>> = (0..4)
        .map(|_| bodies(&sched.next_frame(200).expect("trame")))
        .collect();
    assert_eq!(
        markers,
        vec![vec![240; 8], vec![1; 8], vec![240; 8], vec![240; 8],]
    );
}

#[test]
fn a_frame_owed_to_routine_counts_as_urgent_until_it_leaves() {
    let mut scheduler = scheduler(5);
    scheduler.enqueue(operation(Priority::Routine, "/t1/c42/obs/track/r", 1, 150));
    scheduler.enqueue(operation(Priority::Flash, "/t1/c42/obs/track/f", 2, 150));
    assert!(scheduler.next_frame(200).is_some(), "la `Flash`");
    assert!(
        scheduler.next_frame_claimed(),
        "la trame suivante est due à la `Routine`"
    );
    assert!(scheduler.next_frame(200).is_some(), "la `Routine`");
    assert!(!scheduler.next_frame_claimed());

    // Un tour reste dû à la `Routine`, mais le budget l'écarte : la file vide ne réclame rien.
    scheduler.enqueue(operation(Priority::Routine, "/t1/c42/obs/track/s", 3, 150));
    scheduler.enqueue(operation(Priority::Flash, "/t1/c42/obs/track/g", 4, 150));
    assert!(scheduler.next_frame(200).is_some(), "la `Flash`");
    assert!(scheduler.next_frame_claimed());
    assert_eq!(scheduler.next_frame(100), None);
    assert!(!scheduler.next_frame_claimed(), "file vide");
}

#[test]
fn only_waiting_flash_or_immediate_counts_as_urgent() {
    for (priority, urgent) in [
        (Priority::Flash, true),
        (Priority::Immediate, true),
        (Priority::Routine, false),
    ] {
        let mut scheduler = scheduler(0);
        assert!(!scheduler.next_frame_claimed(), "file vide");
        scheduler.enqueue(operation(priority, "/t1/c42/obs/track/a", 1, 40));
        assert_eq!(scheduler.next_frame_claimed(), urgent, "{priority:?}");
        scheduler.next_frame(1_200).expect("une trame");
        assert!(!scheduler.next_frame_claimed(), "sortie");
    }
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

    #[test]
    fn sync_items_preserve_priority_order_and_budget_in_mixed_queues(
        specs in prop::collection::vec((0_u8..3, any::<bool>(), 1_usize..60), 0..24),
        budget in 80_usize..=220,
    ) {
        let mut sched = scheduler(5);
        let mut expected = Vec::new();
        for (index, (choice, is_sync, len)) in specs.iter().enumerate() {
            let priority = match choice {
                0 => Priority::Routine,
                1 => Priority::Immediate,
                _ => Priority::Flash,
            };
            let marker = u8::try_from(index).expect("moins de 24");
            if *is_sync {
                sched.enqueue(Outgoing::Sync {
                    priority,
                    bytes: vec![marker; *len],
                });
                expected.push((priority, TYPE_SYNC));
            } else {
                sched.enqueue(operation(
                    priority,
                    &format!("/t1/c42/state/track/{index}"),
                    marker,
                    *len,
                ));
                expected.push((priority, TYPE_ENVELOPE));
            }
        }
        let mut emitted = Vec::new();
        while let Some(frame) = sched.next_frame(budget) {
            prop_assert!(frame.bytes.len() <= budget);
            let mut previous = Priority::Flash;
            for (tag, body) in items(&frame) {
                let marker = usize::from(body[0]);
                let (priority, expected_tag) = expected[marker];
                prop_assert_eq!(tag, expected_tag);
                prop_assert!(priority <= previous);
                previous = priority;
                emitted.push(marker);
            }
        }
        emitted.sort_unstable();
        prop_assert_eq!(emitted, (0..specs.len()).collect::<Vec<_>>());
    }
}

#[test]
fn an_operation_already_queued_is_not_queued_again_and_keeps_the_latest_bytes() {
    let mut queue = scheduler(0);
    let first = operation(Priority::Routine, "/t1/c42/state/track/a", 7, 8);
    let mut again = operation(Priority::Routine, "/t1/c42/state/track/a", 7, 8);
    if let Outgoing::Operation { bytes, .. } = &mut again {
        bytes[0] = 99;
    }
    queue.enqueue(first);
    queue.enqueue(operation(Priority::Routine, "/t1/c42/state/track/b", 8, 8));
    queue.enqueue(again);

    let frame = queue.next_frame(200).expect("trame");

    assert_eq!(bodies(&frame), vec![99, 8], "à sa place, une seule fois");
    assert!(queue.next_frame(200).is_none());
}

#[test]
fn an_operation_queued_again_at_a_higher_priority_is_raised_and_never_lowered() {
    let mut queue = scheduler(0);
    for (priority, id) in [(Priority::Routine, 1), (Priority::Routine, 2)] {
        queue.enqueue(operation(priority, "/t1/c42/state/track/a", id, 8));
    }
    queue.enqueue(operation(Priority::Flash, "/t1/c42/state/track/a", 2, 8));
    queue.enqueue(operation(Priority::Routine, "/t1/c42/state/track/a", 2, 8));

    let frame = queue.next_frame(200).expect("trame");

    assert_eq!(bodies(&frame), vec![2, 1]);
    assert!(queue.next_frame(200).is_none());
}

fn request(priority: Priority, byte: u8) -> Outgoing {
    Outgoing::ParentRequest {
        priority,
        bytes: vec![byte; 8],
    }
}

fn sync(priority: Priority, byte: u8) -> Outgoing {
    Outgoing::Sync {
        priority,
        bytes: vec![byte; 8],
    }
}

fn hint(priority: Priority, byte: u8) -> Outgoing {
    Outgoing::NameHint {
        priority,
        bytes: vec![byte; 8],
    }
}

/// Tout ce que la file rend, dans l'ordre : le type et le premier octet de chaque élément.
fn drain(sched: &mut LinkScheduler) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    for _ in 0..64 {
        let Some(frame) = sched.next_frame(200) else {
            break;
        };
        out.extend(items(&frame).into_iter().map(|(tag, body)| (tag, body[0])));
    }
    out
}

#[test]
fn an_identical_reply_or_request_already_queued_is_not_queued_again() {
    for make in [request, sync, hint] {
        let mut queue = scheduler(0);
        for byte in [1, 2, 1, 2, 1] {
            queue.enqueue(make(Priority::Routine, byte));
        }

        let sent: Vec<u8> = drain(&mut queue).into_iter().map(|(_, b)| b).collect();

        assert_eq!(sent, vec![1, 2]);
    }
}

#[test]
fn the_same_bytes_in_another_kind_of_item_are_another_item() {
    let mut queue = scheduler(0);
    queue.enqueue(request(Priority::Routine, 1));
    queue.enqueue(sync(Priority::Routine, 1));
    queue.enqueue(hint(Priority::Routine, 1));

    assert_eq!(
        drain(&mut queue),
        vec![
            (TYPE_PARENTS_REQUEST, 1),
            (TYPE_SYNC, 1),
            (TYPE_NAME_HINT, 1)
        ]
    );
}

#[test]
fn an_identical_item_of_an_alert_raises_the_queued_one_and_is_never_lost_or_lowered() {
    for make in [request, sync, hint] {
        let mut queue = scheduler(0);
        for id in 0..20_u8 {
            queue.enqueue(filler(
                Priority::Routine,
                &format!("/t1/c42/state/track/r{id}"),
                100,
                150,
            ));
        }
        queue.enqueue(make(Priority::Routine, 7));
        queue.enqueue(make(Priority::Flash, 7));
        queue.enqueue(make(Priority::Routine, 7));

        let sent = drain(&mut queue);

        assert_eq!(sent.first().map(|&(_, b)| b), Some(7), "devant les Routine");
        assert_eq!(sent.iter().filter(|&&(_, b)| b == 7).count(), 1);
        assert_eq!(sent.len(), 21);
    }
}
