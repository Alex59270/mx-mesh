# 6. Never write a line whose causes are missing: the causal log and the waiting buffers

## The problem

A `state` operation cites the writes it knew when it was written: its **parents** (chapter 3). If a node stored a child before its parents, its log would claim "B comes after A" while holding no A. On a network that loses packets, this happens all the time: the child arrives, the parent was lost.

Two rules follow:

- the log only accepts an operation whose parents are **already in the log**, and of the same entity;
- an operation that arrives too early is **not dropped**: it waits, and the node asks a neighbour for what is missing.

Rule 1 is the **causal log** (`mx-dag`). Rule 2 is the **waiting buffers** and the **parents request** (`mx-dag` and `mx-engine`).

## The log: heads, parents, a store underneath

The log does not store anything itself: it calls the `Store` port (chapter 1). In the simulator and the tests, that port is implemented by `mx-store-mem`, a store in memory with no disk.

- **Head**: a `state` operation that no other operation cites as a parent (`GLOSSARY.md`). An entity with a single head has a linear history. After a partition, two nodes may each write on their side: the entity then has several heads, and the next write cites all of them.
- **Insertion**: `insert` checks every parent. A parent absent from the log gives `MissingParents` (and nothing is inserted). A parent that belongs to another entity gives `ForeignParent`: a parent can only come from the same entity.
- **Idempotence**: inserting the same operation twice does nothing (`AlreadyPresent`). A packet received twice has no effect.
- **At most 3 parents** (`MAX_PARENTS`, D-091). With more than 3 heads, the writer first merges them in groups of 3 (`fold_heads`), then cites the merge operations.
- **`obs` stay out of the graph** (D-007): an `obs` has no parents, so losing one never blocks the next. The store keeps **only the latest** `obs` per entity, ranked by `(hlc, author)`; an older one is replaced, and a replayed older one is reported as already present.

Example: A writes `a1`; B writes `b1` citing `a1`. Node C receives `b1` first. The log refuses it with `MissingParents([a1])`. When `a1` arrives, `a1` is inserted, then `b1` can enter.

## Equivocation: a key that writes twice in parallel

An honest author writes on top of what they know: each new operation cites their own previous head. If the log finds, on one entity, **two concurrent heads from the same author**, either the key was copied to two machines, or it was captured. This is called an **equivocation** (`GLOSSARY.md`). `insert_detecting` flags it at insertion, and the engine keeps a counter per author. In slice 3 it only counts; limiting or reporting it is for slice 5 (D-118).

## Waiting buffers, and the parents request

The engine (chapter 7) keeps **two bounded buffers** (D-123), because it does not know the same things about the two kinds of waiting operations:

| Buffer | What waits | Why it waits | Default size |
|---|---|---|---|
| Verified operations | forms 0, 1, 2: signature already checked, but a parent is missing | missing parent | 64 |
| Unverified frames | compressed forms 3 to 5 | a short name, an author or a parent cannot be resolved yet (chapter 5) | 16 |

A compressed operation that cannot be resolved has **no `OpId` yet**, since the `OpId` hashes the full form (chapter 5): so it is filed under the SHA-256 of its envelope bytes. Once its references are resolved, it is **verified again in full**, signature included. We never guess (D-081).

Both buffers are **bounded**: when full, the oldest entry leaves. A captured key that floods the node with orphans cannot fill the memory (limit L-3 in `docs/LIMITES.md`).

**The request.** When an operation waits, the engine sends a **parents request** (frame type `01`) back on the **link it came from**. It lists what is missing: parents by a 16-byte prefix, names by their short ID. At most 8 references per request, which fits the 200-byte frame (`docs/FORMAT.md` §11). The neighbour replies with **ordinary operations**, with no new reply type (D-123): the same frames it would have sent anyway.

**The retries.** A request can itself be lost. On each `Tick`, a request that has not been answered is sent again, with a delay that **doubles** each time (1 s, 2 s, 4 s by default), at most 3 times. After that, the entry is dropped and counted: giving up is better than waiting forever.

**Unknown author.** If the author is not yet in the registry, no request is useful: an enrolment cannot be asked for by fingerprint. The operation waits **without a request** until the enrolment arrives, or until the retries run out (D-127). This holds for every form, so an author's first operation is not lost just because its enrolment came a little later.

## What the log promises, and what it does not

Promised, and tested in the simulator: **every operation that has a received descendant ends up being received** (D-126), even with 30 % packet loss across 10 seeds. A descendant that arrives always reveals what is missing, and the request goes and fetches it.

Not promised: the **last** operation of an entity, lost with no descendant, since nothing cites it. A node cannot discover a loss that leaves no trace. Only the range reconciliation of slice 6 closes that gap, and nodes do not yet relay in slice 3 (D-114).

## In the code

- `crates/mx-dag/src/lib.rs`: `insert`, `insert_detecting`, `fold_heads`, `parents_by_prefix`, `entity_ops`, `WaitingBuffer` (bounded, evicts the oldest), `DagError`.
- `crates/mx-store-mem/src/lib.rs`: `MemStore`, the whole `Store` port, including the latest-`obs` rule and `sync_keys`.
- `crates/mx-engine/src/engine.rs`: the two buffers (`awaiting`, `unverified`), `Retry` (delay doubled, bounded), `answer` (reply to a request), `Ingestion::AwaitingParents` and `AwaitingReferences`. Frame layer: `crates/mx-engine/src/frame.rs`.
- Proofs: `crates/mx-dag/tests/{journal,waiting}.rs` (including invariant tests with `proptest`), `crates/mx-store-mem/tests/` (a generic `Store` contract suite, `tests/contract`, that slice 7 replays on the disk store), `crates/mx-engine/tests/engine/{waiting,unverified}.rs`, and the scenario `crates/mx-sim/tests/lost_parents.rs`.

## Going further

- `docs/FORMAT.md` §11: the frame layer and the parents request (normative). The `GLOSSARY.md` entries *tête*, *opération en attente*, *équivoque*, *demande de parents*.
- D-007, D-091 (parents), D-114 (scope of the slice 3 engine), D-115, D-116, D-118, D-123, D-126, D-127; limits L-3 and L-13 in `docs/LIMITES.md`.
- Slice 3 measurement of insertion speed (D-119): the engine adds 2 to 5 µs per operation to the signature check alone: about 17,400 to 18,400 ops/s with one operation per frame, 173,000 to 226,000 ops/s in batches of 50 (`docs/RESULTATS.md`, section « Tranche 3 », D-119).
