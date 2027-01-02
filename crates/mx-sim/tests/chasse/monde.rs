//! Joue un cas dans `mx-sim` et juge les deux propriétés.

use std::collections::{BTreeMap, BTreeSet};
use std::num::{NonZeroU64, NonZeroUsize};

use mx_core::{
    DataClass, EntityName, Hlc, Millis, NodeId, OpId, Operation, Priority, PublicKey, UnixMillis,
};
use mx_crypto::{seal, Ed25519Signer};
use mx_engine::{
    encode_envelope_frame, EngineConfig, LinkId, VerifBudget, VerifBurst, VerifsPerSecond,
};
use mx_ports::{LocalWrite, Signer, Store};
use mx_sim::clock::NodeClock;
use mx_sim::{SimLinkId, Simulation, SimulationSetup, TraceEntry};
use mx_transport_sim::{LinkParams, LinkProfile, Permille};

use crate::tirage::{Contourne, Lien, Pas, Reglage, ENTITES};

/// Durée de la coupure muette : plusieurs envois périodiques s'y perdent.
const COUPURE_MUETTE_MS: u64 = 600_000;

/// Temps laissé après le rétablissement. L'écart le plus long entre deux envois périodiques du
/// moteur est `sync_period_max` (1 h) ; il est atteint après trois envois à `sync_period` (2 min
/// au plus) puis un doublement (4, 8, 16, 32 min), soit environ 1 h. Trois fois ce maximum
/// laissent ensuite au moins un envoi à pleine attente.
fn delai_ms() -> u64 {
    EngineConfig::default().sync_period_max.0 * 3
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(crate) enum Propriete {
    /// Sans échéance due, un `Tick` ne change rien à l'affichage.
    Silence,
    /// Liens levés et temps laissé, tout ce que les droits permettent arrive.
    Arrivee,
    /// Le simulateur ou le moteur a rendu une erreur.
    Erreur,
}

#[derive(Debug)]
pub(crate) struct Echec {
    pub propriete: Propriete,
    pub detail: String,
}

fn erreur(e: impl std::fmt::Display) -> Echec {
    Echec {
        propriete: Propriete::Erreur,
        detail: e.to_string(),
    }
}

fn config(r: &Reglage, noeud: u8) -> EngineConfig {
    let mut c = reglage_moteur(r, noeud);
    if r.sans_seau {
        c.admission.verif_budget = None;
    }
    c
}

fn reglage_moteur(r: &Reglage, noeud: u8) -> EngineConfig {
    if !r.contraint(noeud) {
        return EngineConfig::default();
    }
    let mut c = if r.classe0 {
        EngineConfig::class_0()
    } else {
        EngineConfig::default()
    };
    c.max_recalc_per_tick = r.budget_recalcul.and_then(NonZeroUsize::new);
    c.admission.verif_budget = r.rafale.map(|(rafale, debit)| {
        VerifBudget::new(
            VerifBurst::new(rafale).expect("non nulle"),
            VerifsPerSecond::new(debit).expect("non nul"),
        )
    });
    c.leaf = r.feuille;
    c
}

fn profil(l: Lien, perte_pm: u16) -> (LinkParams, LinkProfile) {
    let profil = NonZeroU64::new(l.debit).map_or_else(LinkProfile::default, |debit| {
        LinkProfile::default().rate_bps(debit)
    });
    let params = LinkParams {
        latency: Millis(l.latence_ms),
        loss: Permille::try_from(perte_pm).expect("au plus 1000"),
    };
    (params, profil)
}

struct Monde<'a> {
    r: &'a Reglage,
    sim: Simulation,
    liens: Vec<(SimLinkId, bool)>,
    /// Clés enrôlées qu'aucun nœud ne porte.
    cles: Vec<Ed25519Signer>,
    revoques: BTreeMap<PublicKey, Hlc>,
    /// Auteur de chaque valeur écrite : toutes sont distinctes.
    auteurs: BTreeMap<Vec<u8>, PublicKey>,
    /// Contenu et auteur des écritures `state` qu'un nœud a acceptées.
    acceptees: BTreeMap<Vec<u8>, PublicKey>,
    /// Écritures antidatées par clé et par entité.
    antidatees: BTreeMap<(PublicKey, EntityName), usize>,
    rang: u64,
    contourne: Contourne,
}

