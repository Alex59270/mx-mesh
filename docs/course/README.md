# Course: the technologies of mx

Follow-on from [UNDERSTANDING.md](../../UNDERSTANDING.md). Each chapter explains a technology, then shows where it lives in the code and which tests prove it. The course explains in plain terms; it decides nothing: in case of discrepancy, `docs/DECISIONS.md` and the code take precedence.

| # | Chapter | Technology | Code |
|---|---|---|---|
| 1 | [A core with no I/O](01-hexagonal-architecture.md) | hexagonal architecture, ports | `mx-ports` |
| 2 | [A clock that does not lie too much](02-hlc.md) | HLC | `mx-core/src/hlc.rs` |
| 3 | [One single way to write an operation](03-operation-and-canonical-cbor.md) | canonical CBOR | `mx-core/src/operation.rs`, `value.rs` |
| 4 | [Hash, signature, Merkle tree](04-hash-signature-merkle.md) | hashing, Ed25519, Merkle | `mx-crypto` |

Chapters to write once the code exists: causal log (DAG, slice 3), CRDT (slice 4), priorities and custody (slice 5), range reconciliation and deterministic simulation (slice 6), fuzzing and mutation testing.

## Crate map

The code-writing rule (`docs/agents/rust.md` §1) forbids status banners in the sources: the status of each crate lives here.

| Crate | Role | Status | Slice |
|---|---|---|---|
| `mx-core` | types, names, HLC, canonical form | implemented | 1, 2 |
| `mx-crypto` | hash, signature, Merkle, batches | implemented | 1, 2 |
| `mx-registry` | authorised keys, revocation | implemented | 1 |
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

Slice 11: `mx-link` (link supervision), not yet created.

## Maintenance

Updated at the end of a slice (step 9 of the cycle, `CLAUDE.md`): crate map, chapter for each delivered technology.
