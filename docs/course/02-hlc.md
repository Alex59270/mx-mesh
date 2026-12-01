# 2. A clock that does not lie too much: the HLC

## The problem

To know which write is the most recent, we need dates. But in the field:

- node clocks drift (several seconds, no guaranteed NTP);
- a clock running behind can produce a "older" write than one it has already seen.

A **logical clock** (Lamport) resolves the order but loses the notion of real time. A physical clock keeps real time but lies about the order. The **HLC** (*Hybrid Logical Clock*, Kulkarni et al., 2014) combines the two.

## How it works in mx

An HLC is a 64-bit integer:

```
 ┌──────────── 48 bits ────────────┬──── 16 bits ────┐
 │ Unix milliseconds (real time)   │     counter     │
 └─────────────────────────────────┴─────────────────┘
```

Comparing two HLCs means comparing two integers: the time first, then the counter.

**Local write** (`local_write`): the new HLC is the larger of "last HLC + 1" and "physical time, counter at 0". If the physical clock moves forward, we follow it; otherwise the counter goes up. The HLC never goes backwards.

**Receive** (`receive`): we take the larger of our HLC and the received HLC, plus 1, without going below the physical time. Thus, everything we write after reading an operation is dated **after** it: the cause-and-effect order is respected.

**Drift guard**: a received HLC whose time exceeds "now + 5 s" (`DEFAULT_MAX_DRIFT_MS`) is rejected. Without it, a node with a clock far ahead (or a hostile one) would win every "last write wins" merge.

Example: my HLC is `(1000 ms, 3)`, the physical time is 1000 ms, and I receive `(1002 ms, 0)`; new HLC: `(1002 ms, 1)`. If I receive `(9000 ms, 0)` at 1000 ms, the drift exceeds 5 s: rejected.

## What the HLC is not

**It is not proof of date.** A captured node can sign any HLC under the ceiling, including one in the past (backdating). That is why revocation uses a horizon chosen by the administrator (D-028), and why `docs/LIMITES.md` (L-4) studies long partitions, where two honest nodes can drift by more than 5 s.

## In the code

- `crates/mx-core/src/hlc.rs`: `Hlc`, `UnixMillis`, `local_write`, `receive`, typed errors (time outside 48 bits, drift exceeded, counter exhausted); no panic possible.
- `crates/mx-core/tests/hlc.rs`: property tests, including "the HLC is strictly increasing".

## Going further

- D-008 (in-house 64-bit HLC rather than `uhlc`), D-022 (drift ceiling).
- Kulkarni, Demirbas et al., *Logical Physical Clocks* (2014).
