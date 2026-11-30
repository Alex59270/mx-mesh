#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_core::Envelope;
use mx_crypto::{open, open_all};

fn chunks(mut data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while let Some((len, rest)) = data.split_first() {
        let (chunk, rest) = rest.split_at(usize::from(*len).min(rest.len()));
        out.push(chunk);
        data = rest;
    }
    out
}

fuzz_target!(|data: &[u8]| {
    let envelopes: Vec<Envelope> = chunks(data)
        .into_iter()
        .filter_map(|chunk| Envelope::decode(chunk).ok())
        .collect();
    let expected: Vec<_> = envelopes.iter().cloned().map(open).collect();
    assert_eq!(open_all(envelopes), expected);
});