fn nom(entite: u8, etat: bool) -> EntityName {
    let classe = if etat { "state" } else { "obs" };
    format!("/t1/c42/{classe}/track/{entite:04x}")
        .parse()
        .expect("nom conforme")
}

/// Contenu d'une écriture de `valeur` : un `state` est une mutation, une `obs` la valeur même.
fn contenu(entite: &EntityName, valeur: &[u8]) -> Result<Vec<u8>, Echec> {
    if entite.class() == DataClass::State {
        mx_crdt::Mutation::Set(valeur.to_vec())
            .encode()
            .map_err(erreur)
    } else {
        Ok(valeur.to_vec())
    }
}

impl<'a> Monde<'a> {
    fn nouveau(r: &'a Reglage, contourne: Contourne) -> Result<Self, Echec> {
        // Sans droits fins (`AllowAll`) : seule la révocation retire un droit d'écriture.
        let mut plan = SimulationSetup::new(r.graine, r.noeuds.into(), 1).with_fail_closed(false);
        for n in 0..r.noeuds {
            let horloge = NodeClock::identity().with_offset(r.decalage_ms[usize::from(n)]);
            plan = plan
                .with_node_engine_config(n.into(), config(r, n))
                .with_node_clock(n.into(), horloge);
        }
        let sim = Simulation::from_setup(plan)
            .map_err(erreur)?
            .with_periodic_reconciliation();
        let mut monde = Self {
            r,
            sim,
            liens: Vec::new(),
            cles: Vec::new(),
            revoques: BTreeMap::new(),
            auteurs: BTreeMap::new(),
            acceptees: BTreeMap::new(),
            antidatees: BTreeMap::new(),
            rang: 0,
            contourne,
        };
        monde.enrole(r.registre)?;
        for (fils, &l) in (1..).zip(&r.liens) {
            let (params, p) = profil(l, l.perte_pm);
            let id = monde
                .sim
                .connect_with_profiles(l.pere.into(), fils, params, p.clone(), p)
                .map_err(erreur)?;
            monde.liens.push((id, true));
        }
        Ok(monde)
    }

    fn cle(&self, noeud: u8) -> PublicKey {
        self.sim.key(noeud.into()).expect("nœud")
    }

    fn enrole(&mut self, combien: u16) -> Result<(), Echec> {
        for _ in 0..combien {
            self.rang += 1;
            let mut graine = [0x5a; 32];
            graine[..8].copy_from_slice(&self.rang.to_be_bytes());
            let cle = Ed25519Signer::from_seed(graine);
            self.sim.enrol(0, &cle.public_key()).map_err(erreur)?;
            self.cles.push(cle);
        }
        Ok(())
    }

    /// Chaque écriture antidatée est une racine : au-delà de ce que la classe 0 garde par auteur
    /// et par entité, les suivantes ne sont pas écrites, car un nœud les refuserait et un autre
    /// non.
    fn antidate(&mut self, cle: usize, entite: EntityName, recul_s: u16) -> Result<(), Echec> {
        if self.cles.is_empty() {
            return Ok(());
        }
        let cle = &self.cles[cle % self.cles.len()];
        let deja = self
            .antidatees
            .entry((cle.public_key(), entite.clone()))
            .or_default();
        if *deja >= EngineConfig::class_0().max_heads_per_author.get() {
            return Ok(());
        }
        *deja += 1;
        self.rang += 1;
        let valeur = self.rang.to_be_bytes().to_vec();
        let payload = contenu(&entite, &valeur)?;
        self.auteurs.insert(valeur, cle.public_key());
        let ms = self.sim.now().0 - u64::from(recul_s) * 1_000;
        let op = Operation::new(
            entite,
            Vec::<OpId>::new(),
            Hlc::from_raw(ms << 16),
            cle.public_key(),
            Priority::Routine,
            payload,
        )
        .map_err(erreur)?;
        let scelle = seal(&op, cle).map_err(erreur)?;
        let trame = encode_envelope_frame(&scelle, 400).map_err(erreur)?;
        // Un lien que la simulation n'a pas : rien n'est répondu à l'émetteur.
        self.sim
            .inject(0, LinkId(u32::MAX), NodeId([0; 32]), trame)
            .map_err(erreur)
    }

