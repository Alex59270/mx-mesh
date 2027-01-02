"""Essais de `liens.sh` avec un faux `docker` : quels bouts de lien chaque geste touche."""

import os
import pathlib
import signal
import subprocess
import tempfile
import time
import unittest

LIENS = pathlib.Path(__file__).with_name("liens.sh")

# `compose ps -q n` rend « id-n » ; `run` note le nœud, l'adresse et le geste.
FAUX_DOCKER = """#!/bin/sh
if [ "$1" = compose ]; then
    for dernier; do :; done
    echo "id-$dernier"
    exit 0
fi
while [ $# -gt 0 ]; do
    case $1 in
    container:id-*) noeud=${1#container:id-} ;;
    "$ETIQUETTE") vue=1 ;;
    bout) shift; [ -n "$ETIQUETTE" ] && [ -z "$vue" ] || echo "$noeud $*" >>"$JOURNAL"; break ;;
    esac
    shift
done
[ -z "$SORTIE" ] || echo "$SORTIE"
[ -z "$REPONSE" ] || [ "${SUR:-$noeud}" != "$noeud" ] || { echo "$REPONSE" >&2; exit 2; }
"""


def lancer(*arguments, reponse="", etiquette="", sur="", sortie=""):
    with tempfile.TemporaryDirectory() as dossier:
        faux = pathlib.Path(dossier, "docker")
        faux.write_text(FAUX_DOCKER)
        faux.chmod(0o755)
        journal = pathlib.Path(dossier, "journal")
        journal.touch()
        env = dict(os.environ, PATH=f"{dossier}:{os.environ['PATH']}", JOURNAL=str(journal))
        env.update(REPONSE=reponse, ETIQUETTE=etiquette, SUR=sur, SORTIE=sortie, vue="")
        fait = subprocess.run(
            ["sh", str(LIENS), *arguments], env=env, capture_output=True, text=True
        )
        return fait, journal.read_text().splitlines()


CD = ["c 10.214.3.2", "d 10.214.3.3"]
DE = ["d 10.214.4.2", "e 10.214.4.3"]


def coupes(*bouts):
    return [f"{bout} netem loss 100%" for bout in bouts]


class Gestes(unittest.TestCase):
    def test_les_conteneurs_brefs_portent_leur_etiquette(self):
        # Le geste « nettoyer » les retrouve par elle : elle doit être sur chaque `run`.
        journal = lancer("couper", "cd")[1]
        self.assertEqual([ligne.split()[0] for ligne in journal], ["c", "d"])
        etiquetes = lancer("couper", "cd", etiquette="mx.demo.coupure=mx-demo")[1]
        self.assertEqual(etiquetes, coupes(*CD))

    def test_couper_un_lien_coupe_ses_deux_bouts(self):
        fait, journal = lancer("couper", "cd")
        self.assertEqual((fait.returncode, journal), (0, coupes(*CD)))

    def test_isoler_un_noeud_coupe_tous_ses_liens(self):
        self.assertEqual(lancer("isoler", "d")[1], coupes(*CD, *DE))

    def test_partager_coupe_les_liens_entre_les_deux_groupes(self):
        self.assertEqual(
            lancer("partager", "a,b")[1], coupes("b 10.214.2.2", "c 10.214.2.3")
        )

    def test_degrader(self):
        self.assertEqual(
            lancer("degrader", "cd", "30", "200")[1],
            [f"{bout} netem loss 30% delay 200ms" for bout in CD],
        )

    def test_retablir_tout(self):
        journal = lancer("retablir")[1]
        self.assertEqual(len(journal), 8)
        self.assertTrue(all(ligne.endswith(" normal") for ligne in journal))

    def test_module_netem_absent(self):
        fait, _ = lancer("couper", "cd", reponse="Error: Specified qdisc kind is unknown.")
        self.assertEqual(fait.returncode, 1)
        self.assertIn("sch_netem", fait.stderr)

    def test_retablir_essaie_tous_les_bouts_meme_si_un_echoue(self):
        fait, journal = lancer("retablir", reponse="panne")
        self.assertEqual((fait.returncode, len(journal)), (1, 8))

    def test_retablir_signale_un_echec_au_milieu(self):
        # Seul le bout sur `c` échoue ; les derniers liens réussissent.
        fait, journal = lancer("retablir", reponse="panne", sur="c")
        self.assertEqual((fait.returncode, len(journal)), (1, 8))

    def test_aucun_fichier_temporaire_apres_une_interruption(self):
        with tempfile.TemporaryDirectory() as dossier:
            faux, pret = pathlib.Path(dossier, "docker"), pathlib.Path(dossier, "pret")
            faux.write_text(
                f'#!/bin/sh\n[ "$1" != run ] || {{ : >{pret}; exec sleep 30; }}\necho id\n'
            )
            faux.chmod(0o755)
            tmp = pathlib.Path(dossier, "tmp")
            tmp.mkdir()
            env = dict(os.environ, PATH=f"{dossier}:{os.environ['PATH']}", TMPDIR=str(tmp))
            script = subprocess.Popen(
                ["sh", str(LIENS), "couper", "cd"],
                env=env,
                start_new_session=True,
                preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_DFL),
            )
            limite = time.monotonic() + 10
            while not pret.exists() and time.monotonic() < limite:
                time.sleep(0.05)
            os.killpg(script.pid, signal.SIGINT)
            script.wait(timeout=10)
            self.assertEqual(os.listdir(tmp), [])

    def test_usage(self):
        for arguments in (["couper", "ac"], ["isoler", "z"], ["degrader", "cd", "x", "1"], []):
            fait, journal = lancer(*arguments)
            self.assertEqual((fait.returncode, journal), (2, []), arguments)


if __name__ == "__main__":
    unittest.main()
