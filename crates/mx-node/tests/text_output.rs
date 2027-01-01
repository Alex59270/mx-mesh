//! La file des lignes à écrire, sans nœud.

use std::collections::{BTreeMap, BTreeSet};

use matrix::mx_core::{EntityName, Hlc, Priority, PublicKey};
use mx_node::text::{Data, Origin, OutputQueue, Refusal, Reply, MAX_PENDING_BYTES};
use proptest::prelude::*;

const AUTHOR: PublicKey = PublicKey([7; 32]);

fn name(text: &str) -> EntityName {
    text.parse().expect("nom")
}

fn data(entity: &str, priority: Option<Priority>, content: &[u8]) -> Data {
    Data {
        entity: name(entity),
        hlc: Hlc::from_raw(1),
        origin: priority.map(|priority| Origin {
            priority,
            author: AUTHOR,
        }),
        replay: false,
        content: content.to_vec(),
    }
}

fn written(id: &str) -> Reply {
    Reply::Refused {
        id: id.parse().expect("id"),
        reason: Refusal::Access,
        message: String::new(),
    }
}

/// Au plus `most` lignes : une file qui ne se vide pas fait échouer au lieu de boucler.
fn drain(queue: &mut OutputQueue, most: usize) -> Vec<Reply> {
    let mut lines = Vec::new();
    while let Some(line) = queue.next_line() {
        assert!(lines.len() < most, "plus de {most} lignes");
        lines.push(line);
    }
    lines
}

fn content(queue: &mut OutputQueue) -> Vec<String> {
    drain(queue, 100)
        .into_iter()
        .map(|line| match line {
            Reply::Data(data) => format!(
                "{}={}",
                data.entity.as_str(),
                String::from_utf8_lossy(&data.content)
            ),
            Reply::Retracted { entity } => format!("-{}", entity.as_str()),
            Reply::Blocked { entity, .. } => format!("!{}", entity.as_str()),
            Reply::Lost { count } => format!("lost {count}"),
            Reply::Refused { id, .. } => format!("reply {}", id.as_str()),
            other => panic!("{other:?}"),
        })
        .collect()
}

const OBS: &str = "/t1/c1/obs/pos/a";
const OTHER: &str = "/t1/c1/obs/pos/b";
const STATE: &str = "/t1/c1/state/mode/a";

#[test]
fn replies_come_first_in_their_order() {
    let mut queue = OutputQueue::with_capacity(MAX_PENDING_BYTES);
    queue.publish(data(OBS, None, b"1"));
    queue.answer(written("x"));
    queue.answer(written("y"));
    assert_eq!(queue.replies_waiting(), 2);
    assert_eq!(
        content(&mut queue),
        ["reply x", "reply y", "/t1/c1/obs/pos/a=1"]
    );
    assert_eq!(queue.replies_waiting(), 0);
}

#[test]
fn a_new_value_replaces_the_old_one_in_its_place_and_nothing_is_lost() {
    let mut queue = OutputQueue::with_capacity(MAX_PENDING_BYTES);
    queue.publish(data(OBS, None, b"1"));
    queue.publish(data(STATE, None, b"s"));
    let two = queue.pending_bytes();
    queue.publish(data(OBS, None, b"2"));
    assert_eq!(queue.pending_bytes(), two);
    assert_eq!(
        content(&mut queue),
        ["/t1/c1/obs/pos/a=2", "/t1/c1/state/mode/a=s"]
    );
    assert_eq!(queue.pending_bytes(), 0);
}

#[test]
fn a_retraction_replaces_the_value_and_a_blocked_line_does_not() {
    let mut queue = OutputQueue::with_capacity(MAX_PENDING_BYTES);
    queue.publish(data(OBS, None, b"1"));
    queue.publish(data(STATE, None, b"s"));
    queue.retract(name(OBS));
    queue.block(name(STATE), AUTHOR);
    assert_eq!(
        content(&mut queue),
        [
            "-/t1/c1/obs/pos/a",
            "/t1/c1/state/mode/a=s",
            "!/t1/c1/state/mode/a"
        ]
    );
}

