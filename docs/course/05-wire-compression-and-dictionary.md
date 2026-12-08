# 5. Fitting in 196 bytes: wire compression and the name dictionary

## The problem

In slice 1, the canonical wire format missed the frame budget (`docs/RESULTATS.md`): a 64 B `obs` took **206 B** and a 32 B `state` with one parent took **211 B**, both above the **196 B** limit (200 B frame budget minus 4 B of frame tag, D-047). Every canonical envelope carried a full 32 B public key, full 32 B parent `OpId`s and the full text of the entity name on every packet.

The slice 2 target (D-080) requires both a 64 B `obs` and a 32 B `state` with **two** parents to fit within 196 B, while keeping canonical CBOR (D-088). The golden rule is D-081: **compress the wire, never the signed form**. `OpId`, Merkle roots and Ed25519 signatures always cover the full canonical `Operation` (chapter 3). The receiver rebuilds the canonical form from local state before verifying; a wrong lookup fails cryptographic verification and can never forge an accepted operation.

## The three abbreviations on the wire

| Field on the wire | Encoding | Saving vs canonical | Decisions |
|---|---|---|---|
| `AuthorFingerprint` | `bstr(4)` = `SHA-256("mx/v1/author-fp" ‖ key)[0..4]` | **−29 B** (34 B → 5 B) | D-085 |
| `ParentPrefix` | `bstr(16)` = `OpId[0..16]` (at most `MAX_PARENTS = 3`) | **−17 B** per parent (34 B → 17 B) | D-084, D-091 |
| `ShortNameId` | `bstr(8)` = `SHA-256("mx/v1/name-id" ‖ full_name)[0..8]` (optional per op) | **−14 B** on a 22 B name (23 B → 9 B) | D-086, D-092, D-103 |

Entity names are also bounded at `MAX_NAME_LEN = 40` bytes (D-092), and registry theatre names are capped at 8 bytes inside `mx-registry` so key-registry names stay within 40 B (`key_fingerprint`, D-098). Each compressed operation (`CompressedOp`) carries 7 fields (operation version `1` is omitted on the wire and restored on rebuild):

```
Form 3 (unit, flat array(10)):     [ 1, 3, name_or_id, [prefix…], hlc, author_fp, class, prio, payload, sig ]
Form 4 (batch, array(4)):          [ 1, 4, [ CompressedOp(7), … ], root_sig ]   (no factored author, D-094)
Form 5 (batch proof, array(7)):    [ 1, 5, CompressedOp(7), pos, N, [siblings], root_sig ]
```

Form 3 flattens the outer array to save 2 extra bytes. In form 4, the author is **not** factored out (D-094): every entry keeps the same 7-field `CompressedOp` shape, and opening rejects mixed fingerprints (`MixedAuthors`).

## The name dictionary

`NameDictionary` lives in `mx-crypto` (D-103) and maps `ShortNameId` → `EntityName` locally on each node:

- **Node-local scope (D-093, `docs/SECURITE.md` M-2)**: a node only learns names of entities it receives, relays or writes — never a global theatre map, so a captured node does not disclose the wider organisation.
- **Bounded capacity and eviction**: when full, inserting a new short ID evicts the oldest **inactive** entry first, or failing that the oldest **active** entry (aged by last `learn`). An evicted name simply becomes missing again.
- **Sticky conflict (D-086)**: if two distinct names hash to the same `ShortNameId`, the slot turns into `Learned::Conflict`. It returns no candidate (`[]`), still counts towards capacity until evicted, and `requires_full_name` tells the sender to fall back to the full `EntityName`.

## Resolution, combinatorial bound, and internal batch parents

To open a compressed envelope, `mx-crypto` queries `Resolver` — a **pure trait** in `mx-core`, not a port (D-103) — for candidate lists of short names (`NameDictionary`), authors (`Registry::author_candidates`) and parents (the local log). Candidates are never trusted: only `verify_strict` on the rebuilt canonical `Operation` validates a choice.

- **Anti-DoS bound (`MAX_RESOLUTION_TRIES = 16`, D-102)**: the total number of combinations is computed in saturating arithmetic **before** any Ed25519 call. Above 16, opening stops immediately with `TooManyCandidates`.
- **Internal batch parents (D-104)**: in form 4, entry `i` may cite an earlier entry `0..i` of the same batch as a parent. Opening walks entries in wire order, unions already-rebuilt `OpId`s from `0..i` into the parent candidates of each partial combination, and enforces the same global cap of 16 across the frontier.
- **Error precedence**: structural decoding errors come first (plus `Shape` on an empty batch). In forms 3 and 5, `Unresolved` (listing every missing reference without verifying) comes before `TooManyCandidates` (without verifying), then `Operation` on rebuild, and finally `InvalidSignature` if no combination verifies. In form 4, `MixedAuthors` is checked first, then an empty `authors` list immediately returns `Unresolved`; after that, exceeding `MAX_RESOLUTION_TRIES` (on authors or inside the entry-by-entry loop) cuts immediately with `TooManyCandidates` (without verifying) before the final `Unresolved` collected across entries, and finally `InvalidSignature` if no complete combination verifies.

## Did it work?

Yes, in steady state, once the receiver already knows the author, the name and the outside parents: both reference operations fit, with about 35 bytes to spare. The exact sizes, and what the measurement does not cover yet (the cost of a first message from a new author or name), are in `docs/RESULTATS.md`, slice 2 section. The canonical form, the one that is signed and hashed, did not shrink: only the wire got smaller. With that result, format v1 was frozen (`docs/FORMAT.md` §10, git tag `format-v1`): any later byte change is a new version, never an edit of v1.

## In the code

- `crates/mx-core/src/compressed.rs`: `AuthorFingerprint`, `ShortNameId`, `NameRef`, `ParentPrefix`, `Resolver`, `CompressedOp`, `CompressedUnit`, `CompressedBatch`, `CompressedBatchProof`.
- `crates/mx-crypto/src/compressed.rs`: `author_fingerprint`, `name_short_id`, `compress`, `compress_short`, `open_compressed`, `MAX_RESOLUTION_TRIES`, `ResolveError`.
- `crates/mx-crypto/src/compressed_batch.rs`: `compress_batch`, `compress_batch_short`, `compress_proof`, `compress_proof_short`, `open_compressed_batch`, `open_compressed_proof`, `BatchResolveError`.
- `crates/mx-crypto/src/names.rs`: `NameDictionary`, `Learned`.
- `crates/mx-registry/src/lib.rs`: `Registry::author_candidates` and theatre capped at 8 bytes inside `mx-registry`.
- Proofs: `crates/mx-core/tests/{names,compressed,compressed_batch}.rs`, `crates/mx-crypto/tests/{compressed,compressed_batch,names}.rs`, unit tests in `crates/mx-crypto/src/{names,hash}.rs`, and `fuzz/fuzz_targets/open_compressed.rs`.

## Going further

- `docs/FORMAT.md` §4 (SHA-256 contexts), §5 (compressed forms and resolution algorithm) and §7 (candidate bound): the normative specification. In case of discrepancy with this chapter, it wins. Also `docs/RESULTATS.md`, `docs/LIMITES.md` §L-1, `docs/SECURITE.md` (M-1, M-2).
- D-080, D-081, D-084–D-086, D-088, D-091–D-095, D-098, D-102–D-104.
