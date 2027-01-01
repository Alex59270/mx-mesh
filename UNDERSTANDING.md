# Understanding mx

> The rest of the repository (decisions, plan, glossary) is written in French.

> Entry point for a new collaborator: what the project does, why, with which technologies, and in which order to read the rest. The reference documents take precedence in case of discrepancy: decisions (`docs/DECISIONS.md`), plan (`docs/PLAN.md`), format ([docs/FORMAT.md](docs/FORMAT.md)).

## 1. In one sentence

`mx` lets machines (**nodes**) share data **reliably and verifiably** over a **heavily degraded network**: slow, often cut off, with no central server, where a device can be lost or captured. It is a deployment-ready research prototype on the robustness of mesh networks, agnostic of transport and host application, for civilian communications on severely degraded links (civil protection and off-grid rescue, long-endurance inspection robotics, maritime and remote sensors; D-124, D-136).

Picture: each node keeps a shared logbook. Each line is signed by its author. When two nodes meet again after a cut-off, they compare their logbooks and exchange only what is missing.

## 2. The problem

Sizing assumptions (`docs/ARCHITECTURE.md` §2):

| Constraint | Value |
|---|---|
| Throughput | from 1 kbit/s to a few Mbit/s, asymmetric |
| Size of a packet for mx | **200 bytes** ("frame budget") |
| Outages | from a few seconds to several days |
| Topology | meshed, changing, no central node |
| Clocks | drift of several seconds, no guaranteed NTP |
| Threat | a node can be captured and its key stolen |

Common tools (synchronised databases, message queues) assume a reachable server or packets of several kilobytes. mx targets what remains when you have neither.

**Scope of use**: mx carries and synchronises data; it holds no equipment-command logic. The data class `order` is reserved, empty and rejected on receipt (D-011; single source: `docs/ARCHITECTURE.md` §1, D-124).

## 3. The key ideas

