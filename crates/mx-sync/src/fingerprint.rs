use alloc::vec::Vec;

use mx_ports::SyncDigest;
use sha2::{Digest, Sha256};

pub(crate) const FINGERPRINT_MAX: usize = 16;

/// Empreinte de plage : `SHA-256(somme ‖ nombre)` tronquée à 16 octets, le nombre étant écrit
/// en entier de base 128 gros-boutiste, comme le fait `negentropy`.
pub(crate) fn fingerprint(digest: &SyncDigest) -> [u8; FINGERPRINT_MAX] {
    let mut hasher = Sha256::new();
    hasher.update(digest.sum);
    hasher.update(varint(digest.count));
    let hash = <[u8; 32]>::from(hasher.finalize());
    let mut out = [0; FINGERPRINT_MAX];
    for (slot, byte) in out.iter_mut().zip(hash) {
        *slot = byte;
    }
    out
}

fn varint(n: u64) -> Vec<u8> {
    let groups = u64::BITS
        .saturating_sub(n.leading_zeros())
        .div_ceil(7)
        .max(1);
    (0..groups)
        .rev()
        .map(|index| {
            let [low, ..] = n.wrapping_shr(index.wrapping_mul(7)).to_le_bytes();
            if index == 0 {
                low & 0x7f
            } else {
                low | 0x80
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(sum: [u8; 32], count: u64) -> SyncDigest {
        SyncDigest { count, sum }
    }

    fn hex(bytes: &[u8]) -> alloc::string::String {
        use alloc::string::String;
        use core::fmt::Write;
        bytes.iter().fold(String::new(), |mut out, byte| {
            write!(out, "{byte:02x}").expect("écriture en mémoire");
            out
        })
    }

    fn ramp() -> [u8; 32] {
        let mut sum = [0; 32];
        for (slot, value) in sum.iter_mut().zip(0..) {
            *slot = value;
        }
        sum
    }

    #[test]
    fn the_fingerprint_is_the_negentropy_one_on_reference_digests() {
        let cases = [
            (digest([0; 32], 0), "7f9c9e31ac8256ca2f258583df262dbc"),
            (digest([0; 32], 1), "1fd4247443c9440cb3c48c2885193719"),
            (digest(ramp(), 127), "e962b20b8ae29a1d23f87e9fea1b317b"),
            (digest(ramp(), 128), "42f0836f6cefb6fd95416e8d8376e768"),
            (digest([255; 32], 300), "d6baf37f3b6c675cb205043f4aa276d4"),
            (digest([7; 32], 1 << 32), "228831ce1c525c0f16fa7dc2164b1edd"),
        ];
        for (input, expected) in cases {
            assert_eq!(hex(&fingerprint(&input)), expected);
        }
    }

    #[test]
    fn the_count_is_written_as_a_big_endian_base_128_varint() {
        assert_eq!(varint(0), [0x00]);
        assert_eq!(varint(1), [0x01]);
        assert_eq!(varint(127), [0x7f]);
        assert_eq!(varint(128), [0x81, 0x00]);
        assert_eq!(varint(300), [0x82, 0x2c]);
        assert_eq!(varint(1 << 32), [0x90, 0x80, 0x80, 0x80, 0x00]);
        assert_eq!(varint(129), [0x81, 0x01]);
        assert_eq!(varint(0x4080), [0x81, 0x81, 0x00]);
        assert_eq!(
            varint(u64::MAX),
            [0x81, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f]
        );
        assert_eq!(varint(1 << 63).len(), 10);
    }
}
