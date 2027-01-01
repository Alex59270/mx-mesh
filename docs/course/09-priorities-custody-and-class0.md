# 9. Priorities, custody and keeping class 0 flat

## The problem

After slice 4, every node merges CRDTs and enforces revocation horizons, but three gaps remain:

1. **Class 0 freezes on revocation**: rebuilding 1 000 entities in one event took 126 ms on the
   host and allocated a list proportional to the author's entity count.
2. **No emission order**: an urgent `Flash` alert waited behind `Routine` traffic, each frame
   carried a single item, and a noisy neighbour could flood parent requests (`L-13`).
3. **No durability outside the author**: if a node wrote a `state` operation and was destroyed
   before others copied it, the write was lost and the host never knew whether it was safe.

## Keeping class 0 flat: spread revocation and paginated store

In `EngineConfig::class_0()`, revocation recomputation is capped to `max_recalc_per_tick` entities
per `Tick` (default 8; unlimited in larger classes, D-162). Any entity touched by an event
(admission, read, emission) is rebuilt on demand first, outside the budget. While an entity waits,
its revoked writes are never relayed, and the host sees a stale value for at most
`ceil(N / budget)` ticks (`L-19`).

Spreading alone kept a linear heap term (~120 bytes per entity) because `Store::entities_by_author`
returned the entire list at once. Adding paginated traversal (`Store::entities_by_author_page`,
D-168) brought the revocation heap peak `M_recalc` to a flat ~25 Ko across 64, 256 and 1 000
entities, with `T_recalc` around 0.8–0.9 ms on the host (`docs/RESULTATS.md`, slice 5). Physical
microcontroller verification is not done yet (`#283`, to be reopened when the board arrives; D-158).

## Ordering the wire: `mx-sched`, composite frames and `LinkUp` bootstrap

`mx-sched` implements the frozen `Scheduler` port (`Outgoing` enum, D-167) with three rules
(D-013, D-163, D-169):

- **Strict priority with `Routine` reserve**: `Flash` > `Immediate` > `Routine`, with a 5 %
  configurable reserve so `Routine` is never starved indefinitely (delaying a queued `Flash` by at
  most one `Routine` frame). Under `Routine` saturation, a `Flash` waits only for the frame already
  on the link (66.5 bytes median, 109 bytes p99; `docs/RESULTATS.md`).
- **Coalescing and composite frames**: queued `obs` for the same entity replace each other (saving
  95 % of bytes in the burst benchmark), and multiple small items (operations, custody acks, parent
  requests, `NameHint`, registry fingerprints) pack into a single composite frame (`02`,
  `docs/FORMAT.md` §11) up to the frame budget.
- **Parent requests and bootstrap**: parent requests inherit the waiting operation's priority,
  switch neighbours after 3 failed retries, and are rate-limited per link (`L-13`). On `LinkUp`,
  nodes exchange a registry fingerprint (`05`, D-171) and sync `_mx` in `Flash` before regular
  traffic; an asymmetric loss of the reply is recovered on retry with a bounded anti-ping-pong cap
  (`#320`). Since slice 6b, new `_mx` operations are also relayed and the fingerprint is sent again
  periodically (D-195, D-200). Self-certifying `NameHint` frames (`04`) are decoded and verified on receipt.

## Not losing `state`: `mx-custody` and leaf mode

`mx-custody` (`StaticPolicy`, D-054, D-159, D-164) enforces `k = 2` custodians **distinct from the
author** for `state` and `_mx` (`k = 0` for `obs`):

- Custodians batch up to 5 16-byte `OpId` prefixes into a signed, HLC-stamped custody ack (`03`,
  `docs/FORMAT.md` §11), costing 67.8 bytes median per secured op at `k = 2` (`docs/RESULTATS.md`).
- When `k` valid custodians have acknowledged an operation, the engine emits `Action::Secured`.
  Until then, the author retransmits to pending custodians with exponential backoff and a per-class
  byte budget, pausing when links are down and re-arming on `LinkUp` (D-170).
- If a custodian is revoked, its acks invalidated by the horizon (including total cut-off at
  horizon 0) drop away regardless of arrival order: affected operations emit `Action::Unsecured`
  and retransmit to remaining custodians. If fewer than `k` valid custodians remain,
  `Engine::is_k_unreachable()` reports it without halting the node (D-172, `L-20`).
- **Leaf mode** (`EngineConfig::leaf`, D-165) is active by default in `class_0()` and toggleable in
  any class: a leaf neither holds custody nor relays other nodes' operations on reception or on
  request, and `Guardian::leaf` entries do not count toward `k` at assembly. The registry is the
  exception: when a neighbour's fingerprint differs, a leaf sends its stored `_mx` operations like
  a full node (D-270).

## Where to read it in the code

- `crates/mx-sched/src/lib.rs` and `crates/mx-engine/src/{frame,bootstrap,parents}.rs`: scheduler,
  composite frames, `LinkUp` bootstrap, parent request budgets.
- `crates/mx-custody/src/lib.rs` and `crates/mx-engine/src/custody.rs`: `StaticPolicy`, `Guardian`,
  HLC-stamped acks, revocation and retransmission.
- `crates/mx-sim/tests/custody.rs`: 30-seed multi-node scenario with cuts, custodian revocation and
  10–30 % packet loss (`#296`).
