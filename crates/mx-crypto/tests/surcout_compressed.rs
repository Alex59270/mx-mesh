//! Tableaux de la tranche 2 : tailles des formes compressées, leviers et verdict de la cible.

#[path = "../examples/surcout/compressed.rs"]
mod compressed;
#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/reference.rs"]
mod reference;
#[expect(
    dead_code,
    reason = "fichier partagé : chaque consommateur en lit une partie"
)]
#[path = "../examples/surcout/table.rs"]
mod table;

use compressed::{Form, Row};
use reference::{Kind, NameLen};

fn rows() -> Vec<Row> {
    compressed::rows().expect("scellement et ouverture des opérations de référence")
}

fn unit_size(rows: &[Row], kind: Kind, content_len: usize, form: Form, name: NameLen) -> usize {
    rows.iter()
        .find(|row| {
            row.kind == kind
                && row.content_len == content_len
                && row.form == form
                && row.name == name
                && row.n == 1
        })
        .map(|row| row.envelope_len)
        .expect("ligne présente")
}

#[test]
fn the_steady_state_short_form_of_both_reference_operations_fits() {
    let rows = rows();
    let obs = unit_size(&rows, Kind::Obs, 64, Form::Short, NameLen::Reference);
    let state2 = unit_size(&rows, Kind::State2, 32, Form::Short, NameLen::Reference);
    assert_eq!((obs, state2), (161, 163));
    assert!(reference::tient(obs) && reference::tient(state2));
}

#[test]
fn the_full_name_form_of_the_obs_of_64_bytes_fits_even_with_a_name_of_40_bytes() {
    let rows = rows();
    let reference_name = unit_size(&rows, Kind::Obs, 64, Form::Full, NameLen::Reference);
    let long_name = unit_size(&rows, Kind::Obs, 64, Form::Full, NameLen::Max);
    assert_eq!((reference_name, long_name), (175, 194));
    assert!(reference::tient(long_name));
}

#[test]
fn the_canonical_state_with_two_parents_does_not_fit() {
    let rows = rows();
    let canonical = unit_size(&rows, Kind::State2, 32, Form::Canonical, NameLen::Reference);
    assert_eq!(canonical, 245);
    assert!(!reference::tient(canonical));
}

#[test]
fn the_short_name_does_not_depend_on_the_length_of_the_name() {
    let rows = rows();
    for kind in [Kind::Obs, Kind::State, Kind::State2] {
        assert_eq!(
            unit_size(&rows, kind, 32, Form::Short, NameLen::Reference),
            unit_size(&rows, kind, 32, Form::Short, NameLen::Max),
        );
    }
}

#[test]
fn the_levers_remove_the_author_and_each_parent() {
    let levers = compressed::levers().expect("mesure des leviers");
    assert_eq!((levers.author, levers.per_parent), (31, 17));
}

#[test]
fn the_lever_ladder_adds_up_to_the_short_form() {
    let rows = rows();
    let levers = compressed::levers().expect("mesure des leviers");
    let out = compressed::render_levers(&rows, &levers);
    assert!(!out.contains("ÉCART"), "{out}");
    let line = out
        .lines()
        .find(|line| line.starts_with("state2"))
        .expect("ligne");
    let sizes: Vec<&str> = line
        .split_whitespace()
        .filter_map(|w| w.parse::<usize>().ok().map(|_| w))
        .collect();
    assert_eq!(
        sizes[sizes.len() - 5..],
        ["245", "245", "211", "180", "163"],
        "{out}"
    );
}

#[test]
fn the_verdict_reports_the_target_reached_and_the_full_name_rows() {
    let out = compressed::render_verdict(&rows());
    assert!(out.contains("cible atteinte en régime établi"));
    assert!(
        out.contains("obs 64 o : 161 o ; state 2 parents 32 o : 163 o"),
        "{out}"
    );
    assert!(
        out.contains("nom de référence atteinte, nom de 40 o atteinte"),
        "{out}"
    );
}

#[test]
fn every_row_has_a_line_in_the_rendered_table() {
    let rows = rows();
    let out = compressed::render(&rows);
    assert_eq!(out.lines().count(), rows.len() + 2);
}