| Idea | In plain terms | Technology | Where in the code |
|---|---|---|---|
| **Entity name** | Each piece of data has an address: `/theatre/cell/class/type/id` (at most 40 bytes, `MAX_NAME_LEN = 40`, D-092) | — | `crates/mx-core/src/lib.rs` (`EntityName`) |
| **Class** | `obs`: only the latest value counts (a position); `state`: must never be lost; `order`: forbidden | — | `DataClass` |
| **Operation** | A signed write: the logbook line | — | `crates/mx-core/src/operation.rs` |
| **Hash (OpId)** | Identifier computed from the content, never transmitted, so it cannot be forged | SHA-256 (D-087) | `crates/mx-crypto/src/hash.rs`, `unit.rs` |
| **Signature** | Proves who wrote it; nobody can write in another's name | Ed25519, `verify_strict` | `crates/mx-crypto/src/unit.rs`, `signer.rs` |
| **Canonical form** | Only one way to encode an operation, otherwise two nodes would compute two hashes | Canonical CBOR (RFC 8949) | `crates/mx-core/src/value.rs` |
| **Batch** | Sign once the root of a hash tree instead of signing each operation | Merkle tree (RFC 9162) | `crates/mx-crypto/src/merkle.rs`, `batch.rs`, `compressed_batch.rs` |
| **Logical clock** | Orders events even when clocks drift; this is not proof of date | HLC (hybrid logical clock) | `crates/mx-core/src/hlc.rs` |
| **Key registry** | List of authorised keys, optional `expires_at` (D-176), prefix ACLs (`_mx`, *fail-closed*, D-174) and asymmetric `k_admin` governance with 3 anti-abuse locks (`Δ`, `R_max`, non-circular recovery, D-135, D-175) | Growing set (simple CRDT) | `crates/mx-registry/src/lib.rs` |
| **Access policy** | Write-only authorisation by relative entity prefix (`can_write`); `Registry` defaults to *fail-closed*, while `AllowAll` and `StaticAccessPolicy` cover tests and static networks; custodians and relays do not need write rights | `AccessPolicy` port + `EntityPrefix` | `crates/mx-ports/src/access.rs`, `crates/mx-core/src/prefix.rs`, `crates/mx-registry/src/lib.rs` (D-174) |
| **Revocation horizon** | After a key is captured, its writes before an instant stay valid; its later writes are rejected everywhere, even those already received: the state of its entities is rebuilt without them | — | `mx-registry`, `crates/mx-engine/src/merge.rs` (D-028, D-138, D-156) |
| **Causal log** | Each `state` cites the writes it knew: we know who wrote after whom. A write whose causes are missing waits, and the node asks for them | DAG per entity, bounded waiting buffers | `crates/mx-dag/src/lib.rs`, `crates/mx-store-mem/src/lib.rs` (D-116, D-123) |
| **Node engine** | A node is a machine that receives events and returns actions; the same seed replays the same run | State machine with no I/O, deterministic simulation | `crates/mx-engine/src/engine.rs`, `crates/mx-sim/src/lib.rs` (D-114, D-120) |
| **Equivocation & heads ceiling** | One key writing two parallel branches yields a self-contained CBOR `EquivocationProof` emitted once per `(author, entity)` via `entity_ops` (no auto-ban); concurrent unmerged heads per author/entity are capped (`8` class 0 / `16` default, `Refusal::TooManyHeads`, `L-21`) | Pure Ed25519 proof + local ceiling | `crates/mx-core/src/equivocation.rs`, `crates/mx-crypto/src/equivocation.rs`, `crates/mx-engine/src/engine.rs` (D-118, D-177) |
| **Conflict-free merge** | Two concurrent writes merge the same way on every node; the type (register, set, map) is read from the entity name | CRDT: LWW register, OR-set (add wins), OR-map | `crates/mx-crdt/src/{register,orset,ormap}.rs` (D-139, D-150, D-155) |
| **Bounded state cache** | A small device keeps the state of a few entities and rebuilds the others from the log; the result never changes | LRU cache | `crates/mx-engine/src/merge.rs` (D-142, D-160) |
| **Priorities** | `Flash` > `Immediate` > `Routine`: urgent writes go first, with a small `Routine` reserve, `obs` coalescing and composite frames | Strict priority with reserve | `crates/mx-sched/src/lib.rs`, `crates/mx-engine/src/{engine,frame}.rs` (D-013, D-163, D-169) |
| **Custody** | "Custodian" nodes keep and acknowledge `state` data with signed HLC-stamped acks; revoked custodians lose post-horizon acks and trigger retransmission | Custody by `k` custodians (`StaticPolicy`) | `crates/mx-custody/src/lib.rs`, `crates/mx-engine/src/custody.rs` (D-054, D-159, D-164, D-170, D-172) |
| **Leaf mode** | A battery- or RAM-constrained node neither holds custody nor relays other nodes' operations (default in class 0, toggleable in any class; except `_mx` when fingerprints differ, D-270) | Engine setting (`EngineConfig::leaf`) | `crates/mx-engine/src/engine.rs`, `crates/mx-custody/src/lib.rs` (D-131, D-165) |
| **Link bootstrap** | On `LinkUp`, nodes exchange a registry fingerprint (`05`) and sync `_mx` in `Flash` before regular traffic; new `_mx` operations are then relayed on open links and the fingerprint is sent again periodically (D-195, D-200); `NameHint` (`04`) resolves short names | Registry fingerprint + `_mx` bootstrap and relay | `crates/mx-engine/src/{bootstrap,frame}.rs`, `crates/mx-engine/src/engine/registry_link.rs`, `crates/mx-registry/src/lib.rs` (D-163, D-171) |
| **Spread revocation** | In class 0, revocation recomputation runs in bounded pages per `Tick`, keeping both worst `Tick` time and peak heap flat | Paginated `Store` + per-`Tick` budget | `crates/mx-engine/src/merge.rs`, `crates/mx-store-mem/src/lib.rs` (D-160, D-162, D-168) |
| **Catch-up** | After a cut-off, compare range summaries (a fingerprint per range of operations) to find differences quickly; the responder keeps no state, a lost request is resent, a vain session is spaced out | Range reconciliation, frame `06` | `crates/mx-sync/src/`, `crates/mx-engine/src/engine/sync.rs` (D-181, D-183, D-189, D-190, D-203) |
| **Budget per link** | Each link has its own frame budget; an operation larger than a link's budget is skipped on that link only | `FrameBudget` per `LinkId` | `crates/mx-engine/src/engine.rs` (D-180) |
| **Host clock guard** | The engine compares the wall clock to the monotonic time at each dated event; on a reset or a jump it enters holdover (`Action::ClockFault`) and keeps working | `HostTime`, floor at start, quorum of peers | `crates/mx-engine/src/clock_guard.rs` (D-182, D-185, D-187) |
| **Counters** | Bytes, frames and rejections per link and category, and an energy proxy of 4 raw counters | `mx-metrics` | `crates/mx-metrics/src/lib.rs`, `crates/mx-sim/src/metrics.rs` (D-057, D-152) |
| **Wire compression** | On the wire, the author, parents and name are abbreviated; the signature always covers the full form | Name dictionary, prefixes (D-081, D-084–D-086, D-092–D-094, D-102–D-104) | `crates/mx-core/src/compressed.rs`, `crates/mx-crypto/src/{compressed,compressed_batch,names}.rs`, `crates/mx-registry/src/lib.rs` |

