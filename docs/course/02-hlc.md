# 2. A clock that does not lie too much: the HLC

## The problem

To know which write is the most recent, we need dates. But in the field:

- node clocks drift (several seconds, no guaranteed NTP);
- a clock running behind can produce an "older" write than one it has already seen.

A **logical clock** (Lamport) resolves the order but loses the notion of real time. A physical clock keeps real time but lies about the order. The **HLC** (*Hybrid Logical Clock*, Kulkarni et al., 2014) combines the two.

## How it works in mx

An HLC is a 64-bit integer:

```
 ┌──────────── 48 bits ────────────┬──── 16 bits ────┐
 │ Unix milliseconds (real time)   │     counter     │
 └─────────────────────────────────┴─────────────────┘
```

Comparing two HLCs means comparing two integers: the time first, then the counter.

**Local write** (`local_write`): the new HLC is the larger of "last HLC + 1" and "physical time, counter at 0". If the physical clock moves forward, we follow it; otherwise the counter goes up. When the 16-bit counter saturates (`65 535`), adding 1 carries into the millisecond (`+1`) and resets the counter to `0` (D-042); only exhausting the full 64-bit integer (`u64::MAX`) fails with `HlcError::Exhausted`. The HLC never goes backwards.

**Receive** (`receive`): we take the larger of our HLC and the received HLC, plus 1, without going below the physical time. Thus, everything we write after reading an operation is dated **after** it: the cause-and-effect order is respected.

**Drift guard**: a received `obs` whose HLC exceeds "now + 10 minutes" (`DEFAULT_MAX_CLOCK_DRIFT`) is rejected. Without it, a node with a clock far ahead (or a hostile one) would win every "last write wins" merge. `state` and `_mx` operations have no such ceiling (D-137): rejecting them would keep two honest nodes from converging. For every class, a **pull ceiling** (`DEFAULT_MAX_CLOCK_PULL`, 5 s) keeps a far-ahead HLC from dragging the local clock along.

Example: my HLC is `(1000 ms, 3)`, the physical time is 1000 ms, and I receive `(1002 ms, 0)`; new HLC: `(1002 ms, 1)`. If I receive an `obs` dated `(700000 ms, 0)` at 1000 ms, the drift exceeds 10 minutes: rejected.

## What the HLC is not

**It is not proof of date.** A captured node can sign almost any HLC, including one in the past (backdating); only `obs` have a ceiling on future dates. That is why revocation uses a horizon chosen by the administrator (D-028), and why `docs/LIMITES.md` (L-4) studies long partitions, where two honest nodes can drift by more than 5 s.

The slice 2 HLC study (`docs/RESULTATS.md`, D-090) measured false rejections on 16 isolated nodes across 1 000 seeds: because **both** clocks drift, at ±20 ppm the 5 s ceiling is crossed as early as **1.45 days** (twice as fast as a single-clock estimate), with a median of **3.33%** of honest pairs rejected at 2 days and **37.08%** at 10 days. Slice 4 used these figures to drop the ceiling on `state` and `_mx` and to raise it to 10 minutes for `obs` (D-137).

## When the host clock itself is wrong (slice 6a)

The HLC follows the physical clock of the host. If that clock is reset to 1970 after a reboot, or jumps forward, the node would date its writes wrongly, and because the HLC never goes backwards, a single write dated far ahead can block the clock of the node for good. So the engine **watches the host clock** (D-182, D-187).

Every dated event (`LocalWrite`, `FrameReceived`, `LinkUp`, `Tick`) carries a `HostTime`: the Unix time and the monotonic time, **read together**. The monotonic time only moves forward and does not jump. The engine compares the two at each event, before dating anything.

- **At start**: the clock must not be below a **floor**, the later of the build date of the program and the HLC of the last operation signed by this node itself. The maximum HLC of the whole store is not used: a compromised peer could poison it. A node switched off for a long time raises no false alarm.
- **While running**: a gap between the wall clock and the monotonic time larger than a tolerance (1 s, plus a thousandth of the elapsed time) is a **jump**.
- **Peers**: at least two distinct authorised authors, agreeing with each other, who date their operations far from our time, tell that **our** clock is late or early. Only causal proofs count, never a delivery delay (D-184, D-185). A late clock is diagnosed from the window of `obs` (10 minutes by default); an early clock, from custody acks dated 6 h before the operation they acknowledge.

The reaction is `Action::ClockFault`. The node enters **holdover**: it keeps working and dates its operations from the monotonic time, so it never stops and never rejects `state` or `_mx`. It leaves holdover when the wall clock follows the monotonic time again for a few consecutive `Tick`s, or when the host confirms the time (`Engine::confirm_wall_clock`), for example after an NTP or GPS correction.

Two cases stay uncovered, and the project says so: a start already in the future, and a late clock that issues operations before a future revocation horizon (`docs/LIMITES.md`, L-22). What the host must do for each fault is in `docs/INTEGRATION.md` (section "Horloge de l'hôte").

In the simulator, each node has its own clock (offset, drift, jumps, sleeps), which lets scenarios play these faults (`crates/mx-sim/tests/{clock,node_clock,sleep}.rs`, chapter 7).

## In the code

- `crates/mx-core/src/hlc.rs`: `Hlc`, `UnixMillis`, `local_write`, `receive`, typed errors (time outside 48 bits, drift exceeded, 64-bit HLC exhausted — `HlcError::Exhausted` only at `u64::MAX`, while a saturated 16-bit counter advances the millisecond by `+1` and resets to `0`, D-042); no panic possible.
- `crates/mx-core/tests/hlc.rs`: unit and property tests, including `saturated_counter_advances_the_millisecond` and "the HLC is strictly increasing".
- `crates/mx-engine/src/clock_guard.rs`: `ClockGuardConfig` and the guard; `crates/mx-engine/src/engine.rs`: `HostTime`, `Action::ClockFault`, `confirm_wall_clock`.
- `crates/mx-core/examples/etude_hlc/main.rs`: deterministic 1 000-seed study backing the slice 2 measurements (`docs/RESULTATS.md`, D-090).

## Going further

- `docs/FORMAT.md` §2.4: the normative layout of the HLC on the wire (the 48-bit and 16-bit split). The drift ceiling is a parameter of `receive`, not part of the format.
- D-008 (in-house 64-bit HLC rather than `uhlc`), D-022 (drift ceiling), D-042 (counter saturation and bounds), D-090 (slice 2 HLC drift study), D-137 (drift window of `obs`), D-182, D-184, D-185 and D-187 (host clock guard).
- Kulkarni, Demirbas et al., *Logical Physical Clocks* (2014).
