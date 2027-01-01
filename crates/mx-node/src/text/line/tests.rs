use std::io::{self, BufReader, Read};

use super::{LineReader, MAX_LINE_BYTES};

const LENGTH: u64 = 8 * 1024 * 1024;

/// Lit `input` jusqu'au bout et vérifie après chaque résultat ce que le lecteur garde.
fn held_stays_bounded(input: impl Read, results: usize) {
    let mut reader = LineReader::new(BufReader::new(input));
    // Borné : un lecteur qui n'avance plus échoue ici au lieu de boucler.
    for result in 0..=results {
        let read = reader.read_request().expect("lecture");
        assert_eq!(read.is_some(), result < results, "résultat {result}");
        let held = reader.buffer.capacity();
        assert!(held <= 2 * MAX_LINE_BYTES + 2, "{held} octets gardés");
    }
}

#[test]
fn whatever_the_input_no_more_than_a_line_is_kept() {
    let endless = || io::repeat(b'a').take(LENGTH);
    held_stays_bounded(endless().chain(&b"\n"[..]), 1);
    held_stays_bounded(endless(), 1);
    held_stays_bounded(io::repeat(b'\n').take(LENGTH).chain(&b"a\n"[..]), 1);
    held_stays_bounded(&b"a\n".repeat(20_000)[..], 20_000);
}
