"""Témoin de la démonstration : faux serveur CoT, client de `taky` et comparaison des positions.

Bibliothèque standard seulement.
"""

import datetime
import json
import os
import socket
import ssl
import sys
import threading
import time
import xml.etree.ElementTree as ET
from typing import NamedTuple

PORT = 8089
ETAT = "/tmp/vu.json"


class Position(NamedTuple):
    lat: str
    lon: str
    heure: str


def instant(heure):
    return datetime.datetime.fromisoformat(heure.replace("Z", "+00:00"))


def texte_heure(moment):
    return moment.astimezone(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%f")[:-3] + "Z"


def ecarts(attendu, vu, interdits=()):
    """Une ligne par objet manquant, différent ou interdit et vu ; liste vide sinon."""
    lignes = []
    for uid, voulu in attendu.items():
        lu = vu.get(uid)
        if lu is None:
            lignes.append(f"{uid} : manquant")
        elif (float(lu.lat), float(lu.lon), instant(lu.heure)) != (
            float(voulu.lat),
            float(voulu.lon),
            instant(voulu.heure),
        ):
            lignes.append(f"{uid} : différent, attendu {tuple(voulu)}, lu {tuple(lu)}")
    lignes += [f"{uid} : arrivé malgré la coupure" for uid in interdits if uid in vu]
    return lignes


def evenement(uid, position):
    perime = texte_heure(instant(position.heure) + datetime.timedelta(hours=1))
    return (
        f'<event version="2.0" uid="{uid}" type="a-f-G-U-C" how="m-g" time="{position.heure}"'
        f' start="{position.heure}" stale="{perime}"><point lat="{position.lat}"'
        f' lon="{position.lon}" hae="9999999.0" ce="9999999.0" le="9999999.0"/>'
        f'<detail><contact callsign="{uid}"/></detail></event>'
    ).encode()


class Flux:
    """Découpe un flux CoT ; les messages de service (`t-…`) sont ignorés."""

    FIN = b"</event>"

    def __init__(self):
        self.reste = b""

    def lire(self, octets):
        return [(uid, position) for uid, position, _ in self.morceaux(octets)]

    def morceaux(self, octets):
        """Comme `lire`, avec en plus les octets de chaque événement, pour les relayer."""
        *entiers, self.reste = (self.reste + octets).split(self.FIN)
        if len(self.reste) > 1 << 20:
            raise ValueError("événement de plus de 1 Mio")
        vus = []
        for morceau in entiers:
            brut = morceau[morceau.index(b"<event") :] + self.FIN
            event = ET.fromstring(brut)
            point = event.find("point")
            if event.get("type", "").startswith("t-") or point is None:
                continue
            position = Position(point.get("lat"), point.get("lon"), event.get("time"))
            vus.append((event.get("uid"), position, brut))
        return vus


def contexte(dossier, serveur):
    protocole = ssl.PROTOCOL_TLS_SERVER if serveur else ssl.PROTOCOL_TLS_CLIENT
    tls = ssl.SSLContext(protocole)
    tls.load_verify_locations(f"{dossier}/ca.pem")
    nom = "server" if serveur else "client"
    tls.load_cert_chain(f"{dossier}/{nom}.pem", f"{dossier}/{nom}.key")
    tls.verify_mode = ssl.CERT_REQUIRED
    return tls


def servir(dossier):
    """Faux serveur : garde dans ETAT la dernière position reçue de chaque objet."""
    tls, vu, verrou = contexte(dossier, serveur=True), {}, threading.Lock()

    def noter(objets):
        with verrou:
            for uid, position in objets:
                if uid not in vu or instant(position.heure) >= instant(vu[uid].heure):
                    vu[uid] = position
            with open(ETAT + ".new", "w") as fichier:
                json.dump(vu, fichier)
            os.replace(ETAT + ".new", ETAT)

    def suivre(brut):
        flux = Flux()
        try:
            with tls.wrap_socket(brut, server_side=True) as liaison:
                while octets := liaison.recv(65536):
                    noter(flux.lire(octets))
        except (OSError, ValueError, ET.ParseError) as erreur:
            print(f"témoin : connexion finie : {erreur}", file=sys.stderr, flush=True)

    noter([])
    with socket.create_server(("0.0.0.0", PORT)) as ecoute:
        while True:
            threading.Thread(target=suivre, args=(ecoute.accept()[0],), daemon=True).start()


def client(dossier, nom):
    brut = socket.create_connection(("127.0.0.1", PORT), timeout=5)
    return contexte(dossier, serveur=False).wrap_socket(brut, server_hostname=nom)


def recevoir(liaison, duree, fini=lambda vu: False, ferme=lambda: None):
    """Lit pendant `duree` secondes au plus, ou jusqu'à ce que `fini(vu)` soit vrai."""
    flux, vu, limite = Flux(), {}, time.monotonic() + duree
    while (reste := limite - time.monotonic()) > 0 and not fini(vu):
        liaison.settimeout(reste)
        try:
            octets = liaison.recv(65536)
        except TimeoutError:
            break
        if not octets:
            ferme()
            break
        for uid, position in flux.lire(octets):
            if uid not in vu or instant(position.heure) >= instant(vu[uid].heure):
                vu[uid] = position
    return vu


def ecoute_prete(port, duree):
    """Vrai dès qu'une connexion au port local est acceptée ; faux après `duree` secondes."""
    limite = time.monotonic() + duree
    while True:
        try:
            socket.create_connection(("127.0.0.1", port), timeout=1).close()
            return True
        except OSError:
            if time.monotonic() >= limite:
                return False
            time.sleep(0.2)


def arguments_attendus(textes):
    """`uid=lat,lon,heure` pour un objet attendu, `!uid` pour un objet qui ne doit pas être là."""
    attendu, interdits = {}, []
    for texte in textes:
        if texte.startswith("!"):
            interdits.append(texte[1:])
            continue
        uid, valeurs = texte.split("=", 1)
        attendu[uid] = Position(*valeurs.split(","))
    return attendu, interdits


def main(commande, *args):
    dossier = os.environ.get("TEMOIN_TLS", "")
    nom = os.environ.get("TEMOIN_NOM", "")
    if commande == "servir":
        servir(dossier)
    elif commande == "pret":
        # pret DUREE : code 0 dès que le serveur de ce conteneur écoute, 1 après DUREE secondes.
        sys.exit(0 if ecoute_prete(PORT, float(args[0])) else 1)
    elif commande == "poser":
        # poser UID LAT LON : écrit sur la sortie l'objet attendu ailleurs.
        uid, lat, lon = args
        position = Position(lat, lon, texte_heure(datetime.datetime.now(datetime.timezone.utc)))
        with client(dossier, nom) as liaison:
            liaison.sendall(evenement(uid, position))
            # `taky` lit avant de voir la fermeture.
            recevoir(liaison, 1)
        print(f"{uid}={','.join(position)}")
    elif commande == "controler":
        # controler NOEUD uid=lat,lon,heure… !uid… : depuis le faux serveur, ou depuis `taky`.
        noeud, (attendu, interdits) = args[0], arguments_attendus(args[1:])
        if os.path.exists(ETAT):
            with open(ETAT) as fichier:
                vu = {uid: Position(*p) for uid, p in json.load(fichier).items()}
        else:
            with client(dossier, nom) as liaison:
                # Une absence ne se conclut qu'au bout de la lecture entière.
                fini = lambda vu: not interdits and not ecarts(attendu, vu)
                vu = recevoir(liaison, 3, fini)
        lignes = ecarts(attendu, vu, interdits)
        for ligne in lignes:
            print(f"nœud {noeud} : {ligne}")
        sys.exit(1 if lignes else 0)
    elif commande in ("guetter", "manquants"):
        # guetter DUREE attendu… : l'heure (s depuis 1970) du premier accord, ou « jamais ».
        # manquants TEMOIN attendu… : « nombre latitude_du_repère », d'une lecture neuve.
        attendu, _ = arguments_attendus(args[1:])
        guet = commande == "guetter"
        duree = float(args[0]) if guet else 3
        fini = (lambda vu: not ecarts(attendu, vu)) if guet else (lambda vu: False)
        with client(dossier, nom) as liaison:
            # Une lecture écourtée ne conclut ni « jamais » ni un nombre de manquants.
            ferme = lambda: sys.exit("connexion fermée par le serveur : rien de mesuré")
            vu = recevoir(liaison, duree, fini, ferme)
        accord = not ecarts(attendu, vu)
        if guet:
            print(f"{time.time():.1f}" if accord else "jamais")
        elif args[0] not in vu:
            # L'objet posé avant la coupure prouve que la lecture a lu quelque chose.
            sys.exit(f"{args[0]} absent de la lecture : rien de mesuré")
        else:
            print(len(ecarts(attendu, vu)), vu["repere"].lat if "repere" in vu else "absent")
    elif commande == "attendre":
        # attendre UID LAT DUREE : secondes entre l'heure de l'objet et sa réception.
        uid, lat, duree = args[0], float(args[1]), float(args[2])

        def arrive(vu):
            return uid in vu and float(vu[uid].lat) == lat

        with client(dossier, nom) as liaison:
            print("prêt", flush=True)
            vu = recevoir(liaison, duree, arrive)
        if not arrive(vu):
            sys.exit(f"{uid} : pas reçu en {duree:.0f} s")
        maintenant = datetime.datetime.now(datetime.timezone.utc)
        print(f"{(maintenant - instant(vu[uid].heure)).total_seconds():.1f}")
    else:
        sys.exit(f"commande inconnue : {commande}")


if __name__ == "__main__":
    main(*sys.argv[1:])
