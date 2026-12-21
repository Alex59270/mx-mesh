//! Préfixes d'entité, vus par l'API publique de `mx-core`.

use mx_core::{EntityName, EntityPrefix, EntityPrefixError, MAX_NAME_LEN, MAX_PREFIX_LEN};
use proptest::prelude::*;

fn prefix(text: &str) -> EntityPrefix {
    text.parse().expect(text)
}

fn refusal(text: &str) -> EntityPrefixError {
    text.parse::<EntityPrefix>().expect_err(text)
}

fn entity(text: &str) -> EntityName {
    text.parse().expect(text)
}

#[test]
fn accepts_the_prefixes_of_the_glossary() {
    for text in [
        "",
        "c42",
        "c42/state",
        "c42/state/track",
        "c42/state/track/7f3a",
        "obs",
        "c-4_2/obs/t-y_p/e-1_2",
    ] {
        let parsed = prefix(text);
        assert_eq!(parsed.as_str(), text);
        assert_eq!(parsed.is_empty(), text.is_empty());
        assert_eq!(text.parse::<EntityPrefix>(), Ok(parsed));
    }
}

#[test]
fn refuses_more_than_four_segments() {
    assert_eq!(
        refusal("c42/state/track/7f3a/extra"),
        EntityPrefixError::TooManySegments { count: 5 }
    );
    assert_eq!(
        refusal("c42/state/track/7f3a/x/y"),
        EntityPrefixError::TooManySegments { count: 6 }
    );
}

#[test]
fn bounds_the_prefix_length_against_max_name_len() {
    assert_eq!(MAX_NAME_LEN, 40);
    assert_eq!(MAX_PREFIX_LEN, MAX_NAME_LEN - 3);

    let at_limit = format!("{}/state/c/d", "a".repeat(27));
    assert_eq!(at_limit.len(), 37);
    let parsed = prefix(&at_limit);
    let full = format!("/t/{at_limit}");
    assert_eq!(full.len(), MAX_NAME_LEN);
    assert!(parsed.matches(&entity(&full)));

    let over = format!("{}/state/c/d", "a".repeat(28));
    assert_eq!(over.len(), 38);
    assert_eq!(refusal(&over), EntityPrefixError::TooLong { len: 38 });
}

#[test]
fn refuses_empty_segments_and_leading_or_trailing_slashes() {
    for (text, index) in [
        ("/c42", 0),
        ("c42/", 1),
        ("c42//state", 1),
        ("c42/state/", 2),
        ("c42/state//track", 2),
    ] {
        assert_eq!(
            refusal(text),
            EntityPrefixError::EmptySegment { index },
            "{text}"
        );
    }
}

#[test]
fn refuses_segments_over_64_bytes() {
    let at_segment_limit = "a".repeat(64);
    assert_eq!(
        refusal(&at_segment_limit),
        EntityPrefixError::TooLong { len: 64 }
    );
    let too_long = "a".repeat(65);
    assert_eq!(
        refusal(&too_long),
        EntityPrefixError::SegmentLength { index: 0, len: 65 }
    );
    let second = format!("c42/{}", "a".repeat(65));
    assert_eq!(
        refusal(&second),
        EntityPrefixError::SegmentLength { index: 1, len: 65 }
    );
}

#[test]
fn refuses_wildcards_in_any_segment() {
    for wildcard in ['*', '?', '$', '#'] {
        for (index, text) in [
            (0, format!("c4{wildcard}2")),
            (1, format!("c42/sta{wildcard}e")),
            (2, format!("c42/state/tra{wildcard}k")),
            (3, format!("c42/state/track/7f{wildcard}3")),
        ] {
            assert_eq!(
                refusal(&text),
                EntityPrefixError::Wildcard {
                    index,
                    character: wildcard,
                },
                "{text}"
            );
        }
    }
}

#[test]
fn refuses_the_reserved_cell_and_the_order_class() {
    for text in ["_mx", "_mx/state", "_mx/obs/track/1"] {
        assert_eq!(refusal(text), EntityPrefixError::ReservedCell, "{text}");
    }
    for text in ["c42/order", "c42/order/track/7f3a"] {
        assert_eq!(refusal(text), EntityPrefixError::OrderClass, "{text}");
    }
    for text in ["c42/etat", "c42/_mx", "c42/statex"] {
        assert_eq!(refusal(text), EntityPrefixError::UnknownClass, "{text}");
    }
}

#[test]
fn refuses_characters_outside_the_grammar() {
    for (text, index, character) in [
        ("C42", 0, 'C'),
        ("c.42", 0, '.'),
        ("c 42", 0, ' '),
        ("c42/OBS", 1, 'O'),
        ("c42/obs/tr.ck", 2, '.'),
        ("c42/obs/track/7f3é", 3, 'é'),
        ("c42/state/a\0b", 2, '\0'),
    ] {
        assert_eq!(
            refusal(text),
            EntityPrefixError::InvalidCharacter { index, character },
            "{text:?}"
        );
    }
}

