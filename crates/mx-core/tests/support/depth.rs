// Partagé par `#[path]` entre les tests unitaires de profondeur de chaque crate décodant des
// octets reçus : compare le verdict d'un décodeur sous la borne du format et sous la sienne.

use alloc::vec::Vec;
use core::fmt::Debug;

use proptest::prelude::*;

/// Fin de l'élément CBOR qui commence en `at`, et débuts et fins de tous les éléments qu'il
/// contient, lui compris. Ne lit que ce que la forme canonique d'un message valide contient.
fn spans(bytes: &[u8], at: usize, out: &mut Vec<(usize, usize)>) -> usize {
    let (major, info) = (bytes[at] >> 5, bytes[at] & 0x1f);
    let width = match info {
        24..=27 => 1_usize << (info - 24),
        _ => 0,
    };
    let argument = if width == 0 {
        u64::from(info)
    } else {
        bytes[at + 1..=at + width]
            .iter()
            .fold(0, |n, byte| n << 8 | u64::from(*byte))
    };
    let mut end = at + 1 + width;
    match major {
        2 | 3 => end += usize::try_from(argument).expect("longueur d'un message de test"),
        4 | 5 => {
            for _ in 0..argument * u64::from(major - 3) {
                end = spans(bytes, end, out);
            }
        }
        _ => {}
    }
    out.push((at, end));
    end
}

/// `around` conteneurs d'une même forme autour de `item`.
fn wrapped(item: &[u8], shape: u8, around: usize) -> Vec<u8> {
    let (before, after): (&[u8], &[u8]) = match shape {
        0 => (&[0x81], &[]),
        1 => (&[0xa1, 0x00], &[]),
        _ => (&[0xa1], &[0x00]),
    };
    [before.repeat(around), item.to_vec(), after.repeat(around)].concat()
}

#[derive(Debug, Clone)]
enum Change {
    /// L'élément est remplacé par des conteneurs autour d'une feuille.
    Graft(u8, usize, u8),
    /// L'élément est enveloppé de conteneurs.
    Wrap(u8, usize),
    /// Un octet est modifié.
    Flip(u8),
    Truncate,
}

fn change() -> impl Strategy<Value = Change> {
    let around = prop_oneof![0_usize..=8, 26_usize..=34];
    prop_oneof![
        (0..3_u8, around.clone(), 0..5_u8).prop_map(|(s, n, leaf)| Change::Graft(s, n, leaf)),
        (0..3_u8, around).prop_map(|(s, n)| Change::Wrap(s, n)),
        any::<u8>().prop_map(Change::Flip),
        Just(Change::Truncate),
    ]
}

fn apply(bytes: &[u8], at: prop::sample::Index, change: &Change) -> Vec<u8> {
    let mut items = Vec::new();
    spans(bytes, 0, &mut items);
    let (start, end) = items[at.index(items.len())];
    let item = &bytes[start..end];
    let replaced = match change {
        Change::Graft(shape, around, leaf) => {
            let leaf: &[u8] =
                [&[0x00][..], &[0x80], &[0xa0], &[0x41, 0x07], &[0xf6]][usize::from(*leaf)];
            wrapped(leaf, *shape, *around)
        }
        Change::Wrap(shape, around) => wrapped(item, *shape, *around),
        Change::Flip(byte) => {
            let mut out = bytes.to_vec();
            out[start] ^= byte;
            return out;
        }
        Change::Truncate => return bytes[..start].to_vec(),
    };
    [&bytes[..start], &replaced, &bytes[end..]].concat()
}

/// Un des messages valides, intact ou transformé une fois.
pub(crate) fn variants(valid: Vec<Vec<u8>>) -> impl Strategy<Value = Vec<u8>> {
    (
        prop::sample::select(valid),
        any::<prop::sample::Index>(),
        prop_oneof![1 => Just(None), 9 => change().prop_map(Some)],
    )
        .prop_map(|(bytes, at, change)| match change {
            Some(change) => apply(&bytes, at, &change),
            None => bytes,
        })
}

/// Même verdict : même valeur acceptée, ou refus des deux côtés, avec la même erreur sauf si
/// la borne du décodeur a coupé la lecture.
pub(crate) fn same_verdict<T: PartialEq + Debug, E: PartialEq + Debug>(
    format_bound: &Result<T, E>,
    own_bound: &Result<T, E>,
    too_deep: &[E],
) -> Result<(), TestCaseError> {
    match (format_bound, own_bound) {
        (Ok(before), Ok(after)) => prop_assert_eq!(before, after),
        (Err(before), Err(after)) => {
            prop_assert!(
                before == after || too_deep.contains(after),
                "{:?} {:?}",
                before,
                after
            );
        }
        _ => prop_assert!(false, "{:?} {:?}", format_bound, own_bound),
    }
    Ok(())
}
