use alloc::vec;
use alloc::vec::Vec;

use mx_core::{Hlc, OpId};
use mx_ports::{SyncKey, SyncRange};

const POS_LEN: usize = 40;
const HLC_LEN: usize = 8;
/// Nombre maximal de parts d'un découpage.
pub(crate) const MAX_PARTS: u8 = 16;

/// Position dans l'espace ordonné des clés : le HLC puis l'`OpId`, soit 40 octets
/// gros-boutistes. L'ordre des positions est celui de [`SyncKey`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pos([u8; POS_LEN]);

impl Pos {
    pub(crate) const MIN: Self = Self([0; POS_LEN]);
    pub(crate) const MAX: Self = Self([u8::MAX; POS_LEN]);

    pub(crate) fn from_key(key: &SyncKey) -> Self {
        let hlc = key.hlc.to_raw().to_be_bytes();
        let mut bytes = [0; POS_LEN];
        for (slot, byte) in bytes.iter_mut().zip(hlc.into_iter().chain(key.id.0)) {
            *slot = byte;
        }
        Self(bytes)
    }

    pub(crate) fn to_key(self) -> SyncKey {
        let mut hlc = [0; HLC_LEN];
        let mut id = [0; 32];
        for (slot, byte) in hlc.iter_mut().zip(self.0.iter()) {
            *slot = *byte;
        }
        for (slot, byte) in id.iter_mut().zip(self.0.iter().skip(HLC_LEN)) {
            *slot = *byte;
        }
        SyncKey {
            hlc: Hlc::from_raw(u64::from_be_bytes(hlc)),
            id: OpId(id),
        }
    }

    /// `None` si le préfixe dépasse 32 octets ou se termine par un octet nul : la forme
    /// transportée est la plus courte.
    pub(crate) fn from_parts(hlc: u64, prefix: &[u8]) -> Option<Self> {
        if prefix.len() > POS_LEN.saturating_sub(HLC_LEN) || prefix.last() == Some(&0) {
            return None;
        }
        let mut bytes = [0; POS_LEN];
        for (slot, byte) in bytes
            .iter_mut()
            .zip(hlc.to_be_bytes().iter().chain(prefix.iter()))
        {
            *slot = *byte;
        }
        Some(Self(bytes))
    }

    pub(crate) fn hlc(&self) -> u64 {
        let mut hlc = [0; HLC_LEN];
        for (slot, byte) in hlc.iter_mut().zip(self.0.iter()) {
            *slot = *byte;
        }
        u64::from_be_bytes(hlc)
    }

    /// Les 32 octets d'identifiant, sans les zéros de fin.
    pub(crate) fn prefix(&self) -> &[u8] {
        let id = self.0.get(HLC_LEN..).unwrap_or_default();
        let len = id
            .iter()
            .rposition(|byte| *byte != 0)
            .map_or(0, |last| last.saturating_add(1));
        id.get(..len).unwrap_or_default()
    }

    /// Cette position dont tous les octets à partir du rang `keep` sont mis à zéro.
    fn truncated(self, keep: usize) -> Self {
        let mut out = [0; POS_LEN];
        for ((slot, byte), at) in out.iter_mut().zip(self.0).zip(0..) {
            if at < keep {
                *slot = byte;
            }
        }
        Self(out)
    }

    fn is_zero(&self) -> bool {
        *self == Self::MIN
    }

    /// `None` si la somme dépasse la position maximale.
    fn checked_add(self, other: Self) -> Option<Self> {
        let mut out = [0; POS_LEN];
        let mut carry = false;
        for ((slot, a), b) in out.iter_mut().zip(self.0.iter()).zip(other.0.iter()).rev() {
            let (sum, c1) = a.overflowing_add(*b);
            let (sum, c2) = sum.overflowing_add(u8::from(carry));
            *slot = sum;
            carry = c1 || c2;
        }
        (!carry).then_some(Self(out))
    }

    /// Différence modulo 2^320 ; exacte quand `self >= other`.
    fn wrapping_sub(self, other: Self) -> Self {
        let mut out = [0; POS_LEN];
        let mut borrow = false;
        for ((slot, a), b) in out.iter_mut().zip(self.0.iter()).zip(other.0.iter()).rev() {
            let (diff, b1) = a.overflowing_sub(*b);
            let (diff, b2) = diff.overflowing_sub(u8::from(borrow));
            *slot = diff;
            borrow = b1 || b2;
        }
        Self(out)
    }

