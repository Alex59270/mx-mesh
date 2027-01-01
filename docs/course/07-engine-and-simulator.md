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

Every `Send` carries a **link identifier**, even when there is a single link, so that the interface does not change when multiple links arrive (D-051). The engine is **generic** over the `Store` and `Signer` ports. In slice 3 it did not relay and had no scheduler (D-114). Since then it has one scheduler per link (chapter 9) and relays registry (`_mx`) operations to the other open links (D-195).

## The local write path

1. The HLC comes from the engine's own clock (`local_write`, chapter 2).
2. The parents are the current **heads** of the entity (at most 3, chapter 6).
3. The operation is signed; `mx-crypto` returns the `VerifiedOp` without re-checking the signature it has just produced (so the engine never builds one by hand). It is inserted in the log, then emitted.
4. **Form 3** (compressed) is the normal form to emit, even for the first write of an entity (chapter 5). Form 0 (canonical) is the fallback when compression is not possible: two parents whose prefixes collide, or a registry operation, whose author (an administration key) is not enrolled and so cannot be named by its fingerprint (`emission.rs`).

## The reception path

Every received frame goes through the same gates, in this order. Each gate has a typed reason when it says no (`Refusal`), never a string:

1. **Frame decoding**: strict, one trailing byte too many refuses the frame.
2. **Resolution** of compressed references from the name dictionary, the registry and the log. Something unknown, including an unknown author, means *waiting*, not refusal (chapter 6).
3. **Strict signature check**, always on the canonical form.
4. **Class**: `order` is refused (D-010, D-011). The reserved `_mx` cell only accepts valid registry operations (`docs/FORMAT.md` §9).
5. **Registry**: an author that is **known but not authorised at the operation's HLC** is refused (revoked key, D-028). (An **unknown** author was already set aside at step 2: it waits, D-127.)
6. **Clock**: an `obs` dated too far ahead of "now" is refused (10 minutes by default), so a future timestamp cannot freeze it; `state` and `_mx` have no drift ceiling (D-137, chapter 2).
7. **Log**: the operation is inserted, or waits for its parents.
8. **Publish**: the host is told. For a `state`, the merged state is published (slice 4, chapter 8); slice 3 published the operation just inserted, with the same `EntityUpdate` (D-114). For an `obs`, only the latest one is published.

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

The simulated link is driven by `mx-sim`; it does not yet implement the `Transport` port.

## A more realistic simulator (slice 6a)

A link with a fixed delay and independent losses hides what radio links really do. Slice 6a adds to `mx-transport-sim` (D-182):

- **Throughput**: a frame takes `bytes x 8 / rate` to leave. At 1 kbit/s, 200 bytes take 1.6 s.
- **A bounded queue**: frames wait their turn. When the queue is full, the frame is refused (`Dropped`); a frame lost by the channel is `Lost`. The two are counted apart, because they do not have the same cure.
- **Bursty losses**: a two-state channel, good and bad (Gilbert-Elliott). The state changes with a probability tied to **time**, not to the number of frames, so the length of a burst does not depend on throughput.
- **Windows**: the link works only inside given intervals.
- **Cross traffic**: a foreign frame takes a place in the queue at a fixed period.

And to `mx-sim`:

- **One clock per node**: an offset, a drift in ppm, jumps and sleeps. The wall clock suffers all of them; the monotonic time only drifts. The engine therefore sees what a real host would give it (`crates/mx-sim/src/clock.rs`, chapter 2).
- **Scenarios in TOML**: one file describes nodes, links (one profile per direction), engine settings and dated events (cut, restore, writes). `Scenario::parse` reads it, `Scenario::run(seed)` runs it. Same file and same seed give the same trace.

Slice 6a shipped two scenarios in `crates/mx-sim/scenarios/`, each over 12 seeds, with three nodes (a relay in the middle, `a` and `c` on each side):

| File | What it plays |
|---|---|
| `S1-partition-10m-1kbps.toml` | a 10-minute partition of one link, links at 1 kbit/s, writes on both sides; no random loss |
| `S2-perte-30pct-burst.toml` | links at 9.6 kbit/s with 30 % average loss in bursts (good state 6 s at 10 %, bad state 2 s at 90 %), a 400 s partition |

A third file, `reference-3-noeuds.toml`, is the reference for three nodes. These scenarios found real defects: before the fix of D-190, S1 converged on 0 seeds out of 12 and S2 on 3 out of 12 with the default settings (chapter 11).

Slice 6b added a shared half-duplex radio channel (D-206), Meshtastic `ShortFast` and `LongFast` profiles, and `S3` (compromise then revocation) and `S4` (permanent node loss). Since `#521`, `S3` converges on all of its 30 seeds; other revocation cases can still leave nodes in disagreement (`L-32`, `L-44`, `docs/RESULTATS.md`).

## Counting what a node does: `mx-metrics`

`mx-metrics` holds the counters of a node and gives the host a **snapshot**. It reads no clock and exports nothing (no JSON, no Prometheus): the host does that. The engine feeds it where things really happen (D-057):

- **bytes, frames and items sent**, per link and per category (`obs`, `state`, `_mx`, reconciliation, parents request, `NameHint`, custody ack, registry fingerprint, framing). A frame is split among categories and the sum is its size;
- **rejections** by closed reason, never a value given by a peer;
- **resends** of custody and of parents requests, and the levels of the waiting buffers.

Four raw counters form the **energy proxy** (D-152): `bytes_tx`, `frames_tx`, calls to `verify_strict` and Ed25519 signatures. They are not joules; they let two methods be compared on what costs energy on a radio node.

`mx-sim` reads these counters per node and adds what only the simulated transport knows (frames `Lost` or `Dropped`, per link and direction), in `crates/mx-sim/src/metrics.rs`.

## In the code

- `crates/mx-engine/src/engine.rs`: `Engine`, `Event`, `Action`, `Ingestion`, `Refusal`, `EngineConfig` (every limit is a typed value with a documented default), `local_write`, `receive`, `tick`, `admit`. `emission.rs`: choice of the form to emit. `resolver.rs`: the production `Resolver` (dictionary + registry + log). `frame.rs`: frame layer.
- `crates/mx-sim/src/lib.rs`: `Simulation`, `write`, `enrol`, `inject`, `run_until`, `trace`. `crates/mx-transport-sim/src/lib.rs`: `SimLink`, `LinkParams`, `SplitMix64`.
- Proofs: `crates/mx-engine/tests/engine/` (one file per behaviour: `local_write`, `receive`, `emit`, `compressed`, `registry`, `equivocation`, `inactivity`, `waiting`, `unverified`, `frame`), `crates/mx-sim/tests/{two_nodes,lost_parents,captured_key,name_eviction}.rs`; slice 6a: `crates/mx-sim/tests/{s1_s2,node_clock,links,metrics}.rs`, `crates/mx-metrics/src/lib.rs`.

## Going further

- `docs/ARCHITECTURE.md` §4.1 (crate list and dependency rules) and §5 (the flows). `docs/PLAN.md` §1 for what the next slices add to the engine.
- D-051 (link identifier), D-114 (scope of the engine), D-117 and D-128 (inactivity), D-118 (equivocation), D-120 (minimal simulator), D-124 (scope of use), D-182 (realistic simulator), D-057 and D-152 (metrics and energy proxy); `docs/LIMITES.md` (L-3, L-13).
- Slice 3 measurement (insertion speed, verification included, D-119): `docs/RESULTATS.md`, section « Tranche 3 ».
