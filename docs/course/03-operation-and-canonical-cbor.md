# 3. One single way to write an operation: canonical CBOR

## The problem

An operation is identified by the **hash** of its bytes (chapter 4). If two nodes could encode the same operation in two ways (an integer on 1 or 8 bytes, keys in a different order), they would compute two different hashes: the same write would have two identities, and the signatures would no longer verify.

So we need **one** way to write each operation: a **canonical form**.

## CBOR, and its canonical form

**CBOR** (RFC 8949) is a compact binary format, a binary cousin of JSON. Its canonical form ("deterministic encoding", §4.2) requires in particular:

- each integer and each length on the smallest possible number of bytes;
- no "indefinite" length;
- map keys sorted and without duplicates.

mx goes further: no floating-point numbers and no *tags*; nesting depth is bounded at 32 (a recursive decoder must not overflow its stack on hostile input).

**The decoder checks canonicity in the safest way**: it decodes, re-encodes, and compares with the received bytes. Any difference means rejection.

## The operation: an 8-field array

Rather than a map (named keys), the operation is a **positional array**, shorter and unambiguous in its order:

```
[ version, name, parents, hlc, author, class, priority, content ]
   1        "/t1/c42/obs/track/7f3a"  []   …    32 B   0  1   bytes
```

Rules carried by the constructor `Operation::new` (an invalid operation cannot exist, D-077):

- the parents are sorted and deduplicated;
- an `obs` never has parents (it is outside the causal log);
- the class must match the third segment of the name.

Two further bounds are enforced directly in `mx-core`: at most 3 parents (`MAX_PARENTS = 3`, D-091, checked in `Operation::new` and `Operation::from_value`, with cascading merges beyond three heads), and an entity name of at most 40 bytes (`MAX_NAME_LEN = 40`, D-092, checked at parsing time in `EntityName::from_str`).

## Size: the real issue

An `obs` of 64 B makes **206 B** on the wire in slice (tranche) 1, above the 196 B that fit in a frame (`docs/RESULTATS.md`). Slice 2 keeps this canonical form for signing, but **compresses the wire**: the author, parents and name are abbreviated, and rebuilt by the receiver before verification (D-081, D-084 to D-086; see [chapter 5](05-wire-compression-and-dictionary.md), `docs/FORMAT.md` and `docs/LIMITES.md` L-1). Canonical forms 0–2 live in `Envelope`; compressed forms 3–5 live in `crates/mx-core/src/compressed.rs`.

## In the code

- `crates/mx-core/src/value.rs`: the generic CBOR value and its canonicity rules.
- `crates/mx-core/src/operation.rs`: the operation, `encode`, `decode`.
- `crates/mx-core/src/envelope.rs`: the canonical envelope `[version, form, …]` (forms 0–2) carrying an operation or a batch together with its signature.
- `crates/mx-core/src/compressed.rs`: the compressed wire forms 3–5 (`CompressedUnit`, `CompressedBatch`, `CompressedBatchProof`).
- Proofs: `crates/mx-core/tests/value.rs` (non-canonical forms rejected), `tests/names.rs` (syntax and 40-byte bound), `tests/operation.rs` (vectors frozen byte by byte, round trip), `tests/envelope.rs`, and the three fuzzing targets `fuzz/fuzz_targets/decode_{value,operation,envelope}.rs`.

## Going further

- `docs/FORMAT.md` §2 (operation), §3 (envelope) and §5 (compressed forms): the normative byte-for-byte specification. In case of discrepancy with this chapter, it wins.
- D-004 (positional array, `minicbor`), D-021 and D-050 (canonicity, depth), D-077 (unforgeable `Operation` invariants), D-091 (`MAX_PARENTS = 3`), D-092 (`MAX_NAME_LEN = 40`).
- RFC 8949, §4.2 *Deterministically Encoded CBOR*.
