"""Vecteurs de la poignée de main, calculés sans le crate : Noise_XX_25519_AESGCM_SHA256 écrit ici
sur les primitives de `cryptography`. Usage : python noise_xx.py"""

import hashlib
import hmac

from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

RAW = (serialization.Encoding.Raw, serialization.PublicFormat.Raw)

# Initiateur puis répondeur.
SEEDS = (bytes([0x11] * 32), bytes([0x22] * 32))
STATICS = (bytes([0x31] * 32), bytes([0x32] * 32))
# Aléa de la demande de l'initiateur, puis secret du répondeur pour ses réponses.
INITIATOR_EPHEMERAL = bytes([0x41] * 32)
REPLY_SECRET = bytes([0x42] * 32)


def x25519_public(private):
    return X25519PrivateKey.from_private_bytes(private).public_key().public_bytes(*RAW)


def dh(private, public):
    peer = X25519PublicKey.from_public_bytes(public)
    return X25519PrivateKey.from_private_bytes(private).exchange(peer)


def reply_key(secret, request):
    """La clé éphémère du répondeur : HKDF-SHA-256 sans sel du secret et de la demande."""
    info = b"mx/v1/link-reply" + request
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=info).derive(secret)


def hkdf2(chaining_key, material):
    temp = hmac.new(chaining_key, material, hashlib.sha256).digest()
    first = hmac.new(temp, b"\x01", hashlib.sha256).digest()
    return first, hmac.new(temp, first + b"\x02", hashlib.sha256).digest()


class Symmetric:
    def __init__(self, prologue):
        self.h = b"Noise_XX_25519_AESGCM_SHA256".ljust(32, b"\x00")
        self.ck = self.h
        self.k = None
        self.n = 0
        self.mix_hash(prologue)

    def mix_hash(self, data):
        self.h = hashlib.sha256(self.h + data).digest()

    def mix_key(self, material):
        self.ck, self.k = hkdf2(self.ck, material)
        self.n = 0

    def seal(self, plain):
        if self.k is None:
            out = plain
        else:
            nonce = bytes(4) + self.n.to_bytes(8, "big")
            out = AESGCM(self.k).encrypt(nonce, plain, self.h)
            self.n += 1
        self.mix_hash(out)
        return out


identities = [Ed25519PrivateKey.from_private_bytes(seed) for seed in SEEDS]
node_ids = [key.public_key().public_bytes(*RAW) for key in identities]
static_publics = [x25519_public(key) for key in STATICS]
request = b"\x01" + x25519_public(INITIATOR_EPHEMERAL)
EPHEMERALS = (INITIATOR_EPHEMERAL, reply_key(REPLY_SECRET, request))
ephemeral_publics = [x25519_public(key) for key in EPHEMERALS]
attestations = [
    node_ids[i] + identities[i].sign(b"mx/v1/link-x25519" + static_publics[i]) for i in (0, 1)
]

state = Symmetric(b"mx/v1/link-noise" + node_ids[0] + node_ids[1])

state.mix_hash(ephemeral_publics[0])
message1 = b"\x01" + ephemeral_publics[0] + state.seal(b"")

state.mix_hash(ephemeral_publics[1])
message2 = b"\x02" + ephemeral_publics[1]
state.mix_key(dh(EPHEMERALS[1], ephemeral_publics[0]))
message2 += state.seal(static_publics[1])
state.mix_key(dh(STATICS[1], ephemeral_publics[0]))
message2 += state.seal(attestations[1])

message3 = b"\x03" + ephemeral_publics[0] + state.seal(static_publics[0])
state.mix_key(dh(STATICS[0], ephemeral_publics[1]))
message3 += state.seal(attestations[0])

initiator_key, responder_key = hkdf2(state.ck, b"")
# Trame d'essai de l'initiateur : compteur 0, octet de type 4 en données associées.
probe = AESGCM(initiator_key).encrypt(bytes(12), b"mx", b"\x04")


def data_frame(key, counter, clear):
    """Type 4, compteur sur 8 octets gros-boutistes, chiffré et sceau ; le type est en données
    associées et le compteur est le nonce de Noise."""
    position = counter.to_bytes(8, "big")
    return b"\x04" + position + AESGCM(key).encrypt(bytes(4) + position, clear, b"\x04")


CLEAR = b"mx link reference frame"

for name, value in [
    ("node_id_initiator", node_ids[0]),
    ("node_id_responder", node_ids[1]),
    ("attestation_initiator", attestations[0]),
    ("message1", message1),
    ("reply_key", EPHEMERALS[1]),
    ("message2", message2),
    ("message3", message3),
    ("session_id", state.h),
    ("probe", probe),
    ("data_first", data_frame(initiator_key, 0, CLEAR)),
    ("data_high_counter", data_frame(initiator_key, 0x0102030405060708, CLEAR)),
    ("confirmation", data_frame(responder_key, 0, b"")),
]:
    print(f"{name} ({len(value)} o) = {value.hex()}")
