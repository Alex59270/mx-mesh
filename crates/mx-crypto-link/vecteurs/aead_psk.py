"""Vecteurs de référence du mode AEAD-PSK, calculés sans le crate (bibliothèque `cryptography`).

XChaCha20-Poly1305 n'y est pas : HChaCha20 est écrit ici, contrôlé par le vecteur du brouillon
IETF draft-irtf-cfrg-xchacha §2.2.1, puis suivi du ChaCha20-Poly1305 de la bibliothèque.

Usage : python crates/mx-crypto-link/vecteurs/aead_psk.py
La sortie est recopiée dans les tests Rust, qui ne lancent pas ce script.
"""

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM, ChaCha20Poly1305
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

# Valeurs de format.
ALGORITHM_AES_256_GCM = 0x01
ALGORITHM_XCHACHA20_POLY1305 = 0x02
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
PREFIX = bytes(range(0x10, 0x20))


def subkey(sender, algorithm=ALGORITHM_AES_256_GCM):
    info = b"mx/v1/link-psk" + bytes([algorithm]) + sender
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=info).derive(PSK)


def frame(counter):
    head = key_octet(KEY_ID, KEY_ID)
    position = EPOCH.to_bytes(4, "big") + counter.to_bytes(4, "big")
    nonce = bytes(4) + position
    sealed = AESGCM(subkey(SENDER)).encrypt(nonce, PLAINTEXT, head + RECIPIENT)
    return head + position + sealed


def rotate(value, count):
    return ((value << count) | (value >> (32 - count))) & 0xFFFFFFFF


def quarter_round(state, a, b, c, d):
    for first, second, third, count in ((a, b, d, 16), (c, d, b, 12), (a, b, d, 8), (c, d, b, 7)):
        state[first] = (state[first] + state[second]) & 0xFFFFFFFF
        state[third] = rotate(state[third] ^ state[first], count)


def hchacha20(key, nonce):
    """32 octets tirés d'une clé de 32 o et de 16 o de nonce."""
    block = b"expand 32-byte k" + key + nonce
    state = [int.from_bytes(block[at : at + 4], "little") for at in range(0, 64, 4)]
    for _ in range(10):
        for column in range(4):
            quarter_round(state, column, column + 4, column + 8, column + 12)
        for first in ((0, 5, 10, 15), (1, 6, 11, 12), (2, 7, 8, 13), (3, 4, 9, 14)):
            quarter_round(state, *first)
    return b"".join(word.to_bytes(4, "little") for word in state[:4] + state[12:])


assert hchacha20(bytes(range(32)), bytes.fromhex("000000090000004a0000000031415927")) == bytes.fromhex(
    "82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc"
)


def xchacha_frame(counter):
    head = key_octet(KEY_ID, KEY_ID)
    nonce = PREFIX + counter.to_bytes(8, "big")
    key = hchacha20(subkey(SENDER, ALGORITHM_XCHACHA20_POLY1305), nonce[:16])
    sealed = ChaCha20Poly1305(key).encrypt(bytes(4) + nonce[16:], PLAINTEXT, head + RECIPIENT)
    return head + nonce + sealed


if __name__ == "__main__":
    print("subkey          ", subkey(SENDER).hex())
    for counter in (FIRST_COUNTER, FIRST_COUNTER + 1, 0x05060708, LAST_COUNTER):
        print(f"trame {counter:#010x}", frame(counter).hex())
    for counter in (0, 1, 0x0102030405060708, 2**64 - 1):
        print(f"XChaCha20 {counter:#018x}", xchacha_frame(counter).hex())