Exact definitions: `GLOSSARY.md`. Why each choice was made: `docs/DECISIONS.md` (D-NNN).

## 4. The path of a piece of data

```
 WRITE                                             RECEPTION
 the host writes                                   packet received
   │                                                 │
   ▼                                                 ▼
 name + HLC + parents                              strict decoding (canonical CBOR only)
   │                                                 │
   ▼                                                 ▼
 hash (OpId) + signature                           if compressed: resolve (dictionary, registry,
   │                                                 │   log → canonical form)
   ▼                                                 ▼
 log + CRDT merge                                  rejection of `order` and of the `_mx` cell
   │                                                 │
   ▼                                                 ▼
 custody, priority queue                           signature verified (always on canonical form)
   │                                                 │
   ▼                                                 ▼
 optional wire compression,                        registry: key authorised at this HLC?
 sent when a link has room                           │
                                                     ▼
                                                   HLC not too far ahead? parents known?
                                                     │
                                                     ▼
                                                   log + merge, then the host is notified
```

Detail: `docs/ARCHITECTURE.md` §5.

## 5. The architecture: a core with no I/O

```
        ┌──────────── matrix (facade: configuration, assembly) ───────────┐
        │                                                                 │
 host ─►│ Adapter ─► ┌───────────── PURE CORE (no I/O) ─────────────────┐ │
(CoT /  │            │ mx-engine (state machine)                        │ │
HYDRIS) │            │ mx-core · mx-crypto · mx-registry                 │ │
        │            │ mx-dag · mx-crdt · mx-sched · mx-custody · mx-sync│ │
        │            └──────────▲──────────────────────────▲────────────┘ │
        │                       │ ports (traits, mx-ports)  │              │
        │            Store: memory | redb   Transport: sim | UDP/AEAD | Zenoh│
        └─────────────────────────────────────────────────────────────────┘
```

The core reads **neither the network, nor the disk, nor the clock**: it receives events and returns actions. This is **hexagonal architecture** (ports and adapters, D-002).

Why: this lets us run dozens of nodes in a **deterministic simulator** (`mx-sim`) where a seed replays exactly the same cut-off scenario. A bug found once can be reproduced at will. An in-house tool (`cargo run -p xtask -- check-deps`) forbids the core from depending on Zenoh, an async runtime or a storage backend, while `check-core-lints` enforces the no-panic rules in the core and `check-hygiene` checks workspace hygiene.

## 6. Where the project stands

