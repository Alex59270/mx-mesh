"""Essais du témoin : `python3 -m unittest discover -s demo`."""

import socket
import threading
import unittest

import temoin

A = temoin.Position("48.00001", "2.00001", "2026-01-01T10:00:00.000Z")


class Ecarts(unittest.TestCase):
    def test_d_accord(self):
        self.assertEqual(temoin.ecarts({"equipe-a": A}, {"equipe-a": A}), [])

    def test_objet_manquant(self):
        self.assertEqual(temoin.ecarts({"equipe-a": A}, {}), ["equipe-a : manquant"])

    def test_position_differente(self):
        vu = temoin.Position("48.00002", "2.00001", A.heure)
        lignes = temoin.ecarts({"equipe-a": A}, {"equipe-a": vu})
        self.assertEqual(len(lignes), 1)
        self.assertIn("différent", lignes[0])

    def test_heure_differente(self):
        vu = temoin.Position(A.lat, A.lon, "2026-01-01T09:00:00.000Z")
        self.assertIn("différent", temoin.ecarts({"equipe-a": A}, {"equipe-a": vu})[0])

    def test_memes_nombres_ecrits_autrement(self):
        vu = temoin.Position("48.000010", "2.000010", "2026-01-01T10:00:00Z")
        self.assertEqual(temoin.ecarts({"equipe-a": A}, {"equipe-a": vu}), [])


class Interdits(unittest.TestCase):
    def test_objet_arrive_malgre_la_coupure(self):
        self.assertEqual(
            temoin.ecarts({}, {"equipe-d": A}, ["equipe-d"]),
            ["equipe-d : arrivé malgré la coupure"],
        )

    def test_objet_reste_de_l_autre_cote(self):
        self.assertEqual(temoin.ecarts({"equipe-a": A}, {"equipe-a": A}, ["equipe-d"]), [])

    def test_arguments(self):
        attendu, interdits = temoin.arguments_attendus(["x=1,2,2026-01-01T10:00:00Z", "!y"])
        self.assertEqual(attendu, {"x": temoin.Position("1", "2", "2026-01-01T10:00:00Z")})
        self.assertEqual(interdits, ["y"])


class Flux(unittest.TestCase):
    def test_evenements_coupes_n_importe_ou(self):
        brut = b"".join(temoin.evenement(uid, A) for uid in ("equipe-a", "equipe-d"))
        flux, vus = temoin.Flux(), []
        for i in range(0, len(brut), 7):
            vus += flux.lire(brut[i : i + 7])
        self.assertEqual(vus, [("equipe-a", A), ("equipe-d", A)])

    def test_message_de_service_ignore(self):
        brut = temoin.evenement("mx-a", A).replace(b'type="a-f-G-U-C"', b'type="t-x-takp-q"')
        self.assertEqual(temoin.Flux().lire(brut), [])


class Ecoute(unittest.TestCase):
    def port_libre(self):
        with socket.create_server(("127.0.0.1", 0)) as prise:
            return prise.getsockname()[1]

    def test_serveur_qui_ecoute_en_retard(self):
        port, ouverts = self.port_libre(), []
        retard = threading.Timer(
            0.5, lambda: ouverts.append(socket.create_server(("127.0.0.1", port)))
        )
        retard.start()
        try:
            self.assertTrue(temoin.ecoute_prete(port, 10))
        finally:
            retard.join()
            for prise in ouverts:
                prise.close()

    def test_attente_bornee(self):
        self.assertFalse(temoin.ecoute_prete(self.port_libre(), 0.5))


if __name__ == "__main__":
    unittest.main()