/// Octets que compte une entrée de 1 000 octets de contenu.
fn one_entry() -> usize {
    let mut queue = OutputQueue::with_capacity(MAX_PENDING_BYTES);
    queue.publish(data(OBS, None, &[b'a'; 1000]));
    queue.pending_bytes()
}

#[test]
fn an_entry_costs_a_fixed_part_three_copies_of_its_name_and_its_content() {
    assert_eq!(OBS.len(), 16);
    assert_eq!(one_entry(), 640 + 3 * 16 + 1000);
}

#[test]
fn an_entry_that_just_fits_is_kept() {
    let mut queue = OutputQueue::with_capacity(one_entry());
    queue.publish(data(OBS, None, &[b'a'; 1000]));
    assert_eq!(queue.pending_bytes(), one_entry());
}

#[test]
fn a_pending_value_holds_no_more_memory_than_its_content() {
    let mut queue = OutputQueue::default();
    let mut content = Vec::with_capacity(4_096);
    content.push(1);
    queue.publish(data(OBS, None, &[]));
    queue.publish(Data {
        content,
        ..data(OBS, None, &[])
    });
    let Some(Reply::Data(data)) = queue.next_line() else {
        panic!("valeur attendue");
    };
    assert!(data.content.capacity() < 4_096);
}

#[test]
fn the_default_bound_is_16_mebibytes() {
    const MEBIBYTE: usize = 1 << 20;
    let mut queue = OutputQueue::default();
    for n in 0..15 {
        queue.publish(data(
            &format!("/t1/c1/obs/pos/{n}"),
            None,
            &vec![0; MEBIBYTE],
        ));
    }
    assert!(queue.pending_bytes() > 15 * MEBIBYTE);
    queue.publish(data("/t1/c1/obs/pos/last", None, &vec![0; MEBIBYTE]));
    assert_eq!(queue.next_line(), Some(Reply::Lost { count: 1 }));
    assert_eq!(MAX_PENDING_BYTES, 16 * MEBIBYTE);
}

#[test]
fn routine_observations_make_room_first_oldest_first_then_the_rest() {
    let three = 3 * one_entry() + 200;
    let big = [b'a'; 1000];
    let names = |queue: &mut OutputQueue| -> Vec<String> {
        content(queue)
            .into_iter()
            .map(|line| line.split('=').next().unwrap_or_default().to_owned())
            .collect()
    };
    let mut queue = OutputQueue::with_capacity(three);
    queue.publish(data("/t1/c1/state/mode/x", None, &big));
    queue.publish(data("/t1/c1/obs/pos/f", Some(Priority::Flash), &big));
    queue.publish(data("/t1/c1/obs/pos/r", Some(Priority::Routine), &big));
    queue.publish(data("/t1/c1/obs/pos/i", Some(Priority::Immediate), &big));
    queue.publish(data("/t1/c1/obs/pos/u", None, &big));
    assert!(queue.pending_bytes() <= three);
    assert_eq!(
        names(&mut queue),
        [
            "lost 2",
            "/t1/c1/state/mode/x",
            "/t1/c1/obs/pos/f",
            "/t1/c1/obs/pos/u"
        ]
    );

    for entity in ["/t1/c1/state/mode/x", "/t1/c1/state/mode/y"] {
        queue.publish(data(entity, None, &big));
    }
    queue.publish(data("/t1/c1/obs/pos/f", Some(Priority::Flash), &big));
    queue.publish(data("/t1/c1/state/mode/z", None, &big));
    assert_eq!(
        names(&mut queue),
        [
            "lost 1",
            "/t1/c1/state/mode/y",
            "/t1/c1/obs/pos/f",
            "/t1/c1/state/mode/z"
        ]
    );
}

