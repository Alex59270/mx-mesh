//! Noms d'entité, vus par l'API publique de `mx-core`.

use std::cmp::Ordering;

use mx_core::{DataClass, EntityName, NameError, MAX_NAME_LEN};
use proptest::prelude::*;

fn refusal(name: &str) -> NameError {
    name.parse::<EntityName>().expect_err(name)
}

#[test]
fn accepts_the_names_of_the_glossary_and_of_d033() {
    let registry = format!("/t1/_mx/state/key/{}", "0a".repeat(8));
    for name in [
        "/t1/c42/obs/track/7f3a",
        "/t1/c42/state/track/7f3a",
        registry.as_str(),
    ] {
        let parsed: EntityName = name.parse().expect(name);
        assert_eq!(parsed.as_str(), name);
    }
}

#[test]
fn refuses_a_name_without_leading_slash() {
    let error = refusal("t1/c42/obs/track/7f3a");
    assert_eq!(error, NameError::MissingLeadingSlash);
}

#[test]
fn refuses_other_than_five_segments() {
    for (name, count) in [
        ("/", 1),
        ("/t1/c42/obs/track", 4),
        ("/t1/c42/obs/track/7f3a/x", 6),
        ("/t1/c42/obs/track/7f3a/", 6),
    ] {
        assert_eq!(refusal(name), NameError::SegmentCount(count), "{name}");
    }
}

/// Nom valide dont le segment `index` est remplacé par `segment`.
fn with_segment(index: usize, segment: &str) -> String {
    let mut segments = ["t1", "c42", "obs", "track", "7f3a"];
    segments[index] = segment;
    format!("/{}", segments.join("/"))
}

#[test]
fn refuses_an_empty_or_too_long_segment() {
    let too_long = "a".repeat(65);
    for index in 0..5 {
        for (segment, len) in [("", 0), (too_long.as_str(), 65)] {
            let name = with_segment(index, segment);
            let expected = NameError::SegmentLength { index, len };
            assert_eq!(refusal(&name), expected, "{name}");
        }
    }
}

/// Nom de `len` octets, théâtre étiré : `/{théâtre}/c42/obs/track/7f3a`.
fn name_of_len(len: usize) -> String {
    let fixed = "/".len() + "/c42/obs/track/7f3a".len();
    format!("/{}/c42/obs/track/7f3a", "a".repeat(len - fixed))
}

#[test]
fn accepts_a_name_of_40_bytes_and_refuses_one_of_41() {
    assert_eq!(MAX_NAME_LEN, 40);
    let at_limit = name_of_len(40);
    assert_eq!(at_limit.len(), 40);
    assert!(at_limit.parse::<EntityName>().is_ok());
    let over = name_of_len(41);
    assert_eq!(refusal(&over), NameError::TooLong { len: 41 });
}

#[test]
fn refuses_a_character_outside_the_grammar() {
    for (segment, character) in [
        ("Track", 'T'),
        ("a.b", '.'),
        ("a b", ' '),
        ("a*", '*'),
        ("$a", '$'),
        ("a?", '?'),
        ("a#", '#'),
        ("été", 'é'),
        ("a\0", '\0'),
    ] {
        for index in 0..5 {
            let name = with_segment(index, segment);
            let expected = NameError::InvalidCharacter { index, character };
            assert_eq!(refusal(&name), expected, "{name:?}");
        }
    }
}

#[test]
fn reads_the_theatre_the_cell_and_the_class() {
    for (segment, class) in [
        ("obs", DataClass::Obs),
        ("state", DataClass::State),
        ("order", DataClass::Order),
    ] {
        let name: EntityName = format!("/t1/c42/{segment}/track/7f3a").parse().unwrap();
        assert_eq!(name.theatre(), "t1");
        assert_eq!(name.cell(), "c42");
        assert_eq!(name.class(), class);
    }
}

#[test]
fn refuses_an_unknown_class() {
    for class in ["etat", "ordre", "observation", "_mx"] {
        let name = with_segment(2, class);
        assert_eq!(refusal(&name), NameError::UnknownClass, "{name}");
    }
}

/// Nom généré selon la grammaire des noms d'entité.
fn any_name() -> impl Strategy<Value = (String, String, String)> {
    let segment = "[a-z0-9_-]{1,7}";
    let class = prop::sample::select(vec!["obs", "state", "order"]);
    (segment, segment, class, segment, segment).prop_map(|(theatre, cell, class, kind, id)| {
        let name = format!("/{theatre}/{cell}/{class}/{kind}/{id}");
        (name, theatre, cell)
    })
}

proptest! {
    #[test]
    fn refuses_every_name_over_40_bytes(extra in 1_usize..24) {
        let name = name_of_len(MAX_NAME_LEN + extra);
        let expected = NameError::TooLong { len: MAX_NAME_LEN + extra };
        prop_assert_eq!(name.parse::<EntityName>(), Err(expected));
    }

    #[test]
    fn accepts_every_name_of_the_grammar_and_reads_it_back((text, theatre, cell) in any_name()) {
        let name: EntityName = text.parse().unwrap();
        prop_assert_eq!(name.as_str(), text.as_str());
        prop_assert_eq!(name.theatre(), theatre);
        prop_assert_eq!(name.cell(), cell);
        prop_assert_eq!(name.as_str().parse::<EntityName>(), Ok(name.clone()));
    }
}

#[test]
fn orders_names_by_their_text_whatever_their_class() {
    // Le texte seul décide : `a…` précède `b…` bien que `order` se range après `obs`.
    let first: EntityName = "/a/c42/order/track/7f3a".parse().unwrap();
    let second: EntityName = "/b/c42/obs/track/7f3a".parse().unwrap();
    assert_eq!(first.cmp(&second), Ordering::Less);
    assert_eq!(second.cmp(&first), Ordering::Greater);
    assert_eq!(first.partial_cmp(&second), Some(Ordering::Less));
    assert_eq!(first.cmp(&first.clone()), Ordering::Equal);
}
