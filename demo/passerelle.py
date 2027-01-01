"""Les montages sans mx de la comparaison : relais honnête (S2) et diffusion simple (S1).

`relais HOTE HOTE` relie deux serveurs `taky` ; `diffusion HOTE PAIR` échange en UDP, une fois,
ce que HOTE et PAIR diffusent.
"""

import datetime
import os
import select
import socket
import sys
import threading
import time

from temoin import PORT, Flux, contexte, instant, texte_heure

PORT_DIFFUSION = 6969
# Le relais sonde chaque serveur, et tient la liaison pour morte après ce silence (secondes).
SONDE, SILENCE = 5.0, 12.0
# La relecture des objets à la connexion est finie après ce calme, ou au plus tard après RELECTURE.
CALME, RELECTURE = 1.0, 3.0


class Memoire:
    """La dernière version de chaque objet (heure CoT), et ce que chaque côté en a."""

    def __init__(self):
        self.objets = {}
        self.connu = {}
        self.verrou = threading.Lock()

    def ouvrir(self, cote):
        """Liaison neuve : on ne suppose plus rien de ce que le côté a reçu."""
        with self.verrou:
            self.connu[cote] = {}

    def noter(self, cote, uid, heure, octets):
        quand = instant(heure)
        with self.verrou:
            # Le côté tient ce qu'il vient de rendre, même plus ancien : `taky` garde le dernier reçu.
            self.connu[cote][uid] = quand
            if uid not in self.objets or quand > self.objets[uid][0]:
                self.objets[uid] = (quand, octets)

    def a_envoyer(self, cote):
        """Ce qui manque au côté, ou y est plus ancien ; tenu pour reçu."""
        with self.verrou:
            connu, manque = self.connu[cote], []
            for uid, (quand, octets) in self.objets.items():
                if uid not in connu or connu[uid] < quand:
                    connu[uid] = quand
                    manque.append(octets)
            return manque


def sonde():
    moment = datetime.datetime.now(datetime.timezone.utc)
    heure, fin = texte_heure(moment), texte_heure(moment + datetime.timedelta(seconds=20))
    return (
        f'<event version="2.0" uid="relais-ping" type="t-x-c-t" how="m-g" time="{heure}"'
        f' start="{heure}" stale="{fin}"><point lat="0" lon="0" hae="0" ce="0" le="0"/></event>'
    ).encode()


def liaison_tak(hote):
    brut = socket.create_connection((hote, PORT), timeout=3)
    tls = contexte(os.environ["TEMOIN_TLS"], serveur=False)
    return tls.wrap_socket(brut, server_hostname=hote)


def suivre(memoire, cote):
    """Tient la liaison d'un serveur ; seul ce fil écrit sur elle."""
    while True:
        try:
            with liaison_tak(cote) as liaison:
                memoire.ouvrir(cote)
                flux, a_jour, sondee = Flux(), False, 0.0
                debut = recu = time.monotonic()
                while True:
                    maintenant = time.monotonic()
                    if maintenant - sondee >= SONDE:
                        liaison.settimeout(3)
                        liaison.sendall(sonde())
                        sondee = maintenant
                    liaison.settimeout(0.1)
                    try:
                        octets = liaison.recv(65536)
                    except TimeoutError:
                        pass
                    else:
                        if not octets:
                            raise OSError("fermée par le serveur")
                        recu = time.monotonic()
                        for uid, position, brut in flux.morceaux(octets):
                            memoire.noter(cote, uid, position.heure, brut)
                    a_jour = a_jour or maintenant - recu >= CALME or maintenant - debut >= RELECTURE
                    if a_jour:
                        liaison.settimeout(3)
                        for objet in memoire.a_envoyer(cote):
                            liaison.sendall(objet)
                    if time.monotonic() - recu > SILENCE:
                        raise OSError(f"silence de {SILENCE:.0f} s")
        except (OSError, ValueError) as erreur:
            print(f"relais {cote} : {erreur} ; nouvelle connexion", file=sys.stderr, flush=True)
            time.sleep(1)


def relais(a, d):
    memoire = Memoire()
    # `noter` d'un côté pas encore connecté doit trouver l'autre.
    memoire.connu = {a: {}, d: {}}
    threading.Thread(target=suivre, args=(memoire, d), daemon=True).start()
    suivre(memoire, a)


def diffusion(hote, pair):
    udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    udp.bind(("0.0.0.0", PORT_DIFFUSION))
    while True:
        try:
            with liaison_tak(hote) as liaison:
                liaison.settimeout(3)
                flux = Flux()
                while True:
                    prets = select.select([liaison, udp], [], [])[0]
                    if udp in prets:
                        liaison.sendall(udp.recv(65535))
                    if liaison in prets:
                        octets = liaison.recv(65536)
                        while liaison.pending():
                            octets += liaison.recv(65536)
                        if not octets:
                            raise OSError("fermée par le serveur")
                        for _, _, brut in flux.morceaux(octets):
                            try:
                                udp.sendto(brut, (pair, PORT_DIFFUSION))
                            except OSError as erreur:
                                print(f"diffusion : perdu : {erreur}", file=sys.stderr, flush=True)
        except (OSError, ValueError) as erreur:
            print(f"diffusion : {erreur} ; nouvelle connexion", file=sys.stderr, flush=True)
            time.sleep(1)


if __name__ == "__main__":
    {"relais": relais, "diffusion": diffusion}[sys.argv[1]](*sys.argv[2:])
