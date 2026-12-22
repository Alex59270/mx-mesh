# Course: the technologies of mx

Follow-on from [UNDERSTANDING.md](../../UNDERSTANDING.md). Each chapter explains a technology, then shows where it lives in the code and which tests prove it. The course explains in plain terms; it decides nothing: in case of discrepancy, `docs/DECISIONS.md` and the code take precedence.

| # | Chapter | Technology | Code |
|---|---|---|---|
| 1 | [A core with no I/O](01-hexagonal-architecture.md) | hexagonal architecture, ports | `mx-ports` |
| 2 | [A clock that does not lie too much](02-hlc.md) | HLC | `mx-core/src/hlc.rs` |
| 3 | [One single way to write an operation](03-operation-and-canonical-cbor.md) | canonical CBOR | `mx-core/src/operation.rs`, `value.rs`, `envelope.rs` |
| 4 | [Hash, signature, Merkle tree](04-hash-signature-merkle.md) | hashing, Ed25519, Merkle | `mx-crypto/src/hash.rs`, `unit.rs`, `batch.rs`, `merkle.rs` |
| 5 | [Fitting in 196 bytes: wire compression and the name dictionary](05-wire-compression-and-dictionary.md) | wire compression, short name IDs, `NameDictionary` | `mx-core/src/compressed.rs`, `mx-crypto/src/{compressed,compressed_batch,names}.rs`, `mx-registry` |
| 6 | [Never write a line whose causes are missing: the causal log and the waiting buffers](06-causal-log-and-waiting.md) | causal log, heads, bounded waiting buffers, parents request | `mx-dag`, `mx-store-mem`, `mx-engine/src/{engine,frame}.rs` |
| 7 | [A node as a state machine, and the simulator that runs it](07-engine-and-simulator.md) | event/action engine, admission gates, deterministic simulation | `mx-engine`, `mx-sim`, `mx-transport-sim` |
| 8 | [Merging without a referee: CRDTs, revocation and a bounded memory](08-crdt.md) | LWW register, OR-set, OR-map, retroactive revocation, LRU state cache | `mx-crdt`, `mx-engine/src/merge.rs` |
| 9 | [Priorities, custody and keeping class 0 flat](09-priorities-custody-and-class0.md) | composite scheduler, `k`-custody, leaf mode, `LinkUp` bootstrap, paginated revocation | `mx-sched`, `mx-custody`, `mx-engine`, `mx-store-mem` |
| 10 | [Access control, asymmetric governance and equivocation](10-access-governance-and-equivocation.md) | `AccessPolicy`, `_mx` ACL, `k_admin` & 3 locks, `expires_at`, `EquivocationProof`, heads ceiling | `mx-core`, `mx-ports`, `mx-crypto`, `mx-registry`, `mx-engine`, `mx-sim` |

Chapters to write: key registry (`mx-registry`, slices 1–2), range reconciliation and deterministic simulation (slice 6), fuzzing and mutation testing.

## Crate map

The code-writing rule (`docs/agents/rust.md` §1) forbids status banners in the sources: the status of each crate lives here.

| Crate | Role | Status | Slice |
|---|---|---|---|
| `mx-core` | types, names, `EntityPrefix`, `EquivocationProof`, HLC, canonical & compressed wire forms, `Resolver` | implemented | 1, 2, 5b |
| `mx-crypto` | SHA-256, Ed25519, Merkle, batches, compression, `NameDictionary`, pure equivocation verification | implemented | 1, 2, 5b |
| `mx-registry` | authorised keys, `expires_at`, `_mx` *fail-closed* ACL, `k_admin` & 3 convergent locks, extended frame `05` | implemented | 1, 2, 5, 5b |
| `mx-ports` | contracts (traits) of the core (`Store` pagination, `Outgoing` enum, `CustodyPolicy`, `AccessPolicy`) | contracts only | 0, 1, 5, 5b |
| `mx-dag` | causal log per entity, waiting buffer | implemented | 3 |
| `mx-store-mem` | in-memory `Store`, incremental heads index, paginated author lookup, under mutation testing | implemented | 3, 4, 5 |
| `mx-engine` | node state machine: CRDT merge, spread revocation, `LinkUp` bootstrap, `NameHint`, leaf mode, custody, `AccessPolicy`, equivocation & heads ceiling | implemented, enriched up to slice 11 | 3, 4, 5, 5b |
| `mx-crdt` | conflict-free merge: LWW register, OR-set, OR-map, retained size | implemented | 4 |
| `mx-sched` | strict priority with `Routine` reserve, `obs` coalescing, composite frames | implemented | 5, 11 |
| `mx-custody` | `StaticPolicy` custody by `k` custodians, HLC-stamped acks, revocation & retransmission | implemented | 5 to 7 |
| `mx-sync` | range reconciliation | skeleton | 6 |
| `mx-transport-sim` | simulated link (latency, loss) | minimal | 3, 6 |
| `mx-sim` | deterministic simulator (30-seed lossy custody & 5b governance scenarios, benchmark examples) | minimal, enriched in slices 5 & 5b | 3, 5, 5b, 6 |
| `mx-store-redb` | persistent `Store` | skeleton | 7 |
| `mx-transport-zenoh` | Zenoh transport | skeleton | 8 |
| `matrix` | facade: configuration, assembly | skeleton | 9 |
| `mx-adapter-hydris` | HYDRIS integration | skeleton | 9 |
| `mx-fec` | error correction (conditional) | skeleton | 10 |

Not yet created: `mx-metrics` (slice 6), `mx-adapter-cot` (slice 9) and `mx-link` (slice 11). The workspace currently contains 19 crates (the 18 crates above plus `xtask`).

## Maintenance

Updated at the end of a slice (step 9 of the cycle, `CLAUDE.md`): crate map, chapter for each delivered technology.
