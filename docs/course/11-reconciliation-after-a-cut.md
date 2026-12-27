# 11. Catching up after a cut: range reconciliation

## The problem

Two nodes lose their link for ten minutes. Each one keeps writing. When the link comes back, each holds operations the other has never seen. Chapter 6 already covers one case: a received write whose parents are missing waits, and the node asks for them. That does not help when **nothing received points at the missing writes**. A write lost with no descendant stays invisible (D-126).

So the nodes must **compare their logs** and send each other what is missing. Two naive ways exist:

- send every identifier of the log and let the other side compare: the cost follows the **size of the log**;
- exchange only the heads and walk back through parents: the cost follows the **shape of the history**.

Range reconciliation tries to make the cost follow the **size of the difference**. On a link at 1 kbit/s, a frame of 200 bytes lasts 1.6 s: every byte counts.

## Comparing by ranges and fingerprints

Every operation has a **position**: its HLC (chapter 2), then its `OpId` (chapter 4). All the operations of a node line up in one order on this position (`docs/FORMAT.md` §11).

The idea, in four steps:

1. A node announces a **range** of positions and a **fingerprint** of what it holds there: a hash of the sum of the `OpId`s in the range and of their count. By default the fingerprint is 16 bytes; 8 bytes can be chosen for small links.
2. The other node computes the fingerprint of the same range. **Same fingerprint: the range is equal**, and nothing else is sent. One answer settles thousands of operations.
3. **Different fingerprint**: the range is cut into as many parts (2 to 16) as their fingerprints fit in the frame (D-203), and each part is answered with its own fingerprint.
4. A range small enough to fit in one frame is sent as a **list of `OpId`s** (at most 32 by default, D-203). Each side then knows what to send and what to ask.

The fingerprint construction is the one of `negentropy`, which serves as an oracle in the tests of `mx-sync` (D-183). The cost thus follows the number of **differing ranges**, not the size of the log.

The reconciliation covers the application operations only. The key registry (`_mx`) keeps its own bootstrap by fingerprint (frame `05`, chapter 9). The work is done in **two passes**: first `Flash` operations, then `Immediate` and `Routine` together, so that urgent data catches up first. A message never mixes two passes.

## A stateless responder, a bounded initiator

The node that opens the exchange is the **initiator**. It opens a **session**, identified by a number it chooses, and keeps only a few of them (4 by default; the oldest is dropped when the limit is hit). A session is also bounded in memory on class 0.

The node that answers keeps **no state**. It answers each message from its log alone, with a **work cap per message** (1 024 units by default, where a unit is a digest call or an element read). A hostile neighbour cannot make it do unbounded work on one message (D-181, D-183).

The frame is type `06`, canonical CBOR like every other frame (`docs/FORMAT.md` §11). It never exceeds the frame budget.

## When a message is lost

On a lossy link, a lost message must not kill a session of twenty exchanges. The engine (`mx-engine`) keeps, **per link**, the last request of a session that got no answer. A request is a message whose sender waits for a reply (`mx_sync::is_request`).

- No answer after a delay: the request is **sent again, identical**, at most four times. The delay doubles at each resend, up to 120 s, then the session is given up.
- The delay is **four times the smoothed round-trip time**, between 2 s and 120 s. Only exchanges that were not resent are measured. A fixed delay was tried and measured worse on the two scenarios (D-190).
- A reply identical to the one just processed is ignored, once per resend. Otherwise a needless resend would make the session run twice.
- The first request of a session is not resent: the period reopens it.

Messages received faster than the engine can process them wait in a **queue per link**, as long as the cap `sync_messages_per_tick` (16 by default). `Engine::next_deadline` then asks for an immediate `Tick`. A full queue drops the message. This replaces an older behaviour where the excess was simply ignored.

What this does not cover: the first request, and the operations sent after a session ends, travel without an acknowledgment. A loss there costs one period, not the whole session (`docs/LIMITES.md`, L-24).

## Spacing out: not asking again for nothing

The engine reopens a reconciliation on each link every `sync_period` (30 s by default), at the `Tick` or the frame that follows the deadline. A difference that **cannot be resolved** would then cost the same bytes every 30 s: for example an operation that is revoked, refused, or too large for the link.

A finished session is called **vain** when the sets differed, and yet the link neither queued an operation nor saw a new one inserted. After a vain session, the link's period **doubles**, up to `sync_period_max` (1 h by default). It returns to `sync_period` on `LinkUp` and as soon as a new operation is inserted (D-189).

