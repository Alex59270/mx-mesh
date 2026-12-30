//! Les critères de l'exemple, un essai chacun. Linux : l'aléa vient de `/dev/urandom`.

use std::collections::BTreeSet;
use std::path::Path;

use matrix::mx_core::{NodeId, PublicKey};
use matrix::ports::Store;
use mx_store_redb::RedbStore;

use crate::banc::{Banc, Fil, PERIODE_MS, SANS_LIMITE};
use crate::noeud::Trace;
use crate::reseau::{Resultat, THEATRE};

const TRACE: Trace = Trace {
    positions_par_segment: 50,
    anneau: 240,
};

#[test]
fn after_a_cut_the_station_has_every_alert_and_each_current_position() -> Resultat<()> {
    let mut banc = Banc::new("alertes", SANS_LIMITE, TRACE)?;
    banc.avancer(2_000)?;
    banc.coupe.set(true);
    for i in 0..3 {
        let t = banc.heure();
        banc.engin_mut(0).alerte(t, "obstacle")?;
        banc.engin_mut(1).alerte(t, "batterie")?;
        banc.avancer(1_000 + i * 100)?;
    }
    assert!(banc.poste().vue().alertes.is_empty(), "le lien est coupé");
    banc.retour()?;
    banc.avancer(1_000)?;
    let vue = banc.poste().vue();
    assert_eq!(vue.alertes.len(), 6, "{:?}", vue.alertes);
    for engin in ["a", "b"] {
        let age = banc.heure() - vue.positions[engin].t;
        assert!(age <= 500, "position de {engin} vieille de {age} ms");
    }
    Ok(())
}

#[test]
fn an_engine_restarted_during_the_cut_loses_no_recorded_alert() -> Resultat<()> {
    let mut banc = Banc::new("redemarrage", SANS_LIMITE, TRACE)?;
    banc.avancer(2_000)?;
    banc.coupe.set(true);
    let t = banc.heure();
    banc.engin_mut(0).alerte(t, "obstacle")?;
    // Le pas qui écrit l'alerte la valide ; l'engin s'éteint ensuite sans arrêt propre.
    banc.avancer(20)?;
    banc.engins[0] = None;
    banc.avancer(2_000)?;
    banc.engins[0] = Some(banc.engin(0)?);
    banc.avancer(2_000)?;
    banc.retour()?;
    banc.avancer(1_000)?;
    let alertes = banc.poste().vue().alertes.clone();
    assert_eq!(alertes, [format!("a-{t}")].into(), "{alertes:?}");
    Ok(())
}

/// Ce qu'une coupure de 10 min à 10 Hz devient sur `fil`.
#[derive(Debug)]
struct Mesure {
    emises: usize,
    rendues: usize,
    /// Après le retour, jusqu'à la première position courante de moins de 5 s.
    fraiche_ms: u64,
    /// Pire âge de la position courante ensuite.
    pire_age_ms: u64,
    /// Après le retour, jusqu'à la dernière position de la coupure.
    rattrapage_ms: Option<u64>,
    /// Octets mis sur les fils des deux engins après le retour : vers le poste, puis depuis lui.
    octets: [u64; 2],
}

fn coupure_de_dix_minutes(nom: &str, fil: Fil) -> Resultat<Mesure> {
    coupure_avec(nom, fil, TRACE)
}

fn coupure_avec(nom: &str, fil: Fil, trace: Trace) -> Resultat<Mesure> {
    let mut banc = Banc::new(nom, fil, trace)?;
    banc.avancer(5_000)?;
    banc.coupe.set(true);
    let debut = banc.heure();
    banc.avancer(600_000)?;
    let fin = banc.heure();
    let pendant = |t: u64| t > debut && t <= fin;
    let emises = 2 * (fin - debut) / PERIODE_MS;
    banc.retour()?;
    let (mut fraiche_ms, mut pire_age_ms, mut rattrapage_ms) = (None, 0, None);
    let mut rendues = 0;
    let avant = banc.octets();
    for _ in 0..1_500 {
        banc.avancer(100)?;
        let ecoule = banc.heure() - fin;
        let vue = banc.poste().vue();
        let age = ["a", "b"]
            .iter()
            .map(|engin| banc.heure() - vue.positions[*engin].t)
            .max()
            .unwrap_or(u64::MAX);
        if age < 5_000 {
            fraiche_ms.get_or_insert(ecoule);
        }
        if fraiche_ms.is_some() {
            pire_age_ms = pire_age_ms.max(age);
        }
        let vues = vue.trace.iter().filter(|(_, t)| pendant(*t)).count();
        if vues > rendues {
            rendues = vues;
            rattrapage_ms = Some(ecoule);
        }
    }
    let mesure = Mesure {
        emises: usize::try_from(emises)?,
        rendues,
        fraiche_ms: fraiche_ms.unwrap_or(u64::MAX),
        pire_age_ms,
        rattrapage_ms,
        octets: [0, 1].map(|sens| banc.octets()[sens] - avant[sens]),
    };
    println!("{nom} {fil:?} : {mesure:?}");
    Ok(mesure)
}

fn verifier(mesure: &Mesure) {
    assert!(mesure.rendues * 100 >= mesure.emises * 99, "{mesure:?}");
    assert!(mesure.fraiche_ms <= 5_000, "{mesure:?}");
    assert!(mesure.pire_age_ms <= 5_000, "{mesure:?}");
}

