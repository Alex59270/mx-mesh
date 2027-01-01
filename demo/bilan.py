"""Tableau de la comparaison, une ligne par passage ; refuse toute série incomplète.

`bilan.py ordre` tire l'ordre des cas d'un tour ; `bilan.py retour LIEN GUET GUET` date l'accord ; `bilan.py PASSAGES FICHIER` écrit le tableau.
"""

import random
import statistics
import sys

CAS = ("S1", "S2", "M")
ENTIERS = ("tour", "coupure", "m55", "m180", "octets", "octets_liens")
# Au-delà, les temps ne sont pas comparables : toute la série est à refaire.
CHARGE_MAX = 6.0


class Incomplet(Exception):
    pass


def etat_commun(retour_lien, *guets):
    """Secondes du retour du lien à l'accord du dernier site, ou « jamais »."""
    try:
        instants = [None if g == "jamais" else float(g) for g in guets]
    except ValueError:
        raise Incomplet(f"guet illisible : {guets}") from None
    if None in instants:
        return "jamais"
    return f"{max(0.0, max(instants) - retour_lien):.1f}"


def lire(ligne):
    champs = dict(mot.split("=", 1) for mot in ligne.split() if "=" in mot)
    valeurs = {}
    for champ, convertir in (
        ("cas", str),
        *((c, int) for c in ENTIERS),
        ("retour", lambda v: None if v == "jamais" else float(v)),
        ("repere", {"oui": True, "non": False}.__getitem__),
        ("charge_debut", float),
        ("charge_fin", float),
    ):
        try:
            valeurs[champ] = convertir(champs[champ])
        except (KeyError, ValueError):
            raise Incomplet(f"champ {champ} absent ou illisible : {ligne!r}") from None
    for champ in ("octets", "octets_liens"):
        if valeurs[champ] <= 0:
            raise Incomplet(f"champ {champ} nul : le compteur n'a rien mesuré : {ligne!r}")
    return valeurs


def mesure(valeurs, forme="{:g}"):
    """« médiane (de min à max) », ou la seule valeur commune."""
    bas, haut = min(valeurs), max(valeurs)
    milieu = forme.format(statistics.median(valeurs))
    if bas == haut:
        return milieu
    return f"{milieu} (de {forme.format(bas)} à {forme.format(haut)})"


def retour(passages):
    temps = [p["retour"] for p in passages if p["retour"] is not None]
    jamais = len(passages) - len(temps)
    morceaux = [f"jamais {jamais} sur {len(passages)}"] if jamais else []
    morceaux += [mesure(temps, "{:.1f}") + " s"] if temps else []
    return " ; sinon ".join(morceaux)


def bilan(lignes, voulus):
    """Rend le tableau et le code de sortie (4 : charge trop haute) ; lève `Incomplet`."""
    passages = [lire(ligne) for ligne in lignes if ligne.strip()]
    par_cas = {cas: [p for p in passages if p["cas"] == cas] for cas in CAS}
    for cas, les_siens in par_cas.items():
        if voulus < 1 or len(les_siens) != voulus:
            raise Incomplet(f"{cas} : {len(les_siens)} passages sur {voulus}")
    rangs = (
        ("Passages", lambda p: str(len(p))),
        ("Manquants 55 s après le retour", lambda p: mesure([x["m55"] for x in p])),
        ("Manquants 180 s après le retour", lambda p: mesure([x["m180"] for x in p])),
        ("Retour à un état commun", retour),
        ("Repère final", lambda p: f"identique {sum(x['repere'] for x in p)} sur {len(p)}"),
        ("Octets sur `lien-cd`", lambda p: mesure([x["octets"] for x in p], "{:.0f}")),
        (
            "Octets sur tous les liens entre sites et nœuds",
            lambda p: mesure([x["octets_liens"] for x in p], "{:.0f}"),
        ),
    )
    texte = ["| Médiane (étendue) | " + " | ".join(CAS) + " |", "|---|" + "---|" * len(CAS)]
    for nom, calcul in rangs:
        texte.append(f"| {nom} | " + " | ".join(calcul(par_cas[cas]) for cas in CAS) + " |")
    charges = [p[c] for p in passages for c in ("charge_debut", "charge_fin")]
    texte.append(f"\nCharge de la machine (1 min) : de {min(charges)} à {max(charges)}.")
    if max(charges) > CHARGE_MAX:
        texte.append(f"ÉCHEC : charge au-delà de {CHARGE_MAX:g} : refaire la série entière.")
        return "\n".join(texte), 4
    return "\n".join(texte), 0


def main(premier, fichier=None, *guets):
    if premier == "ordre":
        print(*random.sample(CAS, len(CAS)))
        return
    try:
        if premier == "retour":
            print(etat_commun(float(fichier), *guets))
            return
        with open(fichier) as lignes:
            texte, code = bilan(lignes, int(premier))
    except Incomplet as erreur:
        sys.exit(f"ÉCHEC : comparaison incomplète, aucun tableau : {erreur}")
    print(texte)
    sys.exit(code)


if __name__ == "__main__":
    main(*sys.argv[1:])
