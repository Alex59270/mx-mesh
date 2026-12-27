"""Vecteurs de référence du mode AEAD-PSK, calculés sans le crate (bibliothèque `cryptography`).

Usage : python crates/mx-crypto-link/vecteurs/aead_psk.py
La sortie est recopiée dans les tests Rust, qui ne lancent pas ce script.
"""

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

# Valeurs de format.
ALGORITHM_AES_256_GCM = 0x01
FIRST_COUNTER = 0
LAST_COUNTER = 2**32 - 1


def key_octet(used, latest):
    """Poids fort : clé utilisée ; poids faible : la plus récente."""
    return bytes([(used << 4) | latest])


# Entrées des vecteurs.
PSK = bytes(range(32))
SENDER = bytes([0xA1]) * 32
RECIPIENT = bytes([0xB2]) * 32
KEY_ID = 5
EPOCH = 0x01020304
PLAINTEXT = b"mx link reference frame"


def subkey(sender):
    info = b"mx/v1/link-psk" + bytes([ALGORITHM_AES_256_GCM]) + sender
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=info).derive(PSK)


def frame(counter):
    head = key_octet(KEY_ID, KEY_ID)
    position = EPOCH.to_bytes(4, "big") + counter.to_bytes(4, "big")
    nonce = bytes(4) + position
    sealed = AESGCM(subkey(SENDER)).encrypt(nonce, PLAINTEXT, head + RECIPIENT)
    return head + position + sealed


if __name__ == "__main__":
    print("subkey          ", subkey(SENDER).hex())
    for counter in (FIRST_COUNTER, FIRST_COUNTER + 1, 0x05060708, LAST_COUNTER):
        print(f"trame {counter:#010x}", frame(counter).hex())