Measured on `mx-sync` alone, with 5 000 shared operations and frames of 200 bytes: an unresolvable difference of 1 operation costs 3 538 bytes per session. Over one hour, two nodes where one holds a revoked operation exchange 56 `06` messages instead of 968 (test `reconcile`, D-189).

## One budget per link

The frame budget is no longer unique. The engine keeps a `FrameBudget` **per link** (`Engine::set_link_frame_budget`), and falls back on `EngineConfig::frame_budget` (200 bytes) otherwise. An operation larger than the budget of a link is **skipped on that link**, and left out of the reconciliation sent there, so that it is not asked again and again (D-180).

## How it compares with heads exchange

Three `Reconciler` implementations share the same frame, the same passes and the same budget (`mx-sync`):

| Name | What it does |
|---|---|
| `RangeReconciler` | ranges and fingerprints, the default |
| `NaiveHeads` | each peer reads the heads of the other and walks back through parents; the baseline of slice 6 |
| `NaiveIds` | sends all identifiers by chunks; a second baseline |

`Engine::with_reconciler` swaps the default one. The grid of slice 6a was measured on the pure `Reconciler`, with no network and no loss (`docs/RESULTATS.md`, section "Tranche 6a"), before the slice 6b tuning:

- **Recent differences, as after a cut: `Range` wins in the 34 cells.** The byte ratio `NaiveHeads / Range` goes from 1.85 to 113.8 on the main grid.
- **Scattered differences: the picture reverses.** At 10 % of differing operations, `Range` costs 1.6 to 2.4 times `NaiveHeads` with a 200-byte budget.
- With a 1 200-byte frame, `Range` costs *more* than with 200 bytes on scattered differences. Cause (reviewed): a range becomes a list as soon as it fits in the frame, and only 3 identifiers fit at 200 bytes against 35 at 1 200 (`docs/RESULTATS.md`). Slice 6b changed the split and capped lists (#404, D-203): it gains on scattered differences and costs more round trips on some recent ones (`docs/RESULTATS.md`, section "Tranche 6b").

So the hypothesis "ranges are the cheapest everywhere" is false: the verdict depends on the profile of the differences.

The full engine was then measured in `mx-sim`: 10 000 shared operations, three nodes, 9.6 kbit/s links (`docs/RESULTATS.md`, section "Tranche 6a : chiffre clé n° 2 sous perte"). Times are medians.

| Difference to catch up | Loss | `Range` | `NaiveHeads` |
|---|---|---|---|
| 1 %, recent, both sides | none | 70 s | 2 960 s |
| 1 %, recent, both sides | bursts, 30 % on average | 1 365 s, 101 seeds out of 101 | 0 out of 101 in 6 h |
| 20 %, recent, one side only | bursts, 30 % on average | 10 300 s, 13 out of 13 | 0 out of 13 in 6 h |
| 10 %, scattered, both sides | bursts, 30 % on average | **0 out of 13 in 6 h** | 0 out of 13 in 6 h |

- **Under loss, the first question is "does it finish?", not "how many bytes?"** A full `NaiveHeads` session takes about 21 000 messages per node, so a lossy link almost always interrupts it, and it starts again.
- **`Range` finishes, but slowly.** Catching up after a long cut is the weak point to watch (`docs/LIMITES.md` L-25).

## In the code

- `crates/mx-sync/src/`: `core.rs` (stateless responder), `range.rs` (`RangeReconciler`), `heads.rs` (`NaiveHeads`), `ids.rs` (`NaiveIds`), `frame.rs` (frame `06`), `fingerprint.rs`, `pos.rs`, `config.rs` (`RangeConfig`, `WorkLimits`).
- `crates/mx-engine/src/engine/sync.rs`: periods, queue, resend. `EngineConfig`: `reconcile`, `sync_period`, `sync_period_max`, `sync_messages_per_tick`.
- Proofs: `crates/mx-engine/tests/engine/reconcile.rs`; `crates/mx-sim/tests/{s1_s2,reconcile_idle}.rs`; the grid is the bench `grille` of `mx-sync` (`sh scripts/mesures-grille.sh`).

## Going further

- `docs/FORMAT.md` §11 (frame `06`, byte for byte); `docs/INTEGRATION.md` (what the host does with `next_deadline`).
- D-056, D-066, D-181, D-183 (protocol and dependencies), D-188 (baselines), D-189 (spacing), D-190 to D-192 (queue, resend, caps, small batches); `docs/LIMITES.md` L-23 to L-27.