    fn avance(&mut self, ms: u64) -> Result<(), Echec> {
        let fin = UnixMillis(self.sim.now().0 + ms);
        self.sim.run_until(fin).map_err(erreur)
    }

    fn coupe(&mut self, i: usize) -> Result<(), Echec> {
        if self.liens[i].1 {
            self.sim.disconnect_link(self.liens[i].0).map_err(erreur)?;
            self.liens[i].1 = false;
            // `LinkDown` n'est pas daté : l'échéance annoncée peut rester trop tardive jusqu'au
            // prochain événement daté (`Engine::next_deadline`). L'hôte le fournit aussitôt.
            for noeud in [usize::from(self.r.liens[i].pere), i + 1] {
                self.sim.tick(noeud).map_err(erreur)?;
            }
        }
        Ok(())
    }

    fn retablit(&mut self, i: usize, perte_pm: u16) -> Result<(), Echec> {
        if !self.liens[i].1 {
            let (params, p) = profil(self.r.liens[i], perte_pm);
            self.sim
                .reconnect_link_with_profiles(self.liens[i].0, params, p.clone(), p)
                .map_err(erreur)?;
            self.liens[i].1 = true;
        }
        Ok(())
    }

    fn joue(&mut self, pas: Pas) -> Result<(), Echec> {
        match pas {
            Pas::Ecrit {
                noeud,
                entite,
                etat,
                urgent,
                combien,
            } => {
                let cle = self.cle(noeud);
                for _ in 0..combien {
                    self.rang += 1;
                    let valeur = self.rang.to_be_bytes().to_vec();
                    let payload = contenu(&nom(entite, etat), &valeur)?;
                    self.auteurs.insert(valeur, cle);
                    let ecrit = self.sim.write(
                        noeud.into(),
                        LocalWrite {
                            entity: nom(entite, etat),
                            priority: if urgent {
                                Priority::Flash
                            } else {
                                Priority::Routine
                            },
                            payload: payload.clone(),
                        },
                    );
                    if etat && ecrit.is_ok() {
                        self.acceptees.insert(payload, cle);
                    }
                    // Un nœud qui connaît sa propre révocation a le droit d'être refusé.
                    if !self.revoques.contains_key(&cle) {
                        ecrit.map_err(erreur)?;
                    }
                }
            }
            Pas::Enrole { combien } => self.enrole(combien.into())?,
            Pas::Antidate {
                cle,
                entite,
                etat,
                recul_s,
            } => self.antidate(cle.into(), nom(entite, etat), recul_s)?,
            Pas::Revoque { cible, recul_s } => {
                let cle = if cible < self.r.noeuds {
                    Some(self.cle(cible))
                } else {
                    self.cles
                        .get(usize::from(cible - self.r.noeuds))
                        .map(Signer::public_key)
                };
                if let Some(cle) = cle {
                    let ms = self
                        .sim
                        .now()
                        .0
                        .saturating_add_signed(-i64::from(recul_s) * 1_000);
                    let horizon = Hlc::from_raw(ms << 16);
                    self.sim.revoke(0, &cle, horizon).map_err(erreur)?;
                    let garde = self.revoques.entry(cle).or_insert(horizon);
                    *garde = (*garde).min(horizon);
                }
            }
            Pas::Coupe { lien } => self.coupe(lien.into())?,
            Pas::Retablit { lien } => {
                let i = usize::from(lien);
                self.retablit(i, self.r.liens[i].perte_pm)?;
            }
            Pas::Tick { noeud } => self.sim.tick(noeud.into()).map_err(erreur)?,
            Pas::Attend { ms } => {
                self.avance(ms.into())?;
                self.silence()?;
            }
        }
        Ok(())
    }