    /// Quotient entier par `divisor` ; la position minimale si `divisor` est nul.
    fn div(self, divisor: u8) -> Self {
        let mut out = [0; POS_LEN];
        let mut rest: u16 = 0;
        for (slot, byte) in out.iter_mut().zip(self.0) {
            let [low, _] = rest.to_le_bytes();
            let current = u16::from_be_bytes([low, byte]);
            let quotient = current.checked_div(u16::from(divisor)).unwrap_or(0);
            rest = current.checked_rem(u16::from(divisor)).unwrap_or(0);
            *slot = quotient.to_le_bytes()[0];
        }
        Self(out)
    }

    /// Position immédiatement avant celle-ci ; `None` pour la position minimale.
    pub(crate) fn pred(self) -> Option<Self> {
        if self.is_zero() {
            return None;
        }
        let mut one = [0; POS_LEN];
        if let Some(last) = one.last_mut() {
            *last = 1;
        }
        Some(self.wrapping_sub(Self(one)))
    }
}

/// Intervalle `[lower, upper)` du port ; `lower` à la position minimale ouvre la plage.
pub(crate) fn range_of(lower: Pos, upper: Option<Pos>) -> SyncRange {
    SyncRange::new(
        (!lower.is_zero()).then(|| lower.to_key()),
        upper.map(Pos::to_key),
    )
}

/// La plus courte forme de `point`, sans octets de fin, qui reste strictement après `previous`.
fn shortened(point: Pos, previous: Pos) -> Pos {
    (HLC_LEN..=POS_LEN)
        .map(|keep| point.truncated(keep))
        .find(|candidate| *candidate > previous)
        .unwrap_or(point)
}

