# 7. A node as a state machine, and the simulator that runs it

## The problem

Chapters 2 to 6 gave us the pieces: a clock, signed operations, compression, a log. Someone must **assemble** them into a node that writes, receives, checks, waits and notifies the host. And this assembly must remain testable: a bug found on a network with 30 % loss must be replayable, to the byte.

## The engine: events in, actions out

`mx-engine` is a **synchronous state machine with no I/O** (D-114), as chapter 1 promised. The caller gives it **events**; it returns **actions**. It never reads the clock: the caller passes the time (`now`) with each event.

| Event (in) | Meaning |
|---|---|
| `LocalWrite` | the host wants to write an entity |
| `FrameReceived` | a frame arrived on link `from` |
| `Tick` | time passes: retries, expiry, inactivity |
| `LinkUp`, `LinkDown` | a link appeared or disappeared: the engine keeps the set of open links, and a local write is sent on each of them |

| Action (out) | Meaning |
|---|---|
| `Send` | emit this frame on this link |
| `Publish` | tell the host: this entity has a new value |

Every `Send` carries a **link identifier**, even when there is a single link, so that the interface does not change when multiple links arrive (D-051). The engine is **generic** over the `Store` and `Signer` ports. It does not relay frames and has no scheduler yet (D-114): one `Send` per operation and per link.

## The local write path

1. The HLC comes from the engine's own clock (`local_write`, chapter 2).
2. The parents are the current **heads** of the entity (at most 3, chapter 6).
3. The operation is signed, **re-opened** by the same code a receiver uses (so the engine never builds a `VerifiedOp` by hand), inserted in the log, then emitted.
4. **Form 3** (compressed) is the normal form to emit, even for the first write of an entity (chapter 5). Form 0 (canonical) is the fallback when compression is not possible: two parents whose prefixes collide, or a registry operation, whose author (an administration key) is not enrolled and so cannot be named by its fingerprint (`emission.rs`).

## The reception path

Every received frame goes through the same gates, in this order. Each gate has a typed reason when it says no (`Refusal`), never a string:

1. **Frame decoding**: strict, one trailing byte too many refuses the frame.
2. **Resolution** of compressed references from the name dictionary, the registry and the log. Something unknown, including an unknown author, means *waiting*, not refusal (chapter 6).
3. **Strict signature check**, always on the canonical form.
4. **Class**: `order` is refused (D-010, D-011). The reserved `_mx` cell only accepts valid registry operations (`docs/FORMAT.md` §9).
5. **Registry**: an author that is **known but not authorised at the operation's HLC** is refused (revoked key, D-028). (An **unknown** author was already set aside at step 2: it waits, D-127.)
6. **Clock**: an HLC more than 5 s ahead of "now" is refused (D-022), so a future timestamp cannot freeze an entity.
7. **Log**: the operation is inserted, or waits for its parents.
8. **Publish**: the host is told. For a `state`, slice 3 publishes the content and the HLC of the operation just inserted; slice 4 will publish the merged state with the same `EntityUpdate` (D-114). For an `obs`, only the latest one is published.

Each frame returns a **list of ingestions**, one per operation: *inserted*, *already present*, *awaiting parents*, *awaiting references*, or *refused (reason)*. A host or a test can therefore see exactly what happened, without reading the engine's internals.

**Registry operations** (enrolment, revocation, `docs/FORMAT.md` §9) take the same path: verified, inserted, then admitted into the registry. The administrator's writes therefore spread like any data, and a neighbour accepts the new author's operations afterwards. They are not published to the host.

## Inactivity: forgetting the names no one uses

The name dictionary (chapter 5) is small, so it evicts. It prefers to evict names of **inactive entities**: entities on which the node has received, relayed or written nothing for a configurable time (5 minutes by default, D-117). On each `Tick`, the engine checks the deadlines and tells the dictionary (`deactivate`).

A subtle point, written down in D-128: since the engine refreshes the name and the deadline at the same moment, and the delay is the same for all entities, the least recently used entity is also the first to become inactive. Inactivity changes the eviction order **only if the clock goes backwards** (for example after a resynchronisation). A test at the engine's seam proves it with a time that goes backwards (`deactivation_calls_name_dictionary_deactivate_and_evicts_inactive_before_older_active` in `crates/mx-engine/tests/engine/inactivity.rs`); the simulator only proves that the deactivation happens on `Tick`.

## The simulator: same seed, same story

`mx-sim` runs **N engines** in **virtual time**, linked by `mx-transport-sim`, which simulates links with a **latency** and a **loss rate** drawn from a single seed (D-120). Same scenario and same seed give the same trace, bit for bit. A bug found by a scenario becomes an issue with its seed.

The scenarios of slice 3:

- **two nodes**: every `state` and `obs` written on one is published on the other;
- **lost parents**: 30 % loss, 10 seeds; thanks to the requests and retries (chapter 6), every operation with a received descendant is eventually received (the test raises the retry limit to 8). The same test with retries disabled fails, which proves that the retries do the work;
- **captured key**: an author writes concurrent branches, the equivocation counter rises for that author, and for that author only;
- **name load**: more entities than the dictionary holds; the inactive ones are deactivated on `Tick`, and the dictionary evicts them first.

The simulated link is driven by `mx-sim`; it does not yet implement the `Transport` port. That comes in slice 6, with TOML scenarios and multi-link pairs.

## In the code

- `crates/mx-engine/src/engine.rs`: `Engine`, `Event`, `Action`, `Ingestion`, `Refusal`, `EngineConfig` (every limit is a typed value with a documented default), `local_write`, `receive`, `tick`, `admit`. `emission.rs`: choice of the form to emit. `resolver.rs`: the production `Resolver` (dictionary + registry + log). `frame.rs`: frame layer.
- `crates/mx-sim/src/lib.rs`: `Simulation`, `write`, `enrol`, `inject`, `run_until`, `trace`. `crates/mx-transport-sim/src/lib.rs`: `SimLink`, `LinkParams`, `SplitMix64`.
- Proofs: `crates/mx-engine/tests/engine/` (one file per behaviour: `local_write`, `receive`, `emit`, `compressed`, `registry`, `equivocation`, `inactivity`, `waiting`, `unverified`, `frame`), `crates/mx-sim/tests/{two_nodes,lost_parents,captured_key,name_eviction}.rs`.

## Going further

- `docs/ARCHITECTURE.md` §4.1 (crate list and dependency rules) and §5 (the flows). `docs/PLAN.md` §1 for what the next slices add to the engine.
- D-051 (link identifier), D-114 (scope of the engine), D-117 and D-128 (inactivity), D-118 (equivocation), D-120 (minimal simulator), D-124 (scope of use); `docs/LIMITES.md` (L-3, L-13).
- Slice 3 measurement (insertion speed, verification included, D-119): `docs/RESULTATS.md`, section « Tranche 3 ».