#[test]
fn a_restarted_engine_writes_after_the_segments_of_its_journal() -> Resultat<()> {
    let mut banc = Banc::new("numeros", SANS_LIMITE, TRACE)?;
    banc.avancer(2_000)?;
    banc.coupe.set(true);
    let debut = banc.heure();
    banc.avancer(12_000)?;
    let arret = banc.heure();
    banc.eteindre(0)?;
    banc.avancer(1_000)?;
    banc.engins[0] = Some(banc.engin(0)?);
    banc.avancer(12_000)?;
    banc.retour()?;
    banc.avancer(5_000)?;
    let vue = banc.poste().vue();
    let avant = vue
        .trace
        .iter()
        .filter(|(engin, t)| engin == "a" && *t > debut && *t <= arret)
        .count();
    assert_eq!(avant, usize::try_from((arret - debut) / PERIODE_MS)?);
    Ok(())
}

/// Noms de trace que garde le journal `journal`, par les seules API du journal.
fn segments_au_journal(journal: &Path, noeud: NodeId) -> Resultat<usize> {
    let store = RedbStore::open(journal, THEATRE, PublicKey(noeud.0))?;
    let mut noms = BTreeSet::new();
    let mut apres = None;
    loop {
        let page = store.sync_keys(apres.as_ref(), 256)?;
        let Some(derniere) = page.last().copied() else {
            return Ok(noms.len());
        };
        for cle in page {
            if let Some(op) = store.get(&cle.id)? {
                let nom = op.op().id().as_str().to_owned();
                if nom.starts_with("/t1/c42/obs/trace/a-") {
                    noms.insert(nom);
                }
            }
        }
        apres = Some(derniere);
    }
}

#[test]
fn after_two_turns_the_journals_keep_no_more_segments_than_the_ring() -> Resultat<()> {
    // L'anneau de l'exemple, avec des segments de 0,5 s pour en faire deux tours en 4 min.
    let court = Trace {
        positions_par_segment: 5,
        ..TRACE
    };
    let mut banc = Banc::new("anneau", SANS_LIMITE, court)?;
    banc.avancer(2 * court.anneau * 500 + 5_000)?;
    let [a, poste] = [&banc.flotte.engins[0], &banc.flotte.poste].map(Clone::clone);
    banc.eteindre(0)?;
    banc.poste = None;
    for moi in [a, poste] {
        let noms = segments_au_journal(&moi.journal, moi.id)?;
        assert_eq!(
            noms,
            usize::try_from(court.anneau)?,
            "journal de {}",
            moi.nom
        );
    }
    Ok(())
}

#[test]
fn the_real_run_over_udp_keeps_alerts_and_positions_through_a_cut_and_a_restart() -> Resultat<()> {
    let dir = std::env::temp_dir().join(format!("mx-engins-{}-reel", std::process::id()));
    let bilan = crate::demo::jouer(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    let bilan = bilan?;
    println!("{bilan}");
    assert_eq!(bilan.alertes, [2, 2], "{bilan}");
    assert!(bilan.age_ms.iter().all(|age| *age < 2_000), "{bilan}");
    let [rendues, emises] = bilan.trace;
    // L'engin redémarré perd au plus ce qu'il n'avait pas encore mis sur disque.
    assert!(emises >= 40 && rendues * 3 >= emises * 2, "{bilan}");
    assert_eq!(bilan.refus, 0, "{bilan}");
    Ok(())
}

fn radio(kbits: u64) -> Fil {
    Fil {
        bits_par_seconde: kbits * 1_000,
        latence_ms: 20,
    }
}

#[test]
fn ten_minutes_of_positions_come_back_at_384_kbits_without_delaying_the_current_one() -> Resultat<()>
{
    verifier(&coupure_de_dix_minutes("trace384", radio(384))?);
    Ok(())
}

#[test]
fn ten_minutes_of_positions_come_back_at_512_kbits_without_delaying_the_current_one() -> Resultat<()>
{
    verifier(&coupure_de_dix_minutes("trace512", radio(512))?);
    Ok(())
}

/// Limite connue, figée : un progrès fera échouer cet essai, et le guide sera à reprendre.
#[test]
fn at_256_kbits_the_trace_still_delays_the_current_position_more_than_5_s() -> Resultat<()> {
    let mesure = coupure_de_dix_minutes("limite256", radio(256))?;
    assert!(mesure.rendues * 100 >= mesure.emises * 99, "{mesure:?}");
    assert!(mesure.pire_age_ms > 5_000, "{mesure:?}");
    Ok(())
}

/// La table du guide d'intégration, avec et sans trace.
#[test]
#[ignore = "mesure : à lancer à la main avec --ignored --nocapture"]
fn print_the_delay_table_from_64_to_512_kbits() -> Resultat<()> {
    let sans_trace = Trace {
        positions_par_segment: usize::MAX,
        ..TRACE
    };
    for kbits in [64, 128, 256, 384, 512, 64_000] {
        for (nom, trace) in [("avec", TRACE), ("sans", sans_trace)] {
            let mesure = coupure_avec(&format!("table{kbits}-{nom}"), radio(kbits), trace)?;
            let Mesure {
                rendues,
                emises,
                pire_age_ms,
                rattrapage_ms,
                octets: [vers, depuis],
                ..
            } = mesure;
            println!(
                "{kbits} kbit/s, {nom} trace : {rendues}/{emises}, pire âge {pire_age_ms} ms, \
                 rattrapage {rattrapage_ms:?} ms, octets vers le poste {vers}, depuis {depuis}"
            );
        }
    }
    Ok(())
}
