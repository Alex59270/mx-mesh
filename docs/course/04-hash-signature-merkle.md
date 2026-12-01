# 4. Hash, signature, Merkle tree

## The hash (OpId)

A **hash function** turns any data into 32 bytes; changing a single bit of the input changes the whole output, and nobody can produce two inputs with the same hash.

The **OpId** is the hash of the canonical form of the operation (chapter 3). It is **never transmitted**: each node recomputes it. A transmitted identifier could lie; a recomputed one cannot.

**Domain separation**: we hash with a different context depending on the use (`mx/v1/op-id`, `mx/v1/merkle-leaf`, `mx/v1/merkle-node`). A hash computed for one use cannot be replayed as a hash for another use.

Hash function used: BLAKE3 in slice 1; **SHA-256** from slice 2 (D-087), to stay within FIPS-type standards. Same size, so no cost on the wire.

## The Ed25519 signature

Each author has a key pair: the **private key** signs, and the **public key** (32 B) verifies. An Ed25519 signature is 64 B.

mx signs `"mx/v1/sig-op" ‖ OpId`. Verifying proves two things: the operation has not been modified, and it comes from the holder of the key.

**`verify_strict`**: verification also rejects "weak" keys and certain malleable signatures that other libraries accept. Ed25519 libraries do not all agree on these edge cases (*Taming the many EdDSAs*, 2020): mx writes its rule into the specification and tests it with the RFC 8032 errata vectors (D-083). mx does not use batch verification (`verify_batch`), which does not perform these checks (D-079).

## The batch and the Merkle tree

64 B of signature is a third of a frame. For N operations by the same author, we can sign **once** the root of a **Merkle tree**:

```
                 root  ← signed once: "mx/v1/sig-batch-root" ‖ N ‖ root
                /      \
             h(AB)     h(CD)          node  = H("merkle-node", left ‖ right)
             /  \       /  \
           A    B     C    D          leaf  = H("merkle-leaf", OpId)
```

To prove that an operation C is part of the batch without sending back the whole batch, it is enough to send its **siblings** along the path (D, then h(AB)): this is the **inclusion proof**. It lets us relay a single operation without signing it again.

**A detail that matters**: with an odd number of leaves, mx follows RFC 9162 (splitting at the largest power of 2 smaller than N) instead of **duplicating** the last leaf. Duplication, used by Bitcoin, allowed two different batches with the same root to be built (CVE-2012-2459).

## In the code

- `crates/mx-crypto/src/unit.rs`: `op_id`, `seal` (sign), `open` (verify, returns a `VerifiedOp`), `open_all`.
- `crates/mx-crypto/src/batch.rs`: `seal_batch`, `open_batch` (from 1 to 1 024 operations, a single author, no duplicates).
- `crates/mx-crypto/src/merkle.rs`: the tree, paths, and recomputation of the root from a proof.
- `crates/mx-crypto/src/signer.rs`: `Ed25519Signer`, built from a seed (no randomness in the core).
- Proofs: `crates/mx-crypto/tests/` — RFC 8032 vectors (`signer.rs`), batch vectors (`batch_vectors.rs`), alterations detected (`batch.rs`), weak keys and malleable signatures rejected (`open.rs`, `open_all.rs`).

## Going further

- D-005 (OpId recomputed), D-018 (three signature forms), D-020 (Merkle RFC 9162), D-087.
- RFC 8032 (EdDSA), RFC 9162 §2.1 (Merkle tree).
