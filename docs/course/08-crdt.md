# 8. Merging without a referee: CRDTs, revocation and a bounded memory

## The problem

Two nodes are cut off from each other. On each side, someone edits the same entity: one adds a
unit to a group, the other removes another unit, a third sets a frequency. When the link comes
back, every node must show **the same result**, whatever the order in which the writes arrive,
and **without a central server** deciding who is right. Chapter 6 gave us a log that knows who
wrote after whom; this chapter turns that log into a value.

## The idea: a merge rule that cannot disagree

A **CRDT** (conflict-free replicated data type) is a data type with a merge rule that is
commutative, associative and idempotent: merging A then B, or B then A, or A twice, gives the same
state. Any two nodes that received the same writes publish the same value. Before slice 4, the
engine published the content of the last operation; now it publishes the **merged state** of the
entity (`mx-crdt`, D-061, D-149).

| Type | What it holds | Rule on a conflict | Typical use |
|---|---|---|---|
| LWW register | one opaque value | a write that knew the other replaces it; between concurrent writes, the larger `(hlc, author, OpId)` wins | the status of a unit, a whole HYDRIS/CoT object (D-132) |
| OR-set | a set of elements | a remove only erases the adds it has seen; a concurrent add **survives** ("add wins", D-139) | members of a group, active alerts |
| OR-map | a dictionary key → value | each key merges on its own; removing a key follows the OR-set rule | a configuration (`map-`), groups of lists (`mapset-`) |
| `obs` | the latest value | the larger `(hlc, author, OpId)` wins; no log, loss allowed (D-007) | a position |

The "seen" in "erases the adds it has seen" is exactly the causal log of chapter 6: an add is
covered by a remove when it is one of the remove's **ancestors** in the DAG. The question is
answered by walking the log (`causal.rs`), which is why its cost was measured.

## Where the type comes from: the name

Merge rules are incompatible between types: if two nodes merged the same entity with two different
rules, they would diverge forever. So the type must be known **the same way on every node, before
the first write**. It is read from the fourth segment of the entity name (D-150, D-155):

```text
/t1/c1/state/set-units/u1     OR-set
/t1/c1/state/map-cfg/n1       OR-map with LWW values
/t1/c1/state/mapset-grp/n1    OR-map with OR-set values
/t1/c1/state/unit/u1          LWW register (anything else)
```

The rejected alternative ("the first write decides") fails on two concurrent first writes of
different types: nothing could tie-break them.

## Small writes: mutations, not states

A `state` write carries a **mutation**, not the whole state: "add element x", "set key k to v".
On the wire it is a tiny canonical CBOR array inside the content of the operation (`[tag, …]`,
`docs/FORMAT.md` §9); the v1 envelope does not change by a byte. A mutation whose tag does not
belong to the type of the name is refused with a reason (`validate_payload`).

Measured (`docs/RESULTATS.md`, slice 4, `payload_bytes`): adding to a set costs 11 bytes against
154 bytes of published state; setting a map key, 32 bytes against 556. A register gains nothing
(40 bytes against 36): its mutation *is* its value.

## What grows, and what does not

The worry of `L-5` / `R-10` was that CRDT state grows forever. With complete delivery, it does
not: the retained state follows the **live** elements (about 69 bytes per live element of a set,
stable from 100 to 1,000 operations). What grows without bound is the **log**: 176 to 211 bytes
per stored operation, almost all of it the signed envelope. Purging the log needs to know which
nodes are dead: that is slice 7a (D-140, D-153). The retained size is measured by
`EntityState::retained_bytes()` (#271).

## Revocation rewrites the past (a little)

When a key is captured, an administrator lowers its **horizon** (chapter 6, D-028): writes of
that key after the horizon are invalid. Slice 4 makes this retroactive for what was already
received (D-138): in the same event, the engine rebuilds the state of every entity of that author
without the revoked writes, and publishes what changed. A revoked remove makes the element
reappear; a revoked `obs` leaves the entity without a value, which the host learns through
`Action::Retract` (D-156).

The store keeps a single `obs` per entity. When a revocation invalidates it, the node removes it
from the log (`Store::remove_obs`, D-235), so an older honest `obs` is stored, relayed and
reconciled. An access rule can be cancelled, so it removes nothing: an `obs` older than the one it
excludes is applied and published but not stored (`Ingestion::AppliedNotStored`, `L-16`).

## A bounded memory for small devices

A class 0 node (a microcontroller with 128 to 512 KB of RAM, D-131, D-158) cannot keep the state of
every entity. The **state cache** is bounded (8 entities in `EngineConfig::class_0()`): the least
recently used entity is evicted and rebuilt from the log when needed (D-142). The result never
changes, only the memory (#239). Measured on the host (#241): the class 0 engine retains about
20 KB outside the log, whatever the number of entities.

The price shows on revocation: rebuilding evicted entities makes the recomputation 12 times
slower (126 ms instead of 10.5 ms for 1,000 entities on a PC), and it needs about 2.2 KB of
temporary heap per entity, whatever the cache. On a small device this would freeze the node. The
fix, **spreading the recomputation over several ticks**, is required before any "class 0" claim and
is planned for slice 5 (D-160, #275).

## Where it lives and what proves it

| Piece | Code | Proof |
|---|---|---|
| mutations, type by name | `crates/mx-crdt/src/mutation.rs` | `crates/mx-crdt/tests/crdt/mutation.rs` |
| register, OR-set, OR-map | `crates/mx-crdt/src/{register,orset,ormap}.rs` | merge laws and convergence on every valid causal permutation: `crates/mx-crdt/tests/crdt/laws.rs` (proptest, D-140) |
| merged state in the engine, revocation | `crates/mx-engine/src/{merge,engine}.rs` | `crates/mx-engine/tests/engine/{merge,revocation,revocation_property,state_cache}.rs` |
| partitions on a lossy network | `crates/mx-sim/tests/crdt_partition.rs` | 5 scenarios × 30 seeds, no divergence (#267) |
| measurements | `crates/mx-sim/examples/mesures_crdt/`, `mesures_classe0/`, `tools/mesure-alloc/` | `docs/RESULTATS.md`, slice 4 sections |
