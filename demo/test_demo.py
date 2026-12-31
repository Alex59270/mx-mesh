"""Essais de `demo.sh` avec un faux `docker` et un faux `sleep` : le déroulé, sans conteneur."""

import fcntl
import os
import pathlib
import subprocess
import tempfile
import unittest

DEMO = pathlib.Path(__file__).with_name("demo.sh")

# Services en marche, objets posés, contrôles d'accord. `RESTE` : un conteneur bref laissé par une
# interruption, que seul `rm` retire. `ARRETE` : un nœud qui ne tourne pas.
FAUX_DOCKER = """#!/bin/sh
echo "$*" >>"$JOURNAL"
case " $* " in
*" --services "*) printf '%s\\n' a b c d e taky-a taky-d temoin-b temoin-c temoin-e ;;
*" ps -q $ARRETE "*) ;;
*" ps -q "*) echo id ;;
*" ps -aq "*"label=mx.demo.coupure=mx-demo "* | *" ps -aq "*"compose.project=mx-demo "*)
    [ ! -e "$RESTE" ] || echo bref ;;
*" rm -f bref "*) rm -f "$RESTE" ;;
*" poser "*) echo "u=1,2,3" ;;
esac
"""


def demo(*arguments, reste=False, arrete="aucun"):
    with tempfile.TemporaryDirectory() as dossier:
        for nom, texte in (("docker", FAUX_DOCKER), ("sleep", "#!/bin/sh\n")):
            faux = pathlib.Path(dossier, nom)
            faux.write_text(texte)
            faux.chmod(0o755)
        journal = pathlib.Path(dossier, "journal")
        journal.touch()
        bref = pathlib.Path(dossier, "reste")
        if reste:
            bref.touch()
        env = dict(os.environ, PATH=f"{dossier}:{os.environ['PATH']}", JOURNAL=str(journal))
        env.update(RESTE=str(bref), ARRETE=arrete)
        fait = subprocess.run(
            ["sh", str(DEMO), *arguments], env=env, capture_output=True, text=True, timeout=60
        )
        return fait, journal.read_text()


class Mesure(unittest.TestCase):
    def test_tous_les_passages_demandes_sont_faits(self):
        fait, _ = demo("mesurer-retour", "3", "lien")
        self.assertEqual(fait.returncode, 0, fait.stderr)
        self.assertIn("3 passages", fait.stdout, fait.stderr)


class Restes(unittest.TestCase):
    def test_arreter_retire_un_conteneur_bref_laisse(self):
        fait, journal = demo("arreter", reste=True)
        self.assertEqual(fait.returncode, 0, fait.stderr)
        self.assertIn("rm -f bref", journal)

    def test_la_remise_en_etat_retire_un_conteneur_bref_laisse(self):
        fait, journal = demo("coupure", "lien", reste=True, arrete="c")
        self.assertNotEqual(fait.returncode, 0)
        self.assertIn("rm -f bref", journal)

    def test_noeud_arrete_le_message_dit_de_le_redemarrer(self):
        fait, _ = demo("coupure", "lien", arrete="c")
        self.assertNotEqual(fait.returncode, 0)
        self.assertIn("start", fait.stderr)
        self.assertIn("arreter", fait.stderr)


class Verrou(unittest.TestCase):
    def test_un_second_scenario_est_refuse_sans_toucher_aux_liens(self):
        chemin = "/tmp/mx-demo.lock"
        pathlib.Path(chemin).touch()
        with open(chemin) as verrou:
            fcntl.flock(verrou, fcntl.LOCK_EX)
            for arguments in (["coupure", "lien"], ["scenario"], ["mesurer-retour", "1"]):
                fait, journal = demo(*arguments)
                self.assertEqual(fait.returncode, 1, arguments)
                self.assertIn("déjà en cours", fait.stderr)
                self.assertNotIn("run ", journal)


if __name__ == "__main__":
    unittest.main()