#[test]
fn a_replaced_value_takes_the_rank_of_its_new_priority() {
    let big = [b'a'; 1000];
    let mut queue = OutputQueue::with_capacity(2 * one_entry() + 100);
    queue.publish(data(OBS, Some(Priority::Routine), &big));
    queue.publish(data(OTHER, Some(Priority::Routine), &big));
    queue.publish(data(OBS, Some(Priority::Flash), &big));
    queue.publish(data(STATE, None, &big));
    let lines = drain(&mut queue, 3);
    assert_eq!(lines[0], Reply::Lost { count: 1 });
    assert!(matches!(&lines[1], Reply::Data(data) if data.entity == name(OBS)));
}

#[test]
fn a_value_larger_than_the_bound_is_counted_lost() {
    let mut queue = OutputQueue::with_capacity(100);
    queue.publish(data(OBS, None, &[0; 1000]));
    assert_eq!(queue.pending_bytes(), 0);
    assert_eq!(content(&mut queue), ["lost 1"]);
    assert_eq!(content(&mut queue), Vec::<String>::new());
}

#[derive(Debug, Clone)]
enum Step {
    Publish(u8, Option<Priority>, usize),
    Answer,
    Read,
}

fn step() -> impl Strategy<Value = Step> {
    let priority = prop_oneof![
        Just(None),
        Just(Some(Priority::Flash)),
        Just(Some(Priority::Routine))
    ];
    prop_oneof![
        6 => (0..12u8, priority, 0..600usize).prop_map(|(n, p, l)| Step::Publish(n, p, l)),
        1 => Just(Step::Answer),
        2 => Just(Step::Read),
    ]
}

proptest! {
    #[test]
    fn the_bound_holds_and_every_latest_value_is_written_or_counted_lost(
        capacity in 0..4_000usize,
        steps in proptest::collection::vec(step(), 0..120),
    ) {
        let mut queue = OutputQueue::with_capacity(capacity);
        // Dernière valeur publiée de chaque nom, et celles qui ont été écrites.
        let mut latest = BTreeMap::new();
        let mut read = BTreeSet::new();
        let (mut asked, mut answered, mut lost) = (0, 0, 0);
        let mut see = |line: Reply, answered: &mut usize, lost: &mut u64,
                       latest: &BTreeMap<EntityName, Vec<u8>>| -> Result<(), TestCaseError> {
            match line {
                Reply::Data(data) => {
                    prop_assert_eq!(Some(&data.content), latest.get(&data.entity));
                    read.insert((data.entity, data.content));
                }
                Reply::Refused { id, .. } => {
                    prop_assert_eq!(id.as_str(), answered.to_string());
                    *answered += 1;
                }
                Reply::Lost { count } => *lost += count,
                other => prop_assert!(false, "{:?}", other),
            }
            Ok(())
        };
        for (at, step) in steps.iter().enumerate() {
            match step {
                Step::Publish(n, priority, length) => {
                    let entity = format!("/t1/c1/obs/pos/{n}");
                    let mut content = at.to_string().into_bytes();
                    content.resize(content.len() + length, b'.');
                    latest.insert(name(&entity), content.clone());
                    queue.publish(data(&entity, *priority, &content));
                }
                Step::Answer => {
                    queue.answer(written(&asked.to_string()));
                    asked += 1;
                }
                Step::Read => {
                    if let Some(line) = queue.next_line() {
                        see(line, &mut answered, &mut lost, &latest)?;
                    }
                }
            }
            prop_assert!(queue.pending_bytes() <= capacity);
        }
        for line in drain(&mut queue, 300) {
            see(line, &mut answered, &mut lost, &latest)?;
        }
        prop_assert_eq!(answered, asked);
        prop_assert_eq!(queue.pending_bytes(), 0);
        let missing = latest.into_iter().filter(|value| !read.contains(value)).count();
        prop_assert!(missing as u64 <= lost, "{} manquantes, {} perdues", missing, lost);
    }
}