#[test]
fn matches_by_complete_segments_and_ignores_the_theatre() {
    let c4 = prefix("c4");
    assert!(c4.matches(&entity("/t1/c4/obs/track/1")));
    assert!(!c4.matches(&entity("/t1/c42/obs/track/1")));

    let c42 = prefix("c42");
    assert!(c42.matches(&entity("/t1/c42/obs/track/1")));
    assert!(c42.matches(&entity("/t2/c42/state/set-tags/9")));

    let state = prefix("c42/state");
    assert!(state.matches(&entity("/t1/c42/state/track/1")));
    assert!(!state.matches(&entity("/t1/c42/obs/track/1")));

    let typed = prefix("c42/state/track");
    assert!(typed.matches(&entity("/t1/c42/state/track/1")));
    assert!(!typed.matches(&entity("/t1/c42/state/tracks/1")));

    let exact = prefix("c42/state/track/7f3a");
    assert!(exact.matches(&entity("/t1/c42/state/track/7f3a")));
    assert!(!exact.matches(&entity("/t1/c42/state/track/7f3b")));
}

#[test]
fn the_empty_prefix_covers_every_entity_but_reserved_ones() {
    let all = prefix("");
    assert!(all.is_empty());
    assert!(all.matches(&entity("/t1/c42/obs/track/1")));
    assert!(all.matches(&entity("/t1/c42/state/track/1")));
    assert!(!all.matches(&entity("/t1/_mx/state/key/0123456789abcdef")));
    assert!(!all.matches(&entity("/t1/c42/order/track/1")));

    let cell = prefix("c42");
    assert!(!cell.matches(&entity("/t1/c42/order/track/1")));
    assert!(!cell.matches(&entity("/t1/_mx/state/key/0123456789abcdef")));
}

fn segment() -> impl Strategy<Value = String> {
    "[a-z0-9_-]{1,5}".prop_map(String::from)
}

fn matching_cell() -> impl Strategy<Value = String> {
    segment().prop_filter("cellule hors _mx", |cell| cell != "_mx")
}

fn any_entity_relative() -> impl Strategy<Value = [String; 4]> {
    (
        prop_oneof![Just(String::from("_mx")), segment()],
        prop::sample::select(vec!["obs", "state", "order"]),
        segment(),
        segment(),
    )
        .prop_map(|(cell, class, kind, id)| [cell, String::from(class), kind, id])
}

fn valid_prefix_segments() -> impl Strategy<Value = Vec<String>> {
    (
        prop::collection::vec(segment(), 0..=4),
        prop::sample::select(vec!["obs", "state"]),
    )
        .prop_map(|(mut segments, class)| {
            if let Some(first) = segments.first_mut() {
                if first == "_mx" {
                    first.push('x');
                }
            }
            if let Some(second) = segments.get_mut(1) {
                *second = String::from(class);
            }
            segments
        })
}

fn reference_valid(text: &str) -> bool {
    if text.is_empty() {
        return true;
    }
    if text.len() > MAX_PREFIX_LEN {
        return false;
    }
    let segments: Vec<&str> = text.split('/').collect();
    if segments.len() > 4 {
        return false;
    }
    for (index, segment) in segments.iter().enumerate() {
        if segment.is_empty() || segment.len() > 64 {
            return false;
        }
        if !segment
            .chars()
            .all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_' | '-'))
        {
            return false;
        }
        if index == 0 && *segment == "_mx" {
            return false;
        }
        if index == 1 && !matches!(*segment, "obs" | "state") {
            return false;
        }
    }
    true
}

proptest! {
    #[test]
    fn matching_prefixes_always_match_an_entity_built_under_them(
        (cell, class, kind, id, theatre, count) in (
            matching_cell(),
            prop::sample::select(vec!["obs", "state"]),
            segment(),
            segment(),
            segment(),
            0usize..=4,
        ),
    ) {
        let relative = [cell, String::from(class), kind, id];
        let prefix_text = relative[..count].join("/");
        let entity_text = format!("/{theatre}/{}", relative.join("/"));
        let parsed = prefix(&prefix_text);
        let entity = entity(&entity_text);
        prop_assert_eq!(parsed.as_str(), prefix_text.as_str());
        prop_assert!(parsed.matches(&entity), "{prefix_text} ne matche pas {entity_text}");
        prop_assert_eq!(parsed.is_empty(), count == 0);
    }

    #[test]
    fn matches_agrees_with_a_segment_prefix_reference(
        prefix_segments in valid_prefix_segments(),
        entity_segments in any_entity_relative(),
        theatre in segment(),
    ) {
        let prefix_text = prefix_segments.join("/");
        let entity_text = format!("/{theatre}/{}", entity_segments.join("/"));
        let parsed = prefix(&prefix_text);
        let entity = entity(&entity_text);
        let reserved = entity_segments[0].as_str() == "_mx"
            || entity_segments[1].as_str() == "order";
        let expected = !reserved
            && prefix_segments
                .iter()
                .zip(entity_segments.iter())
                .all(|(wanted, actual)| wanted == actual);
        prop_assert_eq!(
            parsed.matches(&entity),
            expected,
            "{} / {}",
            prefix_text,
            entity_text
        );
    }

    #[test]
    fn parse_accepts_exactly_the_grammar(text in "[/a-zA-Z0-9_*$?#.\\-]{0,45}") {
        let parsed = text.parse::<EntityPrefix>();
        prop_assert_eq!(parsed.is_ok(), reference_valid(&text), "{:?}", text);
        if let Ok(prefix) = parsed {
            prop_assert_eq!(prefix.as_str(), text.as_str());
            prop_assert!(prefix.as_str().len() <= MAX_PREFIX_LEN);
        }
    }
}
