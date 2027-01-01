use std::io::{self, BufReader, Read};

use super::{Fault, Fields, LineReader, Rejection, MAX_LINE_BYTES};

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

/// Échoue une fois puis ne rend plus rien : placé entre les deux moitiés d'une ligne.
struct FailsOnce(bool);

impl Read for FailsOnce {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        if std::mem::replace(&mut self.0, true) {
            Ok(0)
        } else {
            Err(io::ErrorKind::WouldBlock.into())
        }
    }
}

#[test]
fn a_line_resumed_after_a_read_error_keeps_the_same_bound() {
    let mut rest = vec![b' '; 100];
    rest.push(b'\n');
    // Un objet valide une fois entier : seule sa longueur le fait refuser.
    let input = (&b"{"[..])
        .chain(io::repeat(b' ').take(MAX_LINE_BYTES as u64 - 10))
        .chain(FailsOnce(false))
        .chain(&rest[..]);
    let mut reader = LineReader::new(BufReader::new(input));

    let error = reader.read_request().expect_err("erreur de lecture");
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    let read = reader.read_request().expect("lecture");
    assert!(
        matches!(
            read,
            Some(Err(Rejection::NotUnderstood {
                fault: Fault::TooLong,
                ..
            }))
        ),
        "{read:?}"
    );
    assert!(reader.buffer.capacity() <= 2 * MAX_LINE_BYTES + 2);
}

#[test]
fn a_line_that_is_not_an_object_is_described_as_such_by_the_parser() {
    let error = serde_json::from_str::<Fields>("1")
        .err()
        .expect("un nombre n'est pas un objet");
    assert!(error.to_string().contains("expected un objet"), "{error}");
}