| Slice | Content | Status |
|---|---|---|
| 1 | Model, codec, crypto, registry | done; measurement in `docs/RESULTATS.md` (verdict: too big) |
| 2 | Overhead levers, `docs/FORMAT.md`, **freeze of format v1** | done: the target is met in compressed form (`docs/RESULTATS.md`), and format v1 is **frozen** (git tag `format-v1`, `docs/FORMAT.md` §10) |
| 3 | Log, minimal engine and simulator | done: causal log, in-memory store, minimal engine (local write, reception of every form, waiting and parents requests, reasoned refusals), minimal deterministic simulator and its scenarios (lost parents, captured key, name load). Not done, by design: the engine does not relay, and a lost last operation with no descendant waits for slice 6 reconciliation (D-126). Insertion measurement: `docs/RESULTATS.md`, section « Tranche 3 ». |
| 4 | CRDT, HLC rule, revocation horizon, retries, class 0 settings | done: the engine publishes the merged state (LWW register, OR-set, OR-map); revocation rebuilds the state of the revoked author's entities; bounded state cache; 8 retries by default (#211); measurements in `docs/RESULTATS.md`, slice 4 sections. Not done, by design: spreading the revocation recomputation (#275, slice 5) and measurement on a real microcontroller (D-158). |
| 5 | Class 0, scheduler (`mx-sched`), custody (`mx-custody`), leaf mode | done (code & host measurements): spread revocation with paginated `Store` (`#275`, `#298`), `mx-sched` composite frames & per-peer parent budgets (`#288`, `#289`), `NameHint` (`#290`), `LinkUp` registry bootstrap (`#291`, `#320`), `mx-custody` signed acks, retransmission & custodian revocation (`#292`, `#293`, `#294`), leaf mode (`#295`), 30-seed `mx-sim` custody scenario (`#296`). Remaining from PRD `#286`: physical MCU measurement on nRF52840-DK, not done yet (`#283`, to be reopened when the board arrives, D-158); `NameHint` emission moved to slice 6 (`#312`). Measurements: `docs/RESULTATS.md`, slice 5 sections. |
| 5b | Access & administration (`AccessPolicy`, `#90`, equivocation proof, `expires_at`) | done (code, 30-seed simulation & host measurements): `EntityPrefix` & `AccessPolicy` (`#327`), optional `expires_at` (`#328`), self-contained `EquivocationProof` & `entity_ops` detection (`#329`), `max_heads_per_author` ceiling (`#330`), `_mx` *fail-closed* ACL + horizon retraction & engine wiring (`#331`), `k_admin` threshold + 3 convergent locks & extended frame `05` (`#90`), 30-seed governance `mx-sim` scenario (`#332`), and closing measurements (`#333`, `docs/RESULTATS.md`, slice 5b section). Remaining from PRD `#326`: none (physical MCU board measurement not done yet: `#283`, to be reopened when the board arrives, D-158). |
| 6a | Range reconciliation (`mx-sync`), budget per link, host clock guard, realistic simulator (`mx-transport-sim`, `mx-sim`), `mx-metrics` (D-179 to D-192) | code and measurements done, including the 10 000-operation measurement under loss (`#373`, in `docs/RESULTATS.md`); PRD `#354` closed (full `cargo mutants` done). Gate D-166 passed (3 civil interviews, D-179). Done: `mx-sync` with `RangeReconciler`, `NaiveHeads`, `NaiveIds` (`#365`, `#374`); wiring in `mx-engine` with period spacing and resend (`#359`, `#370`, `#400`); clock guard (`#368`, `#378`); `S1`/`S2` scenarios; `mx-metrics`; grid on the pure `Reconciler` (`#394`). |
| 6b | Lean slice: work bounded over time, reconciliation tuning, `S3`/`S4`, size benchmark from 200 B, FEC verdict, Meshtastic profiles (D-201 to D-205) | in progress (PRD `#483`). In `main`: `_mx` propagation on stable links (`#453`), `mx-sync` tuning (`#404`), lighter convergence probes (`#461`), simulated shared radio channel and Meshtastic profiles (`#484`, `#485`), `S3`/`S4` scenarios (`#486`), first part of the observation console (`#447` to `#449`). Also in `main`: per-link `Flash` relay (`#454`), bounds on received data (`#455`, `#456`, `#487`), time-bounded reconciliation (`#488`), grouped custody acks (`#490`). `S3` converges on all of its 30 seeds since `#521` (simulated); other revocation cases remain open (`L-32`, `L-44`). Not done yet: more robust parent waiting and short names (`#489`) and the measurement campaigns (`#492`). |
| 7a | Disk storage on Linux (`redb` journal, in-memory index) and recovery after a restart; purge and quotas, custody persistence and class 0 Flash moved after the MVP (D-214 to D-225) | in progress (PRD `#537`). In `main`: the `redb` journal, reload after a restart with the registry rebuilt, a damaged journal refused and reset on order, the node stops when storage fails, the state is shown to the host again at restart (`#542`). Not done yet: grouped durable writes (`#544`), the power-cut test (`#545`), journal size and measurements (`#546`) |
| 8 | `mx-transport-udp`, `mx-crypto-link` (D-134, D-240, D-256), Zenoh transport | in progress (PRD `#467`). In `main`: the UDP and Zenoh transports, the separate Zenoh CI job, shared-key link encryption (AES-256-GCM or XChaCha20-Poly1305, three keys at most with rotation, D-227), `external` and `noise` (`NoiseLink`, not tried on a radio or a small board, D-256), all wired by the host. No mode is on by default. Not done yet: `noise` and key rotation in the `mx-node` program, closing a link on revocation (`#473`), full-stack measurements (`#478`) |
| 9a | Facade `matrix`, JSON metrics export, `mx-adapter-cot` (XML only), Docker demo of 5 nodes on Linux with scripted cuts, then the `format-v1.0` tag last; TAK Protobuf, Conflict Inbox, Prometheus, the rest of the console (`#144`) and the Windows proxy moved after the MVP (D-133, D-242) | in progress (Stage 1 MVP): `matrix` assembles a node driven by the host loop, with a transport supplied by the host (`#180`, `#519`); the CoT adapter is in `main`: TLS client, XML events received as `obs` (`#182`), optional publishing to the TAK server without echo loop (`#183`), restart rule for CoT time (D-211); the `mx-node` program (two nodes, encrypted UDP link, disk journal, TAK server). Not done yet: the Docker demo, the JSON metrics export and the `format-v1.0` tag |
| 11, 13, 9b/14, 15 | Link supervision (`mx-link` + `ScoredPolicy`), full `bench/`, optional HYDRIS adapter/benchmark (D-132), polish & E2E v2 | to come (Stage 2) |
| 10 | Conditional FEC (RaptorQ / sliding RLNC) | not triggered; only planned if slice 6 meets the loss/retransmission criterion, then after slice 11 (D-067) |

