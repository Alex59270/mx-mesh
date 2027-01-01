//! Ce qu'une graine décide : les réglages et la suite de pas.

use mx_transport_sim::{Random, SplitMix64};

/// Entités écrites au plus, dans chaque classe.
pub(crate) const ENTITES: u8 = 12;
/// Au-delà de ce nombre d'opérations de registre, un nœud à seau de vérifications peut ne
/// jamais les recevoir toutes (#704).
const REGISTRE_MAX_AVEC_SEAU: u64 = 16;

/// Défauts ouverts que la recherche contourne ; un `false` rend le défaut visible. Chaque champ
/// part avec la correction de son ticket.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Contourne {
    pub d668: bool,
    pub d704: bool,
}

impl Contourne {
    pub(crate) const TOUT: Self = Self {
        d668: true,
        d704: true,
    };

    /// Lit `MX_CHASSE_SANS`, liste des tickets à ne plus contourner.
    pub(crate) fn lu(sans: &str) -> Self {
        let sans: Vec<&str> = sans.split(',').filter(|t| !t.is_empty()).collect();
        assert!(
            sans.iter().all(|t| ["668", "704"].contains(t)),
            "MX_CHASSE_SANS : tickets connus 668 et 704, lu {sans:?}"
        );
        Self {
            d668: !sans.contains(&"668"),
            d704: !sans.contains(&"704"),
        }
    }

