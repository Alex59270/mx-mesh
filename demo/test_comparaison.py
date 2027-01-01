"""Essais de la comparaison avec et sans mx : relais honnête, bilan et liens des cas sans mx."""

import os
import unittest

import bilan
import passerelle
import test_demo
import test_liens


def heure(seconde):
    return f"2027-01-01T00:00:{seconde:02d}.000Z"


class Memoire(unittest.TestCase):
    def setUp(self):
        self.memoire = passerelle.Memoire()
        self.memoire.ouvrir("a")
        self.memoire.ouvrir("d")

    def test_modifie_des_deux_cotes_la_plus_recente_gagne_partout_une_seule_fois(self):
        self.memoire.noter("a", "u", heure(1), b"de-a")
        self.assertEqual(self.memoire.a_envoyer("a"), [])
        self.assertEqual(self.memoire.a_envoyer("d"), [b"de-a"])
        self.memoire.noter("d", "u", heure(2), b"de-d")
        self.assertEqual(self.memoire.a_envoyer("a"), [b"de-d"])
        self.assertEqual(self.memoire.a_envoyer("d"), [])

    def test_une_version_ancienne_recue_apres_est_corrigee(self):
        self.memoire.noter("d", "u", heure(2), b"de-d")
        self.memoire.noter("a", "u", heure(1), b"de-a")
        self.assertEqual(self.memoire.a_envoyer("a"), [b"de-d"])

    def test_reconnexion_renvoie_ce_que_le_cote_n_a_pas_rendu(self):
        self.memoire.noter("a", "u", heure(1), b"u1")
        self.memoire.noter("a", "v", heure(1), b"v1")
        self.memoire.a_envoyer("d")  # perdu : le lien était déjà coupé
        self.memoire.ouvrir("d")
        self.memoire.noter("d", "v", heure(1), b"v1")  # `taky` ne rend que v
        self.assertEqual(self.memoire.a_envoyer("d"), [b"u1"])


def passage(cas, tour=1, **champs):
    valeurs = dict(cas=cas, tour=tour, coupure=100, m55=0, m180=0, retour="3.0", repere="oui",
                   octets=1000, octets_liens=4000, charge_max="2.0", memoire_min=9000)  # fmt: skip
    valeurs.update(champs)
    return " ".join(f"{k}={v}" for k, v in valeurs.items() if v is not None)


def serie(n=2, **champs):
    return [passage(cas, tour, **champs) for tour in range(n) for cas in bilan.CAS]


class Bilan(unittest.TestCase):
    def test_tableau_mediane_et_etendue(self):
        lignes = serie(3)
        lignes[0] = passage("S1", 0, m180=3, retour="jamais", repere="non", octets=10)
        texte, code = bilan.bilan(lignes, 3)
        self.assertEqual(code, 0, texte)
        self.assertIn("| Manquants 180 s après le retour | 0 (de 0 à 3) | 0 | 0 |", texte)
        self.assertIn("jamais 1 sur 3", texte)
        self.assertIn("identique 2 sur 3", texte)

    def test_un_cas_ou_un_passage_absent_est_une_erreur(self):
        sans_s2 = [ligne for ligne in serie(2) if "cas=S2" not in ligne]
        for lignes, message in ((sans_s2, "S2 : 0 passages"), (serie(2)[:-1], "M : 1 passages")):
            with self.assertRaisesRegex(bilan.Incomplet, message):
                bilan.bilan(lignes, 2)

    def test_une_case_vide_ou_absente_n_est_pas_un_zero(self):
        for champ in ("m180", "octets", "retour", "charge_max", "memoire_min"):
            for vide in ("", None, *(["0"] if champ == "octets" else [])):
                lignes = serie(1)
                lignes[1] = passage("S2", **{champ: vide})
                with self.assertRaisesRegex(bilan.Incomplet, champ, msg=(champ, vide)):
                    bilan.bilan(lignes, 1)

    def test_hors_seuil_de_charge_ou_de_memoire_refaire_le_bloc(self):
        for champ, valeur in (("charge_max", "6.1"), ("memoire_min", 4095)):
            lignes = serie(2)
            lignes[3] = passage("S1", 1, **{champ: valeur})
            texte, code = bilan.bilan(lignes, 2)
            self.assertEqual(code, 4, champ)
            self.assertIn("refaire le bloc", texte)
        self.assertEqual(bilan.bilan(serie(1, charge_max="6.0", memoire_min=4096), 1)[1], 0)

    def test_retour_au_dernier_des_deux_sites(self):
        for guets, voulu in ((("102.5", "109.0"), "9.0"), (("99.5", "99.8"), "0.0"),
                             (("jamais", "jamais"), "jamais"), (("102.0", "jamais"), "jamais")):  # fmt: skip
            self.assertEqual(bilan.etat_commun(100.0, *guets), voulu, guets)
        with self.assertRaises(bilan.Incomplet):
            bilan.etat_commun(100.0, "", "102.0")


class LiensDesCasSansMx(unittest.TestCase):
    def lancer(self, cas, *arguments):
        os.environ["MX_DEMO_CAS"] = cas
        try:
            return test_liens.lancer(*arguments)
        finally:
            del os.environ["MX_DEMO_CAS"]

    def test_le_meme_lien_coupe_les_bouts_du_cas(self):
        for cas, a, d in (("S1", "passerelle-a", "passerelle-d"), ("S2", "relais", "taky-d")):
            journal = self.lancer(cas, "couper", "cd")[1]
            self.assertEqual(journal, test_liens.coupes(f"{a} 10.214.3.2", f"{d} 10.214.3.3"), cas)

    def test_octets_illisibles_sortent_en_erreur(self):
        fait, _ = test_liens.lancer("octets", "cd")
        self.assertNotEqual(fait.returncode, 0)
        self.assertEqual(fait.stdout, "")


class Deroule(unittest.TestCase):
    def test_un_passage_non_mesure_sort_en_erreur_sans_conteneur_ni_tableau(self):
        fait, journal = test_demo.demo("comparaison", "1")
        self.assertNotEqual(fait.returncode, 0)
        self.assertNotIn("| Manquants", fait.stdout)
        self.assertIn(" down --volumes", journal)

    def test_une_demonstration_en_marche_n_est_pas_touchee(self):
        fait, journal = test_demo.demo("comparaison", "1", reste=True)
        self.assertEqual(fait.returncode, 1, fait.stderr)
        self.assertNotIn(" down ", journal)
        self.assertNotIn(" up ", journal)


if __name__ == "__main__":
    unittest.main()
