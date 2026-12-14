# 4. Hash, signature, Merkle tree

## The hash (OpId)

A **hash function** turns any data into 32 bytes; changing a single bit of the input changes the whole output, and nobody can produce two inputs with the same hash.

The **OpId** is the hash of the canonical form of the operation (chapter 3). It is **never transmitted**: each node recomputes it. A transmitted identifier could lie; a recomputed one cannot.

**Domain separation**: every digest uses `SHA-256(context ‖ data)` with one of **8 prefix-free ASCII contexts** (D-039, D-087): `mx/v1/op-id`, `mx/v1/merkle-leaf`, `mx/v1/merkle-node`, `mx/v1/sig-op`, `mx/v1/sig-batch-root`, `mx/v1/key-name`, `mx/v1/author-fp` and `mx/v1/name-id`. Because no context is a prefix of another (checked by `no_domain_context_is_a_prefix_of_another` in `crates/mx-crypto/src/hash.rs`), a hash computed for one use cannot be replayed for another.

Hash function used: **SHA-256** (D-087; replacing the slice 1 BLAKE3 choice to stay within FIPS-type standards). Same 32-byte size, so no cost on the wire. <!-- historique: D-087 -->

## The Ed25519 signature

Each author has a key pair: the **private key** signs, and the **public key** (32 B) verifies. An Ed25519 signature is 64 B.

mx signs `"mx/v1/sig-op" ‖ OpId`. Verifying proves two things: the operation has not been modified, and it comes from the holder of the key.

**`verify_strict`**: verification also rejects "weak" keys and certain malleable signatures that other libraries accept. Ed25519 libraries do not all agree on these edge cases (*Taming the many EdDSAs*, 2020): mx writes its rule into the specification and tests it with the RFC 8032 errata vectors (D-083). mx does not use batch verification (`verify_batch`), which does not perform these checks (D-079).

## The batch and the Merkle tree

64 B of signature is a third of a frame. For N operations by the same author, we can sign **once** the root of a **Merkle tree**:

```
                 root  ← signed once: "mx/v1/sig-batch-root" ‖ N (u32 big-endian) ‖ root
                /      \
             h(AB)     h(CD)          node = SHA-256("mx/v1/merkle-node" ‖ left ‖ right)
             /  \       /  \
           A    B     C    D          leaf = SHA-256("mx/v1/merkle-leaf" ‖ OpId)
```

To prove that an operation C is part of the batch without sending back the whole batch, it is enough to send its **siblings** along the path (D, then h(AB)): this is the **inclusion proof**. It lets us relay a single operation without signing it again.

**A detail that matters**: with an odd number of leaves, mx follows RFC 9162 (splitting at the largest power of 2 smaller than N) instead of **duplicating** the last leaf. Duplication, used by Bitcoin, allowed two different batches with the same root to be built (CVE-2012-2459).

## In the code

- `crates/mx-crypto/src/hash.rs`: `domain_hash`, `key_fingerprint`, `KeyFingerprint` (and the prefix-free test over all 8 contexts).
- `crates/mx-crypto/src/unit.rs`: `op_id`, `seal` (sign), `open` (verify, returns a `VerifiedOp`), `open_all`, plus the 12 vectors 100–111 of the RFC 8032 errata.
- `crates/mx-crypto/src/batch.rs`: `seal_batch`, `open_batch`, `seal_batch_proof`, `open_proof` (from 1 to 1 024 operations, a single author, no duplicates).
- `crates/mx-crypto/src/merkle.rs`: the tree, paths, and recomputation of the root from a proof.
- `crates/mx-crypto/src/signer.rs`: `Ed25519Signer`, built from a seed (no randomness in the core).
- Proofs: the 12 RFC 8032 errata vectors (100–111) in `crates/mx-crypto/src/unit.rs`, unit tests in `crates/mx-crypto/src/merkle.rs` (`abc != abcc`) and `hash.rs`, integration tests in `crates/mx-crypto/tests/` (`signer.rs`, `batch.rs`, `batch_vectors.rs`, `proof.rs`, `proof_vectors.rs`, `key_fingerprint.rs`, `open.rs`, `open_all.rs`), and fuzzing targets `fuzz/fuzz_targets/{open_envelope,open_all}.rs`.

## Going further

- `docs/FORMAT.md` §3 (envelopes), §4 (SHA-256 contexts, Merkle tree) and §6 (verification, `verify_strict`): the normative specification. In case of discrepancy with this chapter, it wins.
- D-005 (OpId recomputed), D-018 (three signature forms), D-020 (Merkle RFC 9162), D-039 (domain contexts), D-079 (`open_all` verifies strictly), D-083 (`verify_strict` specified), D-087 (SHA-256), D-098 (`key_fingerprint`).
- RFC 8032 (EdDSA), RFC 9162 §2.1 (Merkle tree).
