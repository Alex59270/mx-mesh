//! La démonstration : la flotte sur de vraies sockets UDP en boucle locale, quelques secondes,
//! avec une coupure, un engin redémarré pendant elle, puis le retour du lien.

use std::cell::Cell;
use std::fmt;
use std::net::{SocketAddr, UdpSocket};
use std::path::Path;
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use matrix::mx_core::{Millis, NodeId, UnixMillis};
use matrix::HostTime;
use mx_crypto_link::XChaChaPskLink;
use mx_transport_udp::UdpTransport;

use crate::noeud::{Noeud, Position, Trace};
use crate::reseau::{Coupable, Flotte, Identite, Liens, Resultat};

/// Segments d'une seconde, au lieu des cinq d'un usage réel, pour qu'il en passe quelques-uns.
const TRACE: Trace = Trace {
    positions_par_segment: 10,
    anneau: 240,
};

/// Instants de la démonstration, en millisecondes depuis son départ.
const COUPURE: u64 = 1_500;
const ALERTES: u64 = 2_000;
const ARRET: u64 = 2_500;
const REPRISE: u64 = 3_000;
const RETOUR: u64 = 4_000;
const FIN: u64 = 6_000;

type NoeudUdp = Noeud<Liens<Coupable<XChaChaPskLink<UdpTransport>>>>;

/// Ce que le poste a à la fin.
#[derive(Debug, Default)]
pub(crate) struct Bilan {
    /// Alertes au poste, et alertes émises pendant la coupure.
    pub(crate) alertes: [usize; 2],
    /// Positions de la coupure rendues par la trace, et positions mesurées pendant elle.
    pub(crate) trace: [usize; 2],
    /// Âge de la position courante de chaque engin au poste, en millisecondes.
    pub(crate) age_ms: [u64; 2],
    pub(crate) refus: usize,
}

impl fmt::Display for Bilan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [[alertes, emises], [rendues, mesurees]] = [self.alertes, self.trace];
        let [a, b] = self.age_ms;
        writeln!(f, "alertes de la coupure au poste : {alertes} sur {emises}")?;
        writeln!(
            f,
            "âge de la position courante au poste : a {a} ms, b {b} ms"
        )?;
        writeln!(
            f,
            "trace de la coupure au poste : {rendues} positions sur {mesurees}"
        )?;
        write!(f, "écritures refusées : {}", self.refus)
    }
}

/// Une paire de sockets par lien : côté engin, côté poste.
struct Sockets {
    engin: SocketAddr,
    poste: SocketAddr,
}

fn lien_udp(
    flotte: &Flotte,
    engin: usize,
    (local, ecoute): (NodeId, UdpSocket),
    (voisin, distante): (NodeId, SocketAddr),
    coupe: &Rc<Cell<bool>>,
) -> Resultat<Coupable<XChaChaPskLink<UdpTransport>>> {
    let udp = UdpTransport::from_socket(ecoute, distante, voisin)?;
    Ok(Coupable {
        lien: flotte.chiffrer(engin, local, voisin, udp)?,
        coupe: coupe.clone(),
    })
}

fn noeud(
    flotte: &Flotte,
    moi: &Identite,
    liens: Liens<Coupable<XChaChaPskLink<UdpTransport>>>,
) -> Resultat<NoeudUdp> {
    let voisins = liens.voisins();
    Noeud::assembler(flotte, moi, liens, &voisins, TRACE)
}

fn unix_ms() -> Resultat<u64> {
    let depuis = SystemTime::now().duration_since(UNIX_EPOCH)?;
    Ok(u64::try_from(depuis.as_millis())?)
}

