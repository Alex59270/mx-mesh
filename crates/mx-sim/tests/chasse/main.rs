//! Recherche au hasard : réglages et pas tirés par graine, deux propriétés générales.
//!
//! En CI, des graines fixes, nommées par les essais. Plus longtemps, à la main :
//! `MX_CHASSE_SECONDES=600 cargo test --release -p mx-sim --test chasse longue -- --nocapture`
//! (`MX_CHASSE_DEPART` : première graine). `MX_CHASSE_SANS=668,704` rend visibles les
//! défauts ouverts nommés.
//!
//! Limites : un moteur qui cesserait d'envoyer le registre `_mx` après trois envois n'est pas
//! vu. Sur cinq anciens défauts remis dans le code, un prototype de cette recherche n'en
//! retrouvait qu'un, et elle ne voit pas ce qui ralentit sans bloquer dans le temps laissé.

mod monde;
mod reduction;
mod tirage;

use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use monde::{joue, Propriete};
use reduction::{cherche, choisis, message};
use tirage::{cas, Contourne};

fn variable<T: std::str::FromStr>(nom: &str) -> Option<T> {
    std::env::var(nom).ok().map(|v| {
        v.parse()
            .unwrap_or_else(|_| panic!("{nom} illisible : {v}"))
    })
}

fn contourne() -> Contourne {
    Contourne::lu(&std::env::var("MX_CHASSE_SANS").unwrap_or_default())
}

fn verifie(graine: u64) {
    if let Some((gardes, echec)) = cherche(graine, contourne()) {
        panic!("{}", message(graine, contourne(), &gardes, &echec));
    }
}

macro_rules! graines {
    ($($nom:ident: $plage:expr),*) => {$(
        #[test]
        fn $nom() {
            $plage.for_each(verifie);
        }
    )*};
}

graines! {
    graines_0000_0199: (0..200),
    graines_0200_0399: (200..400),
    graines_0400_0599: (400..600),
    graines_0600_0799: (600..800),
    graines_0800_0999: (800..1_000),
    graines_1000_1199: (1_000..1_200)
}

/// La graine échoue sans le contournement de `ticket`, passe avec, et sa suite réduite échoue
/// encore sans être plus longue. Quand le ticket est corrigé, cet essai échoue : il part alors avec
/// le contournement.
fn retrouve(ticket: &str, graine: u64, propriete: Propriete) {
    let sans = Contourne::lu(ticket);
    let (gardes, echec) = cherche(graine, sans).expect("le défaut est retrouvé");
    assert_eq!(echec.propriete, propriete, "{}", echec.detail);
    let (r, pas) = cas(graine, sans);
    assert!(gardes.len() <= pas.len());
    let rejoue = joue(&r, &choisis(&pas, &gardes), sans).map(|_| ());
    assert_eq!(rejoue.map_err(|e| e.propriete), Err(propriete));
    verifie(graine);
}

#[test]
fn la_propriete_1_retrouve_668() {
    retrouve("668", 8_082, Propriete::Silence);
}

#[test]
fn la_propriete_2_retrouve_704() {
    retrouve("704", 0, Propriete::Arrivee);
}

/// Graines qui échouaient quand le receveur ne gardait plus une écriture retirée (#521).
#[test]
fn graines_de_521() {
    for graine in [1_137, 14_907, 21_903] {
        let (r, pas) = cas(graine, Contourne::TOUT);
        if let Err(echec) = joue(&r, &pas, Contourne::TOUT) {
            panic!("graine {graine} : {}", echec.detail);
        }
    }
}

#[test]
fn le_meme_tirage_donne_deux_fois_la_meme_trace() {
    for graine in 0..20 {
        let trace = || {
            let (r, pas) = cas(graine, Contourne::TOUT);
            joue(&r, &pas, Contourne::TOUT).map_err(|e| e.detail)
        };
        assert_eq!(trace(), trace(), "graine {graine}");
    }
}

#[test]
fn longue() {
    let Some(secondes) = variable::<u64>("MX_CHASSE_SECONDES") else {
        return;
    };
    let suivante = AtomicU64::new(variable("MX_CHASSE_DEPART").unwrap_or(0));
    let debut = Instant::now();
    let coeurs = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    thread::scope(|portee| {
        for _ in 0..coeurs {
            portee.spawn(|| {
                while debut.elapsed() < Duration::from_secs(secondes) {
                    let graine = suivante.fetch_add(1, Ordering::Relaxed);
                    if let Some((gardes, echec)) = cherche(graine, contourne()) {
                        eprintln!(
                            "après {:.1} s : {}",
                            debut.elapsed().as_secs_f64(),
                            message(graine, contourne(), &gardes, &echec)
                        );
                    }
                }
            });
        }
    });
    eprintln!("graines essayées jusqu'à {}", suivante.into_inner());
}

#[test]
fn rejoue() {
    let Some(graine) = variable::<u64>("MX_CHASSE_GRAINE") else {
        return;
    };
    let (r, pas) = cas(graine, contourne());
    let gardes: Vec<usize> = match std::env::var("MX_CHASSE_PAS") {
        Ok(liste) => liste
            .split(',')
            .filter(|i| !i.is_empty())
            .map(|i| i.parse().expect("indice"))
            .collect(),
        Err(_) => (0..pas.len()).collect(),
    };
    eprintln!("réglages : {r:?}\npas : {:?}", choisis(&pas, &gardes));
    if let Err(echec) = joue(&r, &choisis(&pas, &gardes), contourne()) {
        panic!("{}", message(graine, contourne(), &gardes, &echec));
    }
}
