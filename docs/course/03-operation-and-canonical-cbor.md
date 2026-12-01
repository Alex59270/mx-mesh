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

In slice 2, two more are added: at most 3 parents (D-091), and a name of at most 40 bytes (D-092).

## Size: the real issue

An `obs` of 64 B makes **206 B** on the wire in slice (tranche) 1, above the 196 B that fit in a frame (`docs/RESULTATS.md`). Slice 2 keeps this canonical form for signing, but **compresses the wire**: the author, parents and name are abbreviated, and rebuilt by the receiver before verification (D-081 to D-086; count in `docs/LIMITES.md` L-1).

## In the code

- `crates/mx-core/src/value.rs`: the generic CBOR value and its canonicity rules.
- `crates/mx-core/src/operation.rs`: the operation, `encode`, `decode`.
- `crates/mx-core/src/envelope.rs`: the envelope `[version, form, …]` that carries an operation or a batch together with its signature.
- Proofs: `crates/mx-core/tests/value.rs` (non-canonical forms rejected), `tests/operation.rs` (vectors frozen byte by byte, round trip), fuzzing targets `fuzz/fuzz_targets/decode_*.rs`.

## Going further

- D-004 (positional array, `minicbor`), D-021 and D-050 (canonicity, depth).
- RFC 8949, §4.2 *Deterministically Encoded CBOR*.
