"""Essai de `demo.sh` avec un faux `docker` et un faux `sleep` : le déroulé, sans conteneur."""

import os
import pathlib
import subprocess
import tempfile
import unittest

DEMO = pathlib.Path(__file__).with_name("demo.sh")

# Tout réussit : services en marche, objets posés, contrôles d'accord.
FAUX_DOCKER = """#!/bin/sh
case " $* " in
*" --services "*) printf '%s\\n' a b c d e taky-a taky-d temoin-b temoin-c temoin-e ;;
*" ps -q "*) echo id ;;
*" poser "*) echo "u=1,2,3" ;;
esac
"""


class Mesure(unittest.TestCase):
    def test_tous_les_passages_demandes_sont_faits(self):
        with tempfile.TemporaryDirectory() as dossier:
            for nom, texte in (("docker", FAUX_DOCKER), ("sleep", "#!/bin/sh\n")):
                faux = pathlib.Path(dossier, nom)
                faux.write_text(texte)
                faux.chmod(0o755)
            env = dict(os.environ, PATH=f"{dossier}:{os.environ['PATH']}")
            fait = subprocess.run(
                ["sh", str(DEMO), "mesurer-retour", "3", "lien"],
                env=env,
                capture_output=True,
                text=True,
                timeout=60,
            )
        self.assertEqual(fait.returncode, 0, fait.stderr)
        self.assertIn("3 passages", fait.stdout, fait.stderr)


if __name__ == "__main__":
    unittest.main()
