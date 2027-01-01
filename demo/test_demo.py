"""Essais de `demo.sh` avec un faux `docker` et un faux `sleep` : le déroulé, sans conteneur."""

import fcntl
import os
import pathlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time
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
*" rm -f bref "*)
    rm -f "$RESTE"
    [ -z "$EN_COURS" ] || {
        echo "Error response from daemon: removal of container bref is already in progress" >&2
        exit 1
    } ;;
*" poser "*) echo "u=1,2,3" ;;
esac
"""


def demo(*arguments, reste=False, arrete="aucun", en_cours="", verrou=None, sans=None):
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
        env.update(RESTE=str(bref), ARRETE=arrete, EN_COURS=en_cours)
        # Un verrou à soi : les essais ne gênent pas une démonstration en marche, ni l'inverse.
        env["MX_DEMO_VERROU"] = str(verrou or pathlib.Path(dossier, "verrou"))
        env["TMPDIR"] = str(pathlib.Path(dossier, "tmp"))
        os.mkdir(env["TMPDIR"])
        if sans:
            for outil in ("sh", "dirname", "date", "od", "awk", "cat", "rm", "tr", "mktemp",
                          "grep", "flock", "setsid"):  # fmt: skip
                if outil != sans:
                    os.symlink(shutil.which(outil), pathlib.Path(dossier, outil))
            env["PATH"] = dossier
        fait = subprocess.run(
            ["sh", str(DEMO), *arguments], env=env, capture_output=True, text=True, timeout=60
        )
        fait.restes_tmp = os.listdir(env["TMPDIR"])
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

    def test_arreter_tolere_un_effacement_en_cours(self):
        fait, _ = demo("arreter", reste=True, en_cours="1")
        self.assertEqual(fait.returncode, 0, fait.stderr)


class Verrou(unittest.TestCase):
    def test_un_second_scenario_est_refuse_sans_toucher_aux_liens(self):
        with tempfile.NamedTemporaryFile() as verrou:
            fcntl.flock(verrou, fcntl.LOCK_EX)
            for arguments in (["coupure", "lien"], ["scenario"], ["mesurer-retour", "1"]):
                fait, journal = demo(*arguments, verrou=verrou.name)
                self.assertEqual(fait.returncode, 1, arguments)
                self.assertIn("déjà en cours", fait.stderr)
                self.assertNotIn("run ", journal)
                self.assertEqual(fait.restes_tmp, [], arguments)

    def test_outil_absent_dit_lequel(self):
        for outil in ("flock", "setsid"):
            fait, journal = demo("coupure", "lien", sans=outil)
            self.assertEqual(fait.returncode, 1, outil)
            self.assertIn(f"{outil} introuvable", fait.stderr)
            self.assertNotIn("déjà en cours", fait.stderr)
            self.assertNotIn("run ", journal)


# Comme la commande `docker` réelle, écrite en Go : elle reprend SIGINT même hérité ignoré.
DOCKER_INTERRUPTIBLE = f"""#!{sys.executable}
import os, signal, sys, time
signal.signal(signal.SIGINT, signal.SIG_DFL)
signal.signal(signal.SIGPIPE, signal.SIG_DFL)
if " ps " in " ".join(sys.argv):
    os.write(2, b"avertissement de compose\\n")
ligne = " ".join(sys.argv[1:])
def noter(texte):
    with open(os.environ["JOURNAL"], "a") as journal:
        print(texte, file=journal)
if "--services" in ligne:
    print(*"a b c d e taky-a taky-d temoin-b temoin-c temoin-e".split(), sep="\\n")
elif " ps -q " in ligne:
    print("id")
elif " poser " in ligne:
    print("u=1,2,3")
elif sys.argv[1] == "run":
    geste = sys.argv[sys.argv.index("bout") + 2]
    noter("debut " + geste)
    time.sleep(0.2)
    noter("fin " + geste)
"""


class Interruptions(unittest.TestCase):
    def lancer(self, dossier, secondes):
        """Démarre `coupure lien` et rend le script et son journal, la coupure posée."""
        faux = pathlib.Path(dossier, "docker")
        faux.write_text(DOCKER_INTERRUPTIBLE)
        faux.chmod(0o755)
        journal = pathlib.Path(dossier, "journal")
        journal.touch()
        env = dict(os.environ, PATH=f"{dossier}:{os.environ['PATH']}", JOURNAL=str(journal))
        env["MX_DEMO_VERROU"] = f"{dossier}/verrou"
        script = subprocess.Popen(
            ["sh", str(DEMO), "coupure", "lien", str(secondes)],
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            text=True,
            start_new_session=True,
            preexec_fn=lambda: signal.signal(signal.SIGINT, signal.SIG_DFL),
        )
        self.addCleanup(script.stdout.close)
        limite = time.monotonic() + 30
        while journal.read_text().count("fin netem") < 2 and time.monotonic() < limite:
            time.sleep(0.05)
        return script, journal

    def test_une_rafale_de_ctrl_c_ne_laisse_aucun_lien_coupe(self):
        with tempfile.TemporaryDirectory() as dossier:
            script, journal = self.lancer(dossier, 30)
            avant = len(journal.read_text())
            limite = time.monotonic() + 30
            while script.poll() is None and time.monotonic() < limite:
                os.killpg(script.pid, signal.SIGINT)
                time.sleep(0.25)
            sortie = script.communicate(timeout=10)[0]
            apres = journal.read_text()[avant:]
        self.assertEqual(apres.count("fin normal"), 8, apres + sortie)
        self.assertIn("remise en état", sortie)

    def test_lecteur_ferme_puis_ctrl_c(self):
        # Comme `… 2>&1 | tee journal` : Ctrl+C tue aussi le lecteur.
        with tempfile.TemporaryDirectory() as dossier:
            script, journal = self.lancer(dossier, 30)
            avant = len(journal.read_text())
            script.stdout.close()
            os.killpg(script.pid, signal.SIGINT)
            code = script.wait(timeout=30)
            apres = journal.read_text()[avant:]
        self.assertEqual((apres.count("fin normal"), code), (8, 130), apres)

    def test_lecteur_ferme_sans_signal(self):
        # Comme `… | head -n 1` : le premier écrit suivant trouve le tuyau fermé.
        with tempfile.TemporaryDirectory() as dossier:
            script, journal = self.lancer(dossier, 2)
            avant = len(journal.read_text())
            script.stdout.close()
            code = script.wait(timeout=30)
            apres = journal.read_text()[avant:]
        self.assertEqual((apres.count("fin normal"), code), (8, 141), apres)


if __name__ == "__main__":
    unittest.main()
