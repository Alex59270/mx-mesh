//! Réduit une suite de pas qui échoue et écrit le message qui la rejoue.

use crate::monde::{joue, Echec};
use crate::tirage::{cas, Contourne, Pas};

/// Retire des blocs tant que `echoue` reste vrai, de la moitié jusqu'à un seul pas.
pub(crate) fn reduit(mut gardes: Vec<usize>, echoue: impl Fn(&[usize]) -> bool) -> Vec<usize> {
    let mut bloc = (gardes.len() / 2).max(1);
    loop {
        let (mut i, mut change) = (0, false);
        while i < gardes.len() {
            let mut essai = gardes.clone();
            essai.drain(i..(i + bloc).min(gardes.len()));
            if echoue(&essai) {
                gardes = essai;
                change = true;
            } else {
                i += bloc;
            }
        }
        if bloc > 1 {
            bloc /= 2;
        } else if !change {
            return gardes;
        }
    }
}

pub(crate) fn choisis(pas: &[Pas], gardes: &[usize]) -> Vec<Pas> {
    gardes.iter().filter_map(|&i| pas.get(i).copied()).collect()
}

/// Joue la graine ; en cas d'échec, rend la suite réduite (indices des pas gardés).
pub(crate) fn cherche(graine: u64, contourne: Contourne) -> Option<(Vec<usize>, Echec)> {
    let (r, pas) = cas(graine, contourne);
    let echec = joue(&r, &pas, contourne).err()?;
    let gardes = reduit((0..pas.len()).collect(), |g| {
        joue(&r, &choisis(&pas, g), contourne).is_err_and(|e| e.propriete == echec.propriete)
    });
    // La réduction garde la propriété violée, pas forcément le symptôme.
    let origine = echec.detail.clone();
    let mut echec = joue(&r, &choisis(&pas, &gardes), contourne)
        .err()
        .unwrap_or(echec);
    if echec.detail != origine {
        echec.detail = format!("{} (cas d'origine : {origine})", echec.detail);
    }
    Some((gardes, echec))
}

pub(crate) fn message(
    graine: u64,
    contourne: Contourne,
    gardes: &[usize],
    echec: &Echec,
) -> String {
    let (r, pas) = cas(graine, contourne);
    let liste = gardes.iter().map(ToString::to_string).collect::<Vec<_>>();
    let sans = contourne.variable();
    format!(
        "graine {graine} : propriété {:?} : {}\nréglages : {r:?}\npas réduits ({} sur {}) : {:?}\n\
         rejouer : {sans}MX_CHASSE_GRAINE={graine} MX_CHASSE_PAS={} cargo test -p mx-sim \
         --test chasse rejoue -- --nocapture",
        echec.propriete,
        echec.detail,
        gardes.len(),
        pas.len(),
        choisis(&pas, gardes),
        liste.join(","),
    )
}
