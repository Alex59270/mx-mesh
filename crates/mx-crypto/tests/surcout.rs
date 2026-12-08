//! Tableau des tailles du surcoût, vu par les modules de l'exemple `surcout`.

use mx_crypto::{seal, seal_batch, seal_batch_proof};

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

use table::{Form, Kind, Row, Verdict};

fn rows() -> Vec<Row> {
    table::rows().expect("scellement des opérations de référence")
}

fn find(rows: &[Row], kind: Kind, content_len: usize, form: Form, n: usize) -> &Row {
    rows.iter()
        .find(|row| {
            row.kind == kind && row.content_len == content_len && row.form == form && row.n == n
        })
        .expect("ligne présente")
}

#[test]
fn an_envelope_of_196_bytes_fits_and_one_of_197_does_not() {
    assert!(reference::tient(196));
    assert!(!reference::tient(197));
}

#[test]
fn the_table_covers_every_combination_of_the_protocol() {
    let rows = rows();
    for kind in [Kind::Obs, Kind::State] {
        for content_len in reference::CONTENT_LENS {
            let unit = rows
                .iter()
                .filter(|row| {
                    row.kind == kind && row.content_len == content_len && row.form == Form::Unit
                })
                .count();
            assert_eq!(unit, 1);
            for n in reference::BATCH_SIZES {
                for form in [Form::Batch, Form::Proof] {
                    find(&rows, kind, content_len, form, n);
                }
            }
        }
    }
    assert_eq!(rows.len(), 2 * 3 * (1 + 2 * 3));
}

#[test]
fn a_unit_row_is_the_exact_size_of_the_sealed_envelope() {
    let rows = rows();
    let signer = reference::signer();
    for content_len in reference::CONTENT_LENS {
        let obs = seal(&reference::obs(content_len), &signer).expect("auteur");
        let row = find(&rows, Kind::Obs, content_len, Form::Unit, 1);
        assert_eq!(row.envelope_len, obs.encode().len());
        assert_eq!(
            row.overhead.to_string(),
            format!("{}.0", row.envelope_len - content_len)
        );
        assert_eq!(row.frames, None);
    }
}

#[test]
fn a_unit_obs_of_32_bytes_fits_and_one_of_64_bytes_does_not() {
    let rows = rows();
    let small = find(&rows, Kind::Obs, 32, Form::Unit, 1);
    let large = find(&rows, Kind::Obs, 64, Form::Unit, 1);
    assert_eq!((small.envelope_len, small.fits), (174, true));
    assert_eq!((large.envelope_len, large.fits), (206, false));
}

#[test]
fn the_reference_obs_of_64_bytes_has_the_size_counted_from_the_format() {
    let rows = rows();
    let row = find(&rows, Kind::Obs, 64, Form::Unit, 1);
    assert_eq!(row.envelope_len, EXPECTED_OBS_64_UNIT_ENVELOPE);
}

const EXPECTED_OBS_64_UNIT_ENVELOPE: usize = 206;

#[test]
fn a_batch_row_spreads_the_envelope_over_its_operations_and_counts_frames() {
    let rows = rows();
    let signer = reference::signer();
    let ops = reference::batch(Kind::State, 64, 10);
    let envelope = seal_batch(&ops, &signer).expect("lot").encode().len();
    let row = find(&rows, Kind::State, 64, Form::Batch, 10);
    assert_eq!(row.envelope_len, envelope);
    assert_eq!(envelope, 1810);
    assert_eq!(row.frames, Some(10));
    assert!(!row.fits);
    let tenths = envelope - 10 * 64;
    assert_eq!(
        row.overhead.to_string(),
        format!("{}.{}", tenths / 10, tenths % 10)
    );
}

#[test]
fn a_proof_row_reports_median_and_maximum_over_all_positions() {
    let rows = rows();
    let signer = reference::signer();
    let ops = reference::batch(Kind::Obs, 32, 10);
    let mut overheads: Vec<usize> = (0..10)
        .map(|position| {
            let envelope = seal_batch_proof(&ops, position, &signer).expect("position");
            envelope.encode().len() - 32
        })
        .collect();
    overheads.sort_unstable();
    let row = find(&rows, Kind::Obs, 32, Form::Proof, 10);
    assert_eq!(row.overhead_max, Some(overheads[9]));
    assert_eq!(row.envelope_len, overheads[9] + 32);
    let median_twice = overheads[4] + overheads[5];
    assert_eq!(
        row.overhead.to_string(),
        format!("{}.{}", median_twice / 2, 5 * (median_twice % 2))
    );
}

#[test]
fn a_proof_of_a_single_operation_batch_has_equal_median_and_maximum() {
    let rows = rows();
    let row = find(&rows, Kind::State, 256, Form::Proof, 1);
    let max = row.overhead_max.expect("maximum de la preuve");
    assert_eq!(row.overhead.to_string(), format!("{max}.0"));
}

#[test]
fn the_verdict_is_bad_when_the_unit_obs_of_64_bytes_exceeds_196_bytes() {
    let rows = rows();
    assert_eq!(find(&rows, Kind::Obs, 64, Form::Unit, 1).envelope_len, 206);
    assert_eq!(table::verdict(&rows), Verdict::Bad);
}

#[test]
fn the_rendered_table_has_one_line_per_row_and_the_verdict_line() {
    let rows = rows();
    let text = table::render(&rows);
    let verdict_lines = text
        .lines()
        .filter(|line| line.starts_with("Verdict"))
        .count();
    assert_eq!(verdict_lines, 1);
    assert_eq!(text.lines().count(), rows.len() + 3);
}