    fn affichage(&self, noeud: u8) -> BTreeMap<EntityName, Option<Vec<u8>>> {
        (0..ENTITES)
            .flat_map(|e| [nom(e, false), nom(e, true)])
            .map(|n| {
                let vu = self.sim.published_state(noeud.into(), &n);
                (n, vu.map(<[u8]>::to_vec))
            })
            .collect()
    }

    /// Propriété 1. Après `run_until`, aucune échéance n'est due : un `Tick` ne doit rien
    /// changer. Assez de `Tick` pour qu'un recalcul étalé d'une entité par `Tick` aboutisse.
    fn silence(&mut self) -> Result<(), Echec> {
        self.avance(0)?;
        for noeud in 0..self.r.noeuds {
            let mut avant = self.affichage(noeud);
            for _ in 0..2 * u16::from(ENTITES) {
                let marque = self.sim.trace().len();
                self.sim.tick(noeud.into()).map_err(erreur)?;
                let bouge = self.sim.trace()[marque..].iter().any(|t| {
                    matches!(
                        t,
                        TraceEntry::Published { .. } | TraceEntry::Retracted { .. }
                    )
                });
                if !bouge {
                    continue;
                }
                let apres = self.affichage(noeud);
                for (entite, ancien) in &avant {
                    if apres[entite] != *ancien && !self.couvert_par_668(noeud, ancien.as_ref()) {
                        return Err(Echec {
                            propriete: Propriete::Silence,
                            detail: format!(
                                "nœud {noeud} : un Tick que rien n'annonçait change {entite:?}"
                            ),
                        });
                    }
                }
                avant = apres;
            }
        }
        Ok(())
    }

    /// Contournement du défaut ouvert #668 : sur un nœud à recalcul étalé, une valeur d'un auteur
    /// révoqué peut rester affichée sans échéance. Il cache tout défaut qui laisse ainsi une
    /// valeur révoquée affichée sur un tel nœud.
    fn couvert_par_668(&self, noeud: u8, ancien: Option<&Vec<u8>>) -> bool {
        self.contourne.d668
            && self.r.contraint(noeud)
            && self.r.budget_recalcul.is_some()
            && ancien
                .and_then(|v| self.auteurs.get(v))
                .is_some_and(|cle| self.revoques.contains_key(cle))
    }

    /// Liens relevés, puis propriété 2. Deux façons selon la graine : les liens à pertes
    /// coupés puis relevés sans, ce qui remet leur échange à zéro ; ou une coupure muette, sans
    /// `LinkDown` ni `LinkUp`, qui laisse au moteur ce qu'il attendait et aux liens levés leurs
    /// pertes (20 % au plus).
    fn arrivee(&mut self) -> Result<(), Echec> {
        for i in 0..self.liens.len() {
            if !self.r.muette && self.r.liens[i].perte_pm > 0 {
                self.coupe(i)?;
            }
            self.retablit(i, 0)?;
        }
        if self.r.muette {
            self.mets_muets(true)?;
            self.avance(COUPURE_MUETTE_MS)?;
            self.mets_muets(false)?;
        }
        let honnetes: Vec<u8> = (0..self.r.noeuds)
            .filter(|&n| !self.revoques.contains_key(&self.cle(n)))
            .collect();
        // Un nœud révoqué au milieu coupe le réseau en deux : rien n'est alors promis.
        let coupe = honnetes
            .iter()
            .any(|&n| n > 0 && !honnetes.contains(&self.r.liens[usize::from(n) - 1].pere));
        if coupe {
            return Ok(());
        }
        let mut ecoule = 0;
        let mut tranche = 30_000;
        loop {
            self.avance(tranche)?;
            ecoule += tranche;
            match self.manque(&honnetes) {
                None => return Ok(()),
                Some(detail) if ecoule >= delai_ms() => {
                    return Err(Echec {
                        propriete: Propriete::Arrivee,
                        detail,
                    })
                }
                Some(_) => tranche = (ecoule / 2).min(600_000).min(delai_ms() - ecoule),
            }
        }
    }