**What slice 3 teaches** (course chapters 6 and 7; the choices are in D-114 to D-128, not repeated here, D-111):

- A node is a **machine without I/O**: events go in (a local write, a frame, a clock tick), actions come out (frames to send, updates to publish).
- The log **never holds a write whose causes are missing**. Such a write waits in a small buffer, and the node asks the neighbour that sent it for what is missing, a bounded number of times.
- Every received write goes through **the same gates** (strict decoding, signature, authorised key, clock, log) and the answer is always a **reason**, never a silent drop.
- Waiting is **bounded** everywhere, so a captured key cannot fill the memory; **equivocation** (one key, two parallel branches) is counted, not yet punished.
- A **deterministic simulator** replays a lossy network from a seed: a bug is an issue with its seed.
- Limit kept on purpose: a last write lost with no descendant is only caught by slice 6 reconciliation (D-126).

**What slice 4 teaches** (course chapter 8; the choices are in D-137 to D-160):

- The engine publishes a **merged state**, not the last write: two nodes that received the same writes show the same value, in any order.
- The **type of an entity is in its name** (`set-`, `map-`, `mapset-`, otherwise a register), so no two nodes can merge it differently.
- A write carries a **small mutation** (11 bytes to add to a set); what grows is the signed log, not the state.
- **Revocation is retroactive**: the state is rebuilt without the revoked writes, and the host learns when a value disappears.
- On a small device, a **bounded cache** keeps memory flat; the cost moves to revocation, which must be spread over time (slice 5).

