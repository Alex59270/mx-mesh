# Course: the technologies of mx

Follow-on from [UNDERSTANDING.md](../../UNDERSTANDING.md). Each chapter explains a technology, then shows where it lives in the code and which tests prove it. The course explains in plain terms; it decides nothing: in case of discrepancy, `docs/DECISIONS.md` and the code take precedence.

| # | Chapter | Technology | Code |
|---|---|---|---|
| 1 | [A core with no I/O](01-hexagonal-architecture.md) | hexagonal architecture, ports | `mx-ports` |
| 2 | [A clock that does not lie too much](02-hlc.md) | HLC | `mx-core/src/hlc.rs` |
| 3 | [One single way to write an operation](03-operation-and-canonical-cbor.md) | canonical CBOR | `mx-core/src/operation.rs`, `value.rs`, `envelope.rs` |
| 4 | [Hash, signature, Merkle tree](04-hash-signature-merkle.md) | hashing, Ed25519, Merkle | `mx-crypto/src/hash.rs`, `unit.rs`, `batch.rs`, `merkle.rs` |
| 5 | [Fitting in 196 bytes: wire compression and the name dictionary](05-wire-compression-and-dictionary.md) | wire compression, short name IDs, `NameDictionary` | `mx-core/src/compressed.rs`, `mx-crypto/src/{compressed,compressed_batch,names}.rs`, `mx-registry` |

Chapters to write: key registry (`mx-registry`, slices 1–2), causal log (DAG, slice 3), CRDT (slice 4), priorities and custody (slice 5), range reconciliation and deterministic simulation (slice 6), fuzzing and mutation testing.

## Crate map

The code-writing rule (`docs/agents/rust.md` §1) forbids status banners in the sources: the status of each crate lives here.

| Crate | Role | Status | Slice |
|---|---|---|---|
| `mx-core` | types, names, HLC, canonical & compressed wire forms, `Resolver` | implemented | 1, 2 |
| `mx-crypto` | SHA-256, Ed25519, Merkle, batches, compression & `NameDictionary` | implemented | 1, 2 |
| `mx-registry` | authorised keys, revocation, author lookup | implemented | 1, 2 |
| `mx-ports` | contracts (traits) of the core | contracts only | 0, 1 |
| `mx-dag` | causal log per entity | skeleton | 3 |
| `mx-store-mem` | in-memory `Store` | skeleton | 3 |
| `mx-engine` | node state machine | skeleton | 3 |
| `mx-crdt` | conflict-free merge | skeleton | 4 |
| `mx-sched` | priorities, link choice | skeleton | 5, 11 |
| `mx-custody` | custody by k custodians | skeleton | 5 to 7 |
| `mx-sync` | range reconciliation | skeleton | 6 |
| `mx-transport-sim` | simulated transport | skeleton | 6 |
| `mx-sim` | deterministic simulator | skeleton | 6 |
| `mx-store-redb` | persistent `Store` | skeleton | 7 |
| `mx-transport-zenoh` | Zenoh transport | skeleton | 8 |
| `matrix` | facade: configuration, assembly | skeleton | 9 |
| `mx-adapter-hydris` | HYDRIS integration | skeleton | 9 |
| `mx-fec` | error correction (conditional) | skeleton | 10 |

Not yet created: `mx-metrics` (slice 6), `mx-adapter-cot` (slice 9) and `mx-link` (slice 11). The workspace currently contains 19 crates (the 18 crates above plus `xtask`).

## Maintenance

Updated at the end of a slice (step 9 of the cycle, `CLAUDE.md`): crate map, chapter for each delivered technology.
