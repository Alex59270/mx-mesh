//! Hexadécimal en minuscules, la seule forme lue.

pub(crate) fn encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `None` pour une longueur impaire ou un autre caractère que `0-9a-f`.
pub(crate) fn decode(text: &str) -> Option<Vec<u8>> {
    let (pairs, odd) = text.as_bytes().as_chunks::<2>();
    if !odd.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| Some(value(high)? << 4 | value(low)?))
        .collect()
}

fn value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// Les 8 premiers chiffres d'une clé, pour désigner un voisin.
#[cfg(target_os = "linux")]
pub(crate) fn short(key: &[u8; 32]) -> String {
    let [a, b, c, d, ..] = *key;
    encode(&[a, b, c, d])
}
