use std::io::{self, BufReader, Read};

use super::{LineReader, MAX_LINE_BYTES};

#[test]
fn a_line_of_several_mebibytes_is_not_kept() {
    const LENGTH: u64 = 8 * 1024 * 1024;
    let input = io::repeat(b'a').take(LENGTH).chain(&b"\n"[..]);
    let mut reader = LineReader::new(BufReader::new(input));
    let read = reader.read_request().expect("lecture");
    assert!(matches!(read, Some(Err(_))));
    let held = reader.buffer.capacity();
    assert!(held <= 2 * MAX_LINE_BYTES, "{held} octets gardés");
}