    fn mets_muets(&mut self, muet: bool) -> Result<(), Echec> {
        for &(id, _) in &self.liens {
            self.sim.set_link_muted(id, muet).map_err(erreur)?;
        }
        Ok(())
    }

    /// Opérations de registre, puis écritures `state` qu'aucune révocation n'écarte, avec leur
    /// contenu.
    fn journal(&self, noeud: u8) -> (BTreeSet<OpId>, BTreeMap<OpId, Vec<u8>>) {
        let store = self.sim.engine(noeud.into()).expect("nœud").store();
        let (mut registre, mut etats) = (BTreeSet::new(), BTreeMap::new());
        for cle in store.sync_keys(None, usize::MAX).expect("journal") {
            let op = store.get(&cle.id).expect("journal").expect("opération");
            let op = op.op();
            if op.id().cell() == "_mx" {
                registre.insert(cle.id);
            } else if op.id().class() == DataClass::State
                && self
                    .revoques
                    .get(&op.author())
                    .is_none_or(|h| op.hlc() <= *h)
            {
                etats.insert(cle.id, op.payload().to_vec());
            }
        }
        (registre, etats)
    }

    fn manque(&self, honnetes: &[u8]) -> Option<String> {
        let journaux: Vec<_> = honnetes.iter().map(|&n| self.journal(n)).collect();
        // Une écriture bloquée derrière plus de 12 retirées n'arrive pas (L-32).
        let bloquees = self
            .sim
            .trace()
            .iter()
            .any(|t| matches!(t, TraceEntry::WriteBlocked { .. }));
        let registre: BTreeSet<OpId> = journaux.iter().flat_map(|j| j.0.clone()).collect();
        let etats: BTreeMap<OpId, Vec<u8>> = journaux.iter().flat_map(|j| j.1.clone()).collect();
        // Une écriture acceptée que plus aucun nœud honnête n'a : les journaux comparés entre eux
        // ne la voient pas. Limites : les `obs`, et les écritures d'un auteur révoqué.
        let tenues: BTreeSet<&Vec<u8>> = etats.values().collect();
        let perdues = self
            .acceptees
            .iter()
            .filter(|(c, a)| !self.revoques.contains_key(a) && !tenues.contains(c))
            .count();
        if perdues > 0 && !bloquees {
            return Some(format!(
                "{perdues} écriture(s) `state` acceptées que plus aucun nœud n'a"
            ));
        }
        for (&n, j) in honnetes.iter().zip(&journaux) {
            if j.0.len() < registre.len() {
                let manque = registre.len() - j.0.len();
                return Some(format!(
                    "nœud {n} : {manque} opération(s) de registre absentes"
                ));
            }
            if j.1.len() < etats.len() && !bloquees {
                let manque = etats.len() - j.1.len();
                return Some(format!("nœud {n} : {manque} écriture(s) `state` absentes"));
            }
        }
        if bloquees {
            return None;
        }
        let premier = self.affichage(*honnetes.first()?);
        honnetes[1..].iter().find_map(|&n| {
            let vu = self.affichage(n);
            premier
                .iter()
                .find(|(entite, valeur)| vu[*entite] != **valeur)
                .map(|(entite, _)| format!("nœud {n} : affiche autre chose pour {entite:?}"))
        })
    }
}

/// Joue `pas` puis juge. Rend la trace d'un cas réussi.
pub(crate) fn joue(
    r: &Reglage,
    pas: &[Pas],
    contourne: Contourne,
) -> Result<Vec<TraceEntry>, Echec> {
    let mut monde = Monde::nouveau(r, contourne)?;
    for &p in pas {
        monde.joue(p)?;
    }
    monde.silence()?;
    monde.arrivee()?;
    Ok(monde.sim.trace().to_vec())
}
