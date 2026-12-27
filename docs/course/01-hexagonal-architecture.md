# 1. A core with no I/O: hexagonal architecture

## The idea

An mx node does three kinds of things: **decide** (accept an operation, choose what to send), **talk to the world** (network, disk, clock) and **serve a host** (HYDRIS). Hexagonal architecture separates the first from the other two:

- the **core** decides, without ever touching the network, the disk or the clock;
- it talks to the outside through **ports**: interfaces (*traits* in Rust);
- **adapters** implement these ports for a specific world: Zenoh or a simulated network, redb or memory.

```
                 ┌──────────── adapters ───────────────┐
   host ─► Adapter                                      Transport ◄─► network (Zenoh | simulated)
                 │   ┌──────── core ────────┐           │
                 └──►│ events ─► actions    │◄──────────┘
                     └──────────┬───────────┘
                              Store ◄─► storage (redb | memory)
```

The core is a **state machine**: it receives an event ("frame received", "it is such-and-such a time") and returns actions ("send this", "store that"). Even the time is **given** to it: it never reads it itself.

## Why it is central for mx

1. **Deterministic simulation.** Since the core reads neither clock nor network, we can run 50 nodes in a single program, with virtual time and cut-offs drawn from a seed. Same seed, same run, byte for byte: a bug can be replayed at will (`mx-sim`, since slice (tranche) 3).
2. **Host independence.** The core imposes neither an async runtime nor a transport: an integrator plugs in their own.
3. **Simple tests.** We test the core with port doubles, without a network.

## In the code

- The ports: `crates/mx-ports/src/lib.rs` — `Signer`, `Store`, `Scheduler`, `CustodyPolicy`, `Reconciler`, `Transport`, `Adapter`, `AccessPolicy`, and `OrderHandler`, deliberately empty (the `order` class is rejected).
- Not every trait in the core is a port: `Resolver` (`crates/mx-core/src/compressed.rs`) is a **pure trait** of `mx-core` rather than a port in `mx-ports` (D-103), just as CBOR encoding and cryptographic verification are pure functions rather than ports.
- The port contract is frozen by tests: `crates/mx-ports/tests/`.
- Implementations today: `Signer` (`Ed25519Signer`, `mx-crypto`), `Store` (`mx-store-mem`), `Scheduler` (`mx-sched`), `CustodyPolicy` (`mx-custody`), `Reconciler` (`mx-sync`), `AccessPolicy` (`mx-registry`, `mx-ports`). `Adapter` is written by the host. No real `Transport` is in `main` yet; persistent storage arrives in slice 7a.
- **The rule is verified, not just written**:
  - `cargo run -p xtask -- check-deps` refuses a core crate that depends on Zenoh, an async runtime, storage or a randomness source (`xtask/src/`);
  - `cargo run -p xtask -- check-core-lints` checks the no-panic lint block on every core crate, and `cargo run -p xtask -- check-hygiene` checks workspace hygiene;
  - `crates/mx-core/tests/no_clock.rs` checks that `mx-core` never reads the clock.

## Going further

- `docs/ARCHITECTURE.md` §4: the layers and the dependency rule.
- D-002 (synchronous core without I/O), D-017 and D-035 (dependency rule), D-031 and D-051 (refined and frozen `mx-ports`), D-103 (`Resolver` kept pure in `mx-core`).
- Alistair Cockburn, *Hexagonal architecture* (2005), the original article.