    /// La variable qui redonne ce réglage dans une commande, vide si tout est contourné.
    pub(crate) fn variable(self) -> &'static str {
        match (self.d668, self.d704) {
            (true, true) => "",
            (false, true) => "MX_CHASSE_SANS=668 ",
            (true, false) => "MX_CHASSE_SANS=704 ",
            (false, false) => "MX_CHASSE_SANS=668,704 ",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pas {
    /// `noeud` écrit `combien` fois, jamais le nœud 0 : sa clé d'administration ne vaut que
    /// pour le registre.
    Ecrit {
        noeud: u8,
        entite: u8,
        etat: bool,
        urgent: bool,
        combien: u8,
    },
    Enrole {
        combien: u8,
    },
    /// Le nœud 0 reçoit une écriture d'une clé enrôlée sans nœud, datée `recul_s` avant
    /// maintenant : ce qu'un moteur honnête ne fait pas, et qu'une clé capturée peut faire.
    Antidate {
        cle: u8,
        entite: u8,
        etat: bool,
        recul_s: u16,
    },
    /// Révoque un nœud (`cible < noeuds`) ou une clé enrôlée, horizon `recul_s` avant
    /// maintenant (négatif : après).
    Revoque {
        cible: u8,
        recul_s: i16,
    },
    Coupe {
        lien: u8,
    },
    Retablit {
        lien: u8,
    },
    /// Un `Tick` de l'hôte, sans que le temps avance.
    Tick {
        noeud: u8,
    },
    Attend {
        ms: u32,
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Lien {
    /// Le lien relie ce nœud à un nœud de numéro supérieur.
    pub pere: u8,
    /// 0 : débit illimité.
    pub debit: u64,
    pub latence_ms: u64,
    pub perte_pm: u16,
}

#[derive(Debug, Clone)]
pub(crate) struct Reglage {
    pub graine: u64,
    pub noeuds: u8,
    /// Profil de classe 0 comme base des nœuds contraints, sinon le défaut.
    pub classe0: bool,
    /// Les réglages contraints valent pour tous les nœuds, sinon pour le dernier seul.
    pub partout: bool,
    pub budget_recalcul: Option<usize>,
    /// Rafale et vérifications par seconde.
    pub rafale: Option<(u32, u32)>,
    pub feuille: bool,
    /// Clés enrôlées avant la levée des liens.
    pub registre: u16,
    /// Contournement de #704 : aucun nœud n'a de seau de vérifications.
    pub sans_seau: bool,
    /// Avant le jugement, une coupure muette et les liens levés gardés tels quels ; sinon tout
    /// lien à pertes est coupé puis relevé sans pertes.
    pub muette: bool,
    pub liens: Vec<Lien>,
    /// Décalage de l'horloge murale de chaque nœud.
    pub decalage_ms: Vec<i64>,
}

impl Reglage {
    pub(crate) fn contraint(&self, noeud: u8) -> bool {
        self.partout || noeud + 1 == self.noeuds
    }
}

struct Source(SplitMix64);

impl Source {
    fn tire(&mut self, n: u64) -> u64 {
        self.0.next_u64() % n.max(1)
    }

    fn petit(&mut self, n: u8) -> u8 {
        u8::try_from(self.tire(n.into())).expect("borné par n")
    }

    fn parmi<T: Copy>(&mut self, choix: &[T]) -> T {
        let i = self.tire(choix.len() as u64);
        choix[usize::try_from(i).expect("borné par la longueur")]
    }
}

/// Réglages et pas de `graine`. `contourne.d704` écarte le défaut ouvert #704 : au-delà de
/// [`REGISTRE_MAX_AVEC_SEAU`] opérations de registre, aucun nœud n'a de seau, réglage par défaut
/// compris. Cela cache tout défaut qui demande à la fois un seau et un grand registre.
pub(crate) fn cas(graine: u64, contourne: Contourne) -> (Reglage, Vec<Pas>) {
    let mut s = Source(SplitMix64::new(graine));
    let noeuds = 2 + s.petit(3);
    let debit = s.parmi(&[0, 9_600, 50_000, 250_000, 1_000_000]);
    let latence_ms = s.parmi(&[0, 0, 5, 500]);
    let perte_pm = s.parmi(&[0, 0, 100, 200]);
    // Le dernier nœud n'est jamais un père : une feuille ne relaie pas.
    let liens = (1..noeuds)
        .map(|n| Lien {
            pere: s.petit(n),
            debit,
            latence_ms,
            perte_pm,
        })
        .collect();
    let mut r = Reglage {
        graine,
        noeuds,
        classe0: s.tire(2) == 0,
        partout: s.tire(2) == 0,
        budget_recalcul: s.parmi(&[None, Some(1), Some(2), Some(8)]),
        rafale: s.parmi(&[None, Some((3, 33)), Some((3, 33)), Some((256, 10_000))]),
        feuille: s.tire(3) == 0,
        registre: s.parmi(&[0, 2, 8, 8, 16, 50, 200]),
        sans_seau: false,
        muette: false,
        liens,
        decalage_ms: vec![0; noeuds.into()],
    };
    if s.tire(4) == 0 {
        r.decalage_ms
            .fill_with(|| s.parmi(&[0, 5_000, -60_000, -3_600_000]));
    }
    if r.partout {
        r.feuille = false;
    }
    // Peu d'entités, et les écritures de plusieurs nœuds se posent les unes sur les autres.
    let entites = s.parmi(&[1, 2, 4, ENTITES]);
    // Des sortes de pas absentes ou pondérées au hasard : un essaim atteint des états qu'un
    // tirage uniforme dilue.
    let mut poids: [u64; 8] = std::array::from_fn(|_| s.parmi(&[0, 1, 3, 9]));
    poids[0] = poids[0].max(1);
    let total: u64 = poids.iter().sum();
    let pas = (0..1 + s.tire(40))
        .map(|_| {
            let mut x = s.tire(total);
            let mut sorte = 0;
            while x >= poids[sorte] {
                x -= poids[sorte];
                sorte += 1;
            }
            match sorte {
                0 => Pas::Ecrit {
                    noeud: 1 + s.petit(noeuds - 1),
                    entite: s.petit(entites),
                    etat: s.tire(2) == 0,
                    urgent: s.tire(4) == 0,
                    combien: 1 + s.petit(8),
                },
                1 => Pas::Enrole {
                    combien: 1 + s.petit(8),
                },
                2 => Pas::Revoque {
                    // Une fois sur deux un nœud qui écrit, sinon une clé du harnais.
                    cible: if s.tire(2) == 0 {
                        1 + s.petit(noeuds - 1)
                    } else {
                        noeuds + s.petit(4)
                    },
                    recul_s: s.parmi(&[-60, 0, 1, 60, 600, 3_600]),
                },
                3 => Pas::Coupe {
                    lien: s.petit(noeuds - 1),
                },
                4 => Pas::Retablit {
                    lien: s.petit(noeuds - 1),
                },
                5 => Pas::Tick {
                    noeud: s.petit(noeuds),
                },
                6 => Pas::Antidate {
                    cle: s.petit(4),
                    entite: s.petit(entites),
                    etat: s.tire(2) == 0,
                    recul_s: s.parmi(&[0, 1, 10, 60, 600]),
                },
                _ => Pas::Attend {
                    ms: s.parmi(&[1, 10, 1_000, 10_000, 60_000, 600_000]),
                },
            }
        })
        .collect::<Vec<_>>();
    // Enrôlements initiaux des nœuds, clés enrôlées d'avance, puis pas.
    let registre = u64::from(noeuds - 1)
        + u64::from(r.registre)
        + pas
            .iter()
            .map(|p| match p {
                Pas::Enrole { combien } => u64::from(*combien),
                Pas::Revoque { .. } => 1,
                _ => 0,
            })
            .sum::<u64>();
    r.sans_seau = contourne.d704 && registre > REGISTRE_MAX_AVEC_SEAU;
    // Tiré en dernier : réglages et pas n'en dépendent pas.
    r.muette = s.tire(2) == 0;
    (r, pas)
}
