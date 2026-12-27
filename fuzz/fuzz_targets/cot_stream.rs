#![no_main]

use libfuzzer_sys::fuzz_target;
use mx_adapter_cot::{ConnectionId, CotObservation, CotStream, Refusal, MAX_EVENT_LEN};

type Output = Vec<Result<CotObservation, Refusal>>;

// Le premier octet dit combien suivent pour les tailles des morceaux, reprises en boucle.
fuzz_target!(|data: &[u8]| {
    let Some((&count, rest)) = data.split_first() else {
        return;
    };
    let (sizes, input) = rest.split_at(usize::from(count).min(rest.len()));
    let Ok(connection) = ConnectionId::new("tak") else {
        return;
    };

    let whole: Output = CotStream::new(connection.clone()).push(input);

    let mut stream = CotStream::new(connection);
    let mut pieces = Output::new();
    let mut sizes = sizes.iter().cycle();
    let mut left = input;
    while !left.is_empty() {
        let size = sizes
            .next()
            .map_or(left.len(), |&size| usize::from(size).max(1));
        let (piece, after) = left.split_at(size.min(left.len()));
        pieces.extend(stream.push(piece));
        assert!(stream.buffered_len() <= MAX_EVENT_LEN);
        left = after;
    }
    assert_eq!(pieces, whole);
    assert!(stream.examined_bytes() <= 2 * input.len() as u64);
    for observation in whole.iter().flatten() {
        assert!(observation.encode().is_ok());
    }
});
