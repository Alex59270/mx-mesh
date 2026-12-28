//! Ligne du journal : CRC-32 (IEEE) du numéro d'arrivée et de l'enveloppe, en 4 octets
//! gros-boutistes, puis l'enveloppe.

use crate::Arrival;

/// Polynôme IEEE, bits inversés.
const POLYNOMIAL: u32 = 0xEDB8_8320;

const TABLE: [u32; 256] = table();

const fn table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    let mut byte: u32 = 0;
    while index < table.len() {
        let mut crc = byte;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (POLYNOMIAL & (crc & 1).wrapping_neg());
            bit += 1;
        }
        table[index] = crc;
        index += 1;
        byte += 1;
    }
    table
}

fn crc32<'a>(bytes: impl IntoIterator<Item = &'a u8>) -> u32 {
    !bytes.into_iter().fold(!0, |crc, byte| {
        let [low, ..] = crc.to_le_bytes();
        (crc >> 8) ^ TABLE[usize::from(low ^ byte)]
    })
}

fn checksum(arrival: Arrival, envelope: &[u8]) -> [u8; 4] {
    crc32(arrival.0.to_be_bytes().iter().chain(envelope)).to_be_bytes()
}

pub(crate) fn seal(arrival: Arrival, envelope: &[u8]) -> Vec<u8> {
    [&checksum(arrival, envelope), envelope].concat()
}

/// L'enveloppe de la ligne, ou rien si la somme manque ou ne convient pas à ce numéro.
pub(crate) fn unseal(arrival: Arrival, row: &[u8]) -> Option<&[u8]> {
    let (held, envelope) = row.split_first_chunk::<4>()?;
    (*held == checksum(arrival, envelope)).then_some(envelope)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc32_matches_the_reference_vector() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }
}