**What slice 5 teaches** (course chapter 9; the choices are in D-161 to D-172):

- **Bounded revocation on class 0** requires both spreading work over `Tick`s (`max_recalc_per_tick`) and **paginating the store** (`entities_by_author_page`), otherwise listing an author's entities alone grows linearly in heap (D-162, D-168).
- **Strict priority with a `Routine` reserve** keeps a `Flash` behind at most one frame already on the wire (66.5 bytes median, 109 bytes p99), while `obs` coalescing drops 95 % of redundant bytes under burst (D-013, D-163, D-169).
- **Custody (`k = 2` custodians distinct from the author)** uses signed, HLC-stamped batched acks (67.8 bytes per secured op at 5 prefixes/ack) so a revoked custodian's post-horizon acks fall away and trigger retransmission to remaining custodians (D-159, D-164, D-170, D-172).
- **Leaf mode** is an independent engine setting (default in class 0, toggleable anywhere): a leaf neither holds custody nor relays others' operations (except `_mx` when fingerprints differ, D-270) and does not count toward `k` (D-165).
- **Deterministic simulation under packet loss catches real protocol bugs**: the 30-seed `mx-sim` scenario with 10–30 % loss caught asymmetric `RegistryFingerprint` loss at `LinkUp` on `SEED=15` (`#320`), fixed with a bounded anti-ping-pong reply.

**What slice 5b teaches** (course chapter 10; the choices are in D-173 to D-177):

