"""Tableau de la comparaison, une ligne par passage ; refuse toute série incomplète."""

import random
import statistics
import sys

CAS = ("S1", "S2", "M")
ENTIERS = ("tour", "coupure", "m55", "m180", "octets", "octets_liens")
# Absents des séries d'avant leur relevé : le tableau les dit non mesurés.
TARDIFS = {"coupure_reelle": float, "emis": int, "emis_liens": int}
# Seuils fixés avant la mesure : au-delà de la charge (1 min) ou sous la mémoire disponible (Mio),
# le bloc est à refaire en entier, quel que soit son résultat.
CHARGE_MAX, MEMOIRE_MIN = 6.0, 4096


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
        ("charge_max", float),
        ("memoire_min", int),
    ):
        try:
            valeurs[champ] = convertir(champs[champ])
        except (KeyError, ValueError):
            raise Incomplet(f"champ {champ} absent ou illisible : {ligne!r}") from None
    for champ, convertir in TARDIFS.items():
        if champ in champs:
            try:
                valeurs[champ] = convertir(champs[champ])
            except ValueError:
                raise Incomplet(f"champ {champ} illisible : {ligne!r}") from None
    if "commit" in champs:
        if not champs["commit"]:
            raise Incomplet(f"champ commit vide : {ligne!r}")
        valeurs["commit"] = champs["commit"]
    for champ in ("octets", "octets_liens", *TARDIFS):
        if valeurs.get(champ, 1) <= 0:
            raise Incomplet(f"champ {champ} nul : rien n'a été mesuré : {ligne!r}")
    return valeurs


def mesure(valeurs, forme="{:g}"):
    """« médiane (de min à max) », ou la seule valeur commune."""
    milieu, bas, haut = map(forme.format, (statistics.median(valeurs), min(valeurs), max(valeurs)))
    return milieu if bas == haut else f"{milieu} (de {bas} à {haut})"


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
    for champ in (*TARDIFS, "commit"):
        if 0 < sum(champ in p for p in passages) < len(passages):
            raise Incomplet(f"champ {champ} absent d'une partie des passages")
    commits = sorted({p.get("commit", "non écrit dans les lignes") for p in passages})
    if len(commits) > 1:
        raise Incomplet(f"deux commits dans la même série : {commits}")

    def octets(champ):
        return lambda p: mesure([x[champ] for x in p], "{:.0f}") if champ in p[0] else "non mesuré"

    def coupure(p):
        reelle = "coupure_reelle" in p[0]
        vue = mesure([x["coupure_reelle"] for x in p], "{:.1f}") if reelle else "non mesurée"
        return f"{vue} ; {mesure([x['coupure'] for x in p])}"

    rangs = (
        ("Passages", lambda p: str(len(p))),
        ("Coupure réelle ; demandée (s)", coupure),
        ("Manquants 55 s après le retour", lambda p: mesure([x["m55"] for x in p])),
        ("Manquants 180 s après le retour", lambda p: mesure([x["m180"] for x in p])),
        ("Retour à un état commun", retour),
        ("Repère final", lambda p: f"identique {sum(x['repere'] for x in p)} sur {len(p)}"),
        ("Octets émis sur `lien-cd`", octets("emis")),
        ("Octets passés sur `lien-cd`", octets("octets")),
        ("Octets émis, tous les liens", octets("emis_liens")),
        ("Octets passés, tous les liens", octets("octets_liens")),
    )
    texte = ["| Médiane (étendue) | " + " | ".join(CAS) + " |", "|---|" + "---|" * len(CAS)]
    for nom, calcul in rangs:
        texte.append(f"| {nom} | " + " | ".join(calcul(par_cas[cas]) for cas in CAS) + " |")
    charge = max(p["charge_max"] for p in passages)
    memoire = min(p["memoire_min"] for p in passages)
    texte.append(f"\nPendant les passages : charge (1 min) {charge} au plus, mémoire disponible "
                 f"{memoire} Mio au moins.")  # fmt: skip
    texte.append(f"Commit mesuré : {commits[0]}.")
    if charge > CHARGE_MAX or memoire < MEMOIRE_MIN:
        texte.append(f"ÉCHEC : hors seuil ({CHARGE_MAX:g} ; {MEMOIRE_MIN} Mio) : refaire le bloc.")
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