/// Joue la démonstration dans `dir`, qui reçoit les clés et les journaux.
pub(crate) fn jouer(dir: &Path) -> Resultat<Bilan> {
    std::fs::create_dir_all(dir)?;
    let flotte = Flotte::provisionner(dir, unix_ms()?)?;
    let coupe: Rc<Cell<bool>> = Rc::default();
    let poste_id = flotte.poste.id;

    let mut adresses = Vec::new();
    let mut liens_engins = Vec::new();
    let mut liens_poste = Vec::new();
    for (i, moi) in flotte.engins.iter().enumerate() {
        let cote_engin = UdpSocket::bind("127.0.0.1:0")?;
        let cote_poste = UdpSocket::bind("127.0.0.1:0")?;
        let sockets = Sockets {
            engin: cote_engin.local_addr()?,
            poste: cote_poste.local_addr()?,
        };
        let engin = lien_udp(
            &flotte,
            i,
            (moi.id, cote_engin),
            (poste_id, sockets.poste),
            &coupe,
        )?;
        let poste = lien_udp(
            &flotte,
            i,
            (poste_id, cote_poste),
            (moi.id, sockets.engin),
            &coupe,
        )?;
        liens_engins.push(noeud(&flotte, moi, Liens::new(vec![(poste_id, engin)]))?);
        liens_poste.push((moi.id, poste));
        adresses.push(sockets);
    }
    let mut engins: Vec<Option<NoeudUdp>> = liens_engins.into_iter().map(Some).collect();
    let mut poste = noeud(&flotte, &flotte.poste, Liens::new(liens_poste))?;

    let depart = Instant::now();
    let (mut prochaine_mesure, mut dates_coupure) = (0, Vec::new());
    let (mut alertes, mut arretes, mut repris, mut revenu) = (Vec::new(), false, false, false);
    loop {
        let ms = u64::try_from(depart.elapsed().as_millis())?;
        if ms >= FIN {
            break;
        }
        let maintenant = HostTime::new(UnixMillis(unix_ms()?), Millis(ms));
        coupe.set((COUPURE..RETOUR).contains(&ms));
        if ms >= ALERTES && alertes.is_empty() {
            for (engin, texte) in engins.iter_mut().flatten().zip(["obstacle", "batterie"]) {
                engin.alerte(maintenant.unix.0, texte)?;
                alertes.push(maintenant.unix.0);
            }
        }
        if ms >= ARRET && !arretes {
            // Sans arrêt propre, comme une coupure de courant : le segment en cours est perdu.
            engins[1] = None;
            arretes = true;
        }
        if ms >= REPRISE && !repris {
            let moi = &flotte.engins[1];
            let ecoute = UdpSocket::bind(adresses[1].engin)?;
            let lien = lien_udp(
                &flotte,
                1,
                (moi.id, ecoute),
                (poste_id, adresses[1].poste),
                &coupe,
            )?;
            engins[1] = Some(noeud(&flotte, moi, Liens::new(vec![(poste_id, lien)]))?);
            repris = true;
        }
        if ms >= RETOUR && !revenu {
            // mx ne détecte pas le retour d'un lien : c'est à l'hôte de le dire.
            for (engin, moi) in engins.iter_mut().zip(&flotte.engins) {
                if let Some(engin) = engin {
                    engin.lien_revenu(poste_id)?;
                }
                poste.lien_revenu(moi.id)?;
            }
            revenu = true;
        }
        if ms >= prochaine_mesure {
            prochaine_mesure += 100;
            for engin in engins.iter_mut().flatten() {
                engin.position(Position {
                    t: maintenant.unix.0,
                    lat: 488_566_000,
                    lon: 23_522_000,
                })?;
                if coupe.get() {
                    dates_coupure.push((engin.nom(), maintenant.unix.0));
                }
            }
        }
        for n in engins.iter_mut().flatten().chain([&mut poste]) {
            n.pas(maintenant)?;
        }
        thread::sleep(Duration::from_millis(5));
    }

    let maintenant = unix_ms()?;
    // Arrêt propre : chaque engin écrit son segment en cours et valide son journal.
    let fin = HostTime::new(UnixMillis(maintenant), Millis(FIN));
    for engin in engins.iter_mut().flatten() {
        engin.arreter(fin)?;
    }
    let vue = poste.vue();
    let recues = alertes
        .iter()
        .zip(&flotte.engins)
        .filter(|(t, moi)| vue.alertes.contains(&format!("{}-{t}", moi.nom)))
        .count();
    let rendues = dates_coupure
        .iter()
        .filter(|(nom, t)| vue.trace.contains(&((*nom).to_owned(), *t)))
        .count();
    let age = |nom| {
        vue.positions
            .get(nom)
            .map_or(u64::MAX, |p| maintenant.saturating_sub(p.t))
    };
    Ok(Bilan {
        alertes: [recues, alertes.len()],
        trace: [rendues, dates_coupure.len()],
        age_ms: [age("a"), age("b")],
        refus: poste.refus + engins.iter().flatten().map(|n| n.refus).sum::<usize>(),
    })
}