- **Write-only, *fail-closed* prefix ACLs (`AccessPolicy`)** isolate who can write under each relative prefix (`""`, `"c42"`, `"c42/state/track"`) without breaking custody or relaying: a custodian needs no write right on an entity to issue a valid custody ack (`03`), and ACL retractions reuse the same horizon rule, spread CRDT recalculation (`M_recalc` flat at 25.9–27.0 Ko median on host) and relay filter as key revocations (D-174).
- **Asymmetric `k_admin` governance works without synchronous rounds or FROST**: storing full `(target, author, op_hlc, horizon)` records lets `mx-registry` evaluate 1-admin urgent revocations alongside `k_admin`-admin locks (`horizon == 0` or depth `> Δ = 24 h`, burst quota `R_max = 3` distinct targets per fixed 1 h HLC bucket, and non-circular recovery invalidating a compromised admin's field operations) commutatively and order-independently (D-135, D-175).
- **Optional `expires_at` fits in 196 bytes (172–178 o full name, 145 o `ShortNameId`)** and merges by union so renewal is a single enrolment, while acknowledging its anti-theft limit: because an author chooses its HLC, a stolen key still requires horizon revocation (D-176).
- **Self-contained equivocation proofs + local heads ceiling bound a captured key without banning**: `entity_ops` makes detection independent of arrival order, `EquivocationProof` exports off-wire (355 o at 0 parent, 423 o at 1 parent) for operator inspection, and `max_heads_per_author` (`8` class 0 / `16` default) contains branch bombs locally (`Refusal::TooManyHeads`, trade-off tracked in `L-21`, D-177).
- **39 of 40 form-3 `_mx` wire combinations fit inside 196 bytes**: the sole overshoot (200 o) is an ACL retraction on a 20-byte prefix with an 8-byte theatre in full name, which drops to 167 o with `ShortNameId` (`docs/RESULTATS.md`).

**What slice 6a teaches** (course chapters 11, 7 and 2; the choices are in D-179 to D-192):

- **Compare, do not resend**: nodes compare fingerprints of ranges of operations and only descend into ranges that differ, so the cost follows the difference, not the size of the log. The responder keeps no state and works under a cap (D-181, D-183).
- **The hypothesis "ranges win everywhere" fell**: on recent differences (after a cut) `Range` wins in the 34 cells of the grid; on scattered differences at 10 % it costs 1.6 to 2.4 times the heads exchange with 200-byte frames. Source: `docs/RESULTATS.md`, section "Tranche 6a" (pure `Reconciler`, no loss; measured before the slice 6b tuning `#404`, D-203). **Under loss, in the full engine** (10 000 operations, 9.6 kbit/s, bursts of 30 %, 1 % of recent differences): `Range` converges on 101 seeds out of 101, median 1 365 s; `NaiveHeads` on none in 6 h. `Range` also fails at 10 % of scattered differences (0 out of 13 in 6 h): slow catch-up is the known weak point (L-25).
- **A lost message must not kill a session**: queue per link, resend of the last unanswered request (at most 4, delay from the measured round trip), and spacing of vain sessions. Before this, `S1` converged on 0 seeds out of 12 and `S2` on 3 out of 12; after, 12 out of 12 on both, and 48 out of 48 on 48 further seeds (D-189, D-190).
- **Do not trust the host clock blindly**: a floor at start, a wall-clock versus monotonic comparison at each dated event, and a quorum of peers; the node goes into holdover instead of stopping (D-182, D-187).
- **Measure on a simulator that looks like a radio link**: throughput, bounded queue, bursty loss, per-node clocks and TOML scenarios, replayable from a seed (D-182). Known limits: L-22 to L-27.

Slice 9a puts the direct CoT adapter (`mx-adapter-cot`, D-125, D-132) and a generic demo first in Stage 1 MVP, while `mx-adapter-hydris` and slice 14 move to optional Stage 2 adapters (`T9b`/`T14`, D-132).

Execution order and measurements of each slice: `docs/PLAN.md` §1. Crates for future slices already exist as empty skeletons.

**The four numbers that will judge the project** (D-060): bytes per operation; catch-up bytes against a naive method; latency of a `Flash` under load; reconvergence of HYDRIS alone against HYDRIS with mx.

**Known limits** and leads: `docs/LIMITES.md` (size, no end-to-end encryption, captured key, clocks, CRDT growth, post-quantum…).

## 7. How the project is built

- **In vertical slices**, each tested end to end and finished with a measurement.
- **With AI agents**, following Matt Pocock's method (`CLAUDE.md`): scoping with the project lead (`/grill-with-docs`), specification as a parent issue, tickets as sub-issues; one `dev-tdd` agent per ticket, in TDD; review on two axes (standards, conformity to the ticket). **Only the project lead merges.**
- **Defensive code** (`docs/agents/rust.md`): no panic possible in the core, typed errors, an invalid value cannot exist ("parse, don't validate").
- **Verified in several ways**: property tests (`proptest`), reference vectors frozen byte by byte, fuzzing (`fuzz/`), mutation tests (`cargo mutants`), Linux and Windows CI (`scripts/ci.sh`, compiler pinned in `rust-toolchain.toml`).

## 8. Where to start

1. This file, then `README.md` to run the local CI, then the course [`docs/course/`](docs/course/README.md): one chapter per technology, with the crate map.
2. `GLOSSARY.md`: the vocabulary, to keep open.
3. `docs/ARCHITECTURE.md` §1 to §5 (the model and the flows) and [`docs/FORMAT.md`](docs/FORMAT.md) (the byte-for-byte normative wire specification).
4. The per-crate READMEs (`crates/mx-core/README.md`, `crates/mx-crypto/README.md`, `crates/mx-ports/README.md`, `crates/mx-registry/README.md`), then the code of `mx-core` and `mx-crypto` with their tests (`crates/*/tests`): the tests show usage better than the docs do.
5. The measurement examples: `crates/mx-crypto/examples/surcout/` (`cargo run -p mx-crypto --example surcout`, real envelope sizes) and `crates/mx-core/examples/etude_hlc/` (`cargo run --release -p mx-core --example etude_hlc`, HLC drift study), `scripts/mesures-crdt.sh` (CRDT delta and growth) and `scripts/mesures-classe0.sh` (class 0 profile).
6. `docs/PLAN.md` and the parent issue of the current slice, before taking a ticket.
7. `docs/DECISIONS.md` as needed: search for the D-NNN cited in the code or in an issue.

## Maintenance of this file

This file explains in plain language; it decides nothing. It is updated at the end of each slice (progress status, new key ideas) and whenever a decision changes a concept presented here.
