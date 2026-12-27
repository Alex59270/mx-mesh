# 10. Access control, asymmetric governance and equivocation

## The problem

After slice 5, every enrolled key can write to any entity outside `_mx`, a single stolen
administration key can revoke the whole theatre at horizon 0 (`L-3`), enrolments never expire, and
equivocation detection depends on arrival order without bounding a branch bomb (`#89`, `M-10`).
Slice 5b closes these four gaps without touching the frozen v1 envelope or adding synchronous rounds
(D-174 to D-177).

## Prefix access control: `AccessPolicy` and `_mx` ACLs (D-174)

`mx-ports` adds a write-only port `AccessPolicy` (`can_write(&self, author, entity, hlc) -> bool`),
backed by `EntityPrefix` in `mx-core`:

- **Relative prefixes, whole-segment matching**: prefixes omit `/{theatre}` (saving up to 9 bytes
  on the wire) and match complete segments only (`"c4"` never matches `"/t1/c42/..."`), forbidding
  `_mx`, `order` and wildcards.
- **Write-only by design**: access rules apply to `obs` and `state` writes (local writes,
  reception, relay filtering and CRDT recalculation), never to reading or custody. A custodian
  with no write right on `/t1/c42/...` still issues valid custody acks (`03`) that reach
  `Action::Secured`.
- ***Fail-closed* in `_mx`**: `mx-registry::Registry` implements `AccessPolicy` and denies writes
  unless a valid grant (`{0: 2, 2: target, 3: prefix}` on `/{theatre}/_mx/state/acl/{fp}`) matches
  and is not cut by an ACL retraction (`{0: 3, 1: horizon, 2: target, 3: prefix}`, same D-028
  horizon rule). `AllowAll` and `StaticAccessPolicy` remain available for tests and static
  deployments.
- **Bounded recalculation**: an ACL retraction triggers the same paginated, per-`Tick` CRDT
  recalculation (`M_recalc` flat at 26.0–26.6 Ko median on host for ACL retractions, and
  25.9–27.0 Ko across both ACL retractions and `k_admin = 2` admin revocations over 64 to 1 000
  entities, `docs/RESULTATS.md`; physical MCU measurement not done yet (`#283`, to be reopened when the board arrives), D-158) and stops
  relaying and custody-retransmitting revoked writes (D-138, D-162).

## Asymmetric administration threshold `k_admin` and 3 convergent locks (D-135, D-175)

Instead of synchronous threshold signing (FROST), `mx-registry` stores complete revocation records
`(target, author, op_hlc, horizon)` and evaluates `RegistryConfig` deterministically on query:

- **Asymmetric threshold**: `1 <= k_admin <= |anchor|` (default `2` from 3 anchor keys). Revoking
  an administration key requires `k_admin` distinct anchor keys, with effective horizon equal to
  the `k_admin`-th smallest. Every anchor vote counts toward `k_admin` on another admin, avoiding
  circularity (mutual revocation falls fail-closed).
- **Lock 1 (deep horizon)**: revoking a field key or retracting an ACL with `horizon == 0` or
  `op_hlc - horizon > Δ` (default `Δ = 24 h`) requires `k_admin` valid admins; a recent horizon
  stays 1-admin urgent.
- **Lock 2 (convergent burst quota `R_max`)**: inside each fixed HLC slice
  (`op_hlc.physical_ms() / window`, default `1 h`), an admin's distinct field targets (keys and
  ACLs, never admin votes) are sorted by `(min_op_hlc, target)`. Only the first `R_max` (default 3)
  count solo; beyond `R_max`, `k_admin` valid admins are required.
- **Lock 3 (convergent recovery)**: once a compromised admin is revoked at `k_admin` with horizon
  `t_vol`, all its field `_mx` operations (enrolments, revocations, ACL grants and retractions) at
  `t_vol == 0 || op_hlc > t_vol` are invalidated, restoring wrongly revoked honest nodes and
  triggering spread CRDT recalculation and custody updates (`Action::Unsecured`) in `mx-engine`.
- **Extended frame `05`**: `RegistryFingerprint` hashes full revocation votes, ACL entries and
  `expires_at` so `LinkUp` bootstrap detects even a single partial vote (`1` of `k_admin`).

## Optional enrolment expiry `expires_at` (D-176)

Enrolments accept an optional CBOR key `3: expires_at` (`uint` raw HLC, +10 bytes: 172–178 bytes
in form 3 full name, 145 bytes with `ShortNameId`, `docs/RESULTATS.md`). Multiple enrolments for
the same key merge by union (renewing is just a new enrolment), while revocation always wins.
Because an author sets its own HLC, `expires_at` only handles forgotten honest nodes, never key
theft.

## Self-contained equivocation proof and heads ceiling (D-177, `L-21`)

- **Order-independent detection & pure proof**: on every incoming `state` operation outside `_mx`,
  `mx-engine` scans `store.entity_ops(entity)` to detect a same-author fork (two roots or a shared
  parent) regardless of arrival order, emitting `Action::Equivocation(EquivocationProof)` once per
  `(author, entity)` with no automatic ban. `mx_crypto::verify_equivocation` verifies both strict
  Ed25519 signatures and all invariants purely without DAG or `Store` access. Canonical CBOR weighs
  355 bytes (0 parent) or 423 bytes (1 parent) (`docs/RESULTATS.md`), exported off-wire outside the
  200-byte budget.
- **Per-author heads ceiling**: `EngineConfig::max_heads_per_author` (default `8` in `class_0()`,
  `16` otherwise; `0` rejected at construction) refuses incoming `state` writes that would push an
  author's unmerged heads past the cap (`Refusal::TooManyHeads`) after checking `AlreadyPresent`,
  `MissingParents` and `ForeignParent`, while still emitting `Action::Equivocation` if the refused
  write proves a first fork. Excess concurrent branches are dropped locally (`L-21`).

## Where to read it in the code

- `crates/mx-core/src/{prefix,equivocation}.rs` and `crates/mx-ports/src/access.rs`:
  `EntityPrefix`, `EquivocationProof` CBOR codec and `AccessPolicy` port (`AllowAll`,
  `StaticAccessPolicy`).
- `crates/mx-crypto/src/equivocation.rs`: pure `verify_equivocation` and `VerifyEquivocation`.
- `crates/mx-registry/src/lib.rs`: `expires_at`, `_mx` ACLs, `RegistryConfig`, `k_admin`, locks
  `Δ`/`R_max`/recovery and extended `RegistryFingerprint`.
- `crates/mx-engine/src/engine.rs`: `AccessPolicy` wiring, spread ACL/admin recalculation,
  order-independent equivocation and `max_heads_per_author`.
- `crates/mx-sim/src/governance.rs` and `crates/mx-sim/examples/mesures_5b/`: 30-seed lossy
  governance scenario (`#332`) and slice 5b benchmarks (`#333`, `docs/RESULTATS.md`).