/// Bornes intermédiaires qui découpent `[lower, upper)` en `parts` parts de largeur voisine :
/// jusqu'à `parts - 1` bornes strictement croissantes, toutes dans l'intervalle ouvert
/// `(lower, upper)`, chacune écrite avec le moins d'octets possible. Un intervalle de moins de
/// `parts` positions se coupe en deux ; vide s'il a moins de deux positions ou si `parts` vaut
/// moins de 2.
pub(crate) fn split_points(lower: Pos, upper: Pos, parts: u8) -> Vec<Pos> {
    if upper <= lower || parts < 2 {
        return Vec::new();
    }
    let width = upper.wrapping_sub(lower);
    let step = width.div(parts);
    if step.is_zero() {
        let half = width.div(2);
        return match lower.checked_add(half) {
            Some(middle) if !half.is_zero() => vec![shortened(middle, lower)],
            _ => Vec::new(),
        };
    }
    let mut points: Vec<Pos> = Vec::new();
    let mut at = lower;
    for _ in 1..parts {
        match at.checked_add(step) {
            Some(next) => {
                at = next;
                let previous = points.last().copied().unwrap_or(lower);
                points.push(shortened(next, previous));
            }
            None => break,
        }
    }
    points
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn pos_of(value: u128) -> Pos {
        let mut bytes = [0; POS_LEN];
        for (slot, byte) in bytes.iter_mut().rev().zip(value.to_le_bytes()) {
            *slot = byte;
        }
        Pos(bytes)
    }

    fn value_of(pos: Pos) -> u128 {
        assert!(pos.0.iter().take(POS_LEN - 16).all(|byte| *byte == 0));
        let mut bytes = [0; 16];
        for (slot, byte) in bytes.iter_mut().zip(pos.0.iter().rev()) {
            *slot = *byte;
        }
        u128::from_le_bytes(bytes)
    }

    fn model_shortened(value: u128, previous: u128) -> u128 {
        (0..=16_u32)
            .rev()
            .map(|zeroed| {
                if zeroed == 16 {
                    0
                } else {
                    value & !((1_u128 << (8 * zeroed)) - 1)
                }
            })
            .find(|candidate| *candidate > previous)
            .unwrap_or(value)
    }

    fn key(hlc: u64, id_first: u8, id_last: u8) -> SyncKey {
        let mut id = [0; 32];
        id[0] = id_first;
        id[31] = id_last;
        SyncKey {
            hlc: Hlc::from_raw(hlc),
            id: OpId(id),
        }
    }

    #[test]
    fn a_key_maps_to_the_hlc_then_the_id_and_back() {
        let key = key(0x0102_0304_0506_0708, 0xaa, 0xbb);
        let pos = Pos::from_key(&key);
        assert_eq!(pos.0.first_chunk::<8>(), Some(&[1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(pos.0.get(8), Some(&0xaa));
        assert_eq!(pos.0.last(), Some(&0xbb));
        assert_eq!(pos.hlc(), 0x0102_0304_0506_0708);
        assert_eq!(pos.to_key(), key);
    }

    #[test]
    fn positions_order_like_sync_keys() {
        let low = key(5, 0xff, 0xff);
        let high = key(6, 0x00, 0x00);
        assert!(low < high);
        assert!(Pos::from_key(&low) < Pos::from_key(&high));
        let same_hlc = key(5, 0x00, 0x01);
        assert_eq!(
            Pos::from_key(&same_hlc) < Pos::from_key(&low),
            same_hlc < low
        );
    }

    #[test]
    fn truncating_keeps_the_leading_bytes_and_zeroes_the_others() {
        let pos = Pos([7; POS_LEN]);
        let kept = pos.truncated(10);
        assert_eq!(kept.0.iter().filter(|byte| **byte == 7).count(), 10);
        assert_eq!(kept.0.get(9), Some(&7));
        assert_eq!(kept.0.get(10), Some(&0));
        assert_eq!(pos.truncated(0), Pos::MIN);
        assert_eq!(pos.truncated(POS_LEN), pos);
    }

    #[test]
    fn dividing_carries_the_remainder_across_bytes() {
        assert_eq!(pos_of(0x1_00).div(16), pos_of(0x10));
        assert_eq!(pos_of(0xff).div(2), pos_of(0x7f));
        assert_eq!(pos_of(1_000_000).div(7), pos_of(142_857));
        assert_eq!(pos_of(1_u128 << 100).div(5), pos_of((1_u128 << 100) / 5));
        assert_eq!(pos_of(9).div(0), Pos::MIN);
    }

    #[test]
    fn five_parts_give_four_equal_bounds_and_one_part_none() {
        let values: Vec<u128> = split_points(pos_of(0), pos_of(5 * 0x0100_0000), 5)
            .into_iter()
            .map(value_of)
            .collect();
        assert_eq!(
            values,
            vec![0x0100_0000, 0x0200_0000, 0x0300_0000, 0x0400_0000]
        );
        assert_eq!(split_points(pos_of(0), pos_of(100), 1), Vec::<Pos>::new());
        assert_eq!(split_points(pos_of(0), pos_of(100), 0), Vec::<Pos>::new());
        assert_eq!(split_points(pos_of(10), pos_of(14), 5), vec![pos_of(12)]);
        assert_eq!(split_points(pos_of(10), pos_of(15), 5).len(), 4);
    }

    #[test]
    fn the_prefix_drops_trailing_zeros_and_round_trips() {
        let pos = Pos::from_key(&key(9, 0xaa, 0x00));
        assert_eq!(pos.prefix(), &[0xaa][..]);
        assert_eq!(Pos::from_parts(9, &[0xaa]), Some(pos));
        assert_eq!(Pos::from_parts(9, &[]), Some(Pos::from_key(&key(9, 0, 0))));
        assert_eq!(Pos::MIN.prefix(), &[] as &[u8]);
        assert_eq!(Pos::MAX.prefix().len(), 32);
        let full = Pos::from_key(&key(9, 0xaa, 0xbb));
        assert_eq!(full.prefix().len(), 32);
        assert_eq!(Pos::from_parts(9, full.prefix()), Some(full));
    }

    #[test]
    fn a_prefix_that_is_not_the_shortest_form_is_refused() {
        assert_eq!(Pos::from_parts(1, &[0xaa, 0x00]), None);
        assert_eq!(Pos::from_parts(1, &[0x00]), None);
        assert_eq!(Pos::from_parts(1, &[1; 33]), None);
        assert!(Pos::from_parts(1, &[1; 32]).is_some());
    }

    #[test]
    fn the_predecessor_borrows_across_bytes_and_stops_at_the_minimum() {
        assert_eq!(Pos::MIN.pred(), None);
        assert_eq!(pos_of(1).pred(), Some(Pos::MIN));
        assert_eq!(pos_of(0x100).pred(), Some(pos_of(0xff)));
        assert_eq!(
            pos_of(1_u128 << 100).pred(),
            Some(pos_of((1_u128 << 100) - 1))
        );
        let mut high = [0; POS_LEN];
        high[0] = 1;
        let mut below = [0xff; POS_LEN];
        below[0] = 0;
        assert_eq!(Pos(high).pred(), Some(Pos(below)));
    }

    #[test]
    fn the_range_of_two_positions_opens_at_the_minimum() {
        let upper = pos_of(7);
        assert_eq!(range_of(Pos::MIN, None), SyncRange::ALL);
        assert_eq!(
            range_of(Pos::MIN, Some(upper)),
            SyncRange::new(None, Some(upper.to_key()))
        );
        assert_eq!(
            range_of(pos_of(3), Some(upper)),
            SyncRange::new(Some(pos_of(3).to_key()), Some(upper.to_key()))
        );
    }

    #[test]
    fn a_wide_interval_splits_in_sixteen_equal_parts() {
        let points = split_points(pos_of(0), pos_of(16 * 0x0100_0000), 16);
        let values: Vec<u128> = points.into_iter().map(value_of).collect();
        let expected: Vec<u128> = (1..16).map(|k| k * 0x0100_0000).collect();
        assert_eq!(values, expected);
    }

    #[test]
    fn each_bound_drops_the_low_bytes_that_the_order_does_not_need() {
        let points = split_points(pos_of(0), pos_of(16 * 300), 16);
        let values: Vec<u128> = points.into_iter().map(value_of).collect();
        assert_eq!(
            values,
            vec![
                256, 512, 768, 1024, 1280, 1792, 2048, 2304, 2560, 2816, 3072, 3584, 3840, 4096,
                4352
            ]
        );
    }

    #[test]
    fn a_bound_keeps_the_bytes_it_needs_to_stay_after_the_previous_one() {
        let points = split_points(pos_of(1_000), pos_of(1_000 + 16 * 3), 16);
        let values: Vec<u128> = points.into_iter().map(value_of).collect();
        let expected: Vec<u128> = (1..16).map(|k| 1_000 + 3 * k).collect();
        assert_eq!(values, expected);
    }

    #[test]
    fn a_narrow_interval_splits_in_two_and_a_tiny_one_does_not_split() {
        assert_eq!(split_points(pos_of(10), pos_of(25), 16), vec![pos_of(17)]);
        assert_eq!(split_points(pos_of(10), pos_of(12), 16), vec![pos_of(11)]);
        assert_eq!(split_points(pos_of(10), pos_of(11), 16), Vec::<Pos>::new());
        assert_eq!(split_points(pos_of(10), pos_of(10), 16), Vec::<Pos>::new());
        assert_eq!(split_points(pos_of(11), pos_of(10), 16), Vec::<Pos>::new());
    }

    #[test]
    fn the_whole_space_splits_on_the_top_byte() {
        let points = split_points(Pos::MIN, Pos::MAX, 16);
        assert_eq!(points.len(), 15);
        let first = points.first().expect("une borne");
        assert_eq!(first.0.first(), Some(&0x0f));
        assert_eq!(points.last().expect("une borne").0.first(), Some(&0xef));
    }

    proptest! {
        #[test]
        fn splitting_matches_integer_arithmetic(
            lower in any::<u128>(),
            width in 0_u128..u128::MAX,
            parts in 2_u8..=16,
        ) {
            let upper = lower.saturating_add(width);
            let points: Vec<u128> = split_points(pos_of(lower), pos_of(upper), parts)
                .into_iter()
                .map(value_of)
                .collect();
            let step = (upper - lower) / u128::from(parts);
            if upper - lower < 2 {
                prop_assert!(points.is_empty());
            } else if step == 0 {
                let middle = lower + ((upper - lower) >> 1);
                prop_assert_eq!(points, vec![model_shortened(middle, lower)]);
            } else {
                let mut expected: Vec<u128> = Vec::new();
                let mut previous = lower;
                for k in 1..u128::from(parts) {
                    let point = model_shortened(lower + k * step, previous);
                    expected.push(point);
                    previous = point;
                }
                prop_assert_eq!(points, expected);
            }
        }

        #[test]
        fn split_points_are_strictly_inside_and_increasing(
            lower in any::<[u8; POS_LEN]>(),
            upper in any::<[u8; POS_LEN]>(),
            parts in 0_u8..=16,
        ) {
            let (lower, upper) = (Pos(lower), Pos(upper));
            let points = split_points(lower, upper, parts);
            let mut previous = lower;
            for point in points {
                prop_assert!(point > previous);
                prop_assert!(point < upper);
                previous = point;
            }
        }

        #[test]
        fn predecessor_is_the_integer_predecessor(value in 1_u128..) {
            prop_assert_eq!(pos_of(value).pred().map(value_of), Some(value - 1));
        }
    }
}
