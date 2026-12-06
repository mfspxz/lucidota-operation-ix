# OPERATION IX — Agent 2, Phase 2 Report: Spawn Spike + Relay Store Core

- **Agent:** 2 of 4 (Peer2Peer transport, persistence, factory integration)
- **Date:** 2026-11-27/28
- **Plan followed:** `~/workspace/operation-ix/agent2-transport-audit.md` §(e)
- **Deliverables:** spike at `~/workspace/operation-ix/spawn-spike/` (source +
  `spike-output.txt`); store core at `~/workspace/operation-ix/peer2peer-rs/`
  (crate `p2p-relay-store`, `src/lib.rs` 2,078 lines, `tests/store_core.rs`
  381 lines, recorded run in `cargo-test-output.txt`).

---

## 1. The spike — rusqlite opens vs process spawning

**Question (from the Phase-1 plan, risk #1):** does a Rust process that
opens a rusqlite database lose the ability to spawn child processes
afterwards, per the factory-engine spawn-denial fault family
(`~/workspace/factory-engine/SPAWN-DENIAL-FINDING-2026-11-27.md`)?

**Method.** A minimal dedicated binary (`spawn-spike`, rusqlite 0.38
bundled — the same stack the relay store uses) that spawns before and
after each open, recording every attempt: `/bin/true` (ELF),
`/usr/bin/git --version` (the bash-script wrapper class the engine
specifically could not spawn), and `/bin/sh -c /bin/true` (a child that
itself spawns). Cases: baseline → fresh file DB (WAL, `synchronous =
NORMAL`, `secure_delete = ON` — the relay store's exact pragmas) with
writes and reads → spawn from a second thread while open → drop the
connection → spawn immediately and again after 2 s (the finding's latch
test) → in-memory DB → the same file reopened read-only → 50 sustained
spawns. Three full runs plus a fourth executability re-check of the same
binary. Raw output: `spawn-spike/spike-output.txt`.

**Result — every attempt succeeded, in every run.** 19/19 spawn attempts
OK per run (plus 50/50 sustained), zero EPERM anywhere, and the binary
was still executable on its fourth run (the finding's delayed-flagging
symptom did not appear).

**Scope decision, deliberate and recorded:** the spike opened only fresh
databases it created itself. It did **not** open the factory
`queue.sqlite` or any copy of it. The finding proves that DB's *content*
is the reproducible trigger and warns that binaries which open it become
unexecutable over time; re-proving a content-specific trigger would have
contaminated the test binaries and told us nothing about the relay
store's own opens, which never touch that DB. This also matches the
finding's own first probe series, where in-memory / fresh-file / fresh
WAL controls were all harmless.

### Spike verdicts (ternary)

| Claim | Verdict |
|---|---|
| A Rust process that opens a *fresh* rusqlite DB (file+WAL, in-memory, or read-only) loses spawn ability on this VM | **DISPROVEN** — 3 full runs + re-check, 19/19 attempts OK per run incl. the git script wrapper, a thread spawn, and post-drop spawns |
| The spawn-denial fault is a property of rusqlite/SQLite opens in general | **DISPROVEN** for every open shape the relay store performs; consistent with the finding's own controls |
| The fault is content-bound to the factory queue DB (the finding's proven trigger) | **Unchanged by this spike** — neither confirmed nor refuted here; deliberately not retested (see scope decision) |
| Mechanism of the fault family | **UNKNOWN** (as the finding itself records; this spike adds no mechanism evidence) |

### Design consequence

The relay store does **not** need the finding's split architecture for
its own sake: `p2p-relay-store` may open its own fresh rusqlite database
in-process. Two belt-and-braces properties are kept anyway, at zero cost:

1. **The store crate spawns nothing, on any code path** — no
   `std::process`, no worker threads (upstream's background WAL
   checkpointer is the one upstream feature not ported; the core uses
   SQLite autocheckpoint). If a future deployment ever co-locates the
   store with a flagged database, the store can move into a DB-only
   process behind a DB-free broker — the finding's candidate fix —
   without a single line changing.
2. The spike binary and its output are preserved, so the test can be
   re-run after any VM/platform change; the verdict is dated evidence,
   not a permanent guarantee (the fault family is platform behaviour,
   and the finding records an intermittent EPERM storm in the same
   family — if it ever touches this crate's processes, the symptom will
   be spawn failure in the *relay core*, never silent store corruption,
   because the store itself never spawns).

---

## 2. The relay store core — `p2p-relay-store`

Native Rust re-implementation (no TypeScript wrapped) of upstream
`packages/relay/src/store.ts` + `sqlite-store.ts`, and of the
`storeAndDeliver` cascade from `server.ts`, at pinned commit `cddb2472`.
Upstream is Apache-2.0 (Copyright 2026 Ix Infrastructure Inc.); `LICENSE`
is copied verbatim into the crate and `NOTICE.md` records provenance.

### What is implemented

- **Schema, table-for-table, schema version 1:** `meta`, `devices`,
  `envelopes`, `totals`, `caps`, `identity_docs`, `identity_index`,
  `allowed_devices`, `identity_seen`, `invites`, `invite_iss`,
  `invite_evicted` — with upstream's indexes (including the partial
  evictable-devices index and the invite size index) and the two legacy
  `DROP TABLE IF EXISTS` lines. Pragmas as upstream: WAL,
  `synchronous = NORMAL`, `secure_delete = ON`, busy timeout 5 s,
  journal size limit 64 MiB.
- **Totals in transaction:** all six counter kinds (`all`, `mbox`,
  `rcpt`, `src`, `rsrc`, `smbox`) are bumped inside the same transaction
  as every envelope insert/delete (put, ack, expiry, every eviction
  path), with empty-counter cleanup and the R-L2 evictable-flag refresh
  on first/last envelope of a mailbox. No read path aggregates over
  `envelopes`. `init()` rebuilds totals / allowlist / evictable flags /
  invite counters in 2,000-row keyset chunks, as upstream.
- **Store-and-forward mailbox semantics:** `put_envelope` under
  per-mailbox caps (10,000 envelopes / 64 MiB upstream defaults; oldest
  dropped first, dropped counts returned), rid-ordered paging
  (`envelopes_after`, rid > cursor, received-at floor), mailbox-scoped
  `ack_envelopes` (a rid acked against the wrong mailbox deletes
  nothing), batched `expire_batch`.
- **Eviction fairness (F-6), ported exactly:** `pick_source` — the
  sending source pays first *only* when over its fair share
  (`> max(floor, quota/groups)`), then the largest group above the
  floor, then the largest overall — and the cascade in
  `RelayStore::deliver`, in upstream's order inside one transaction:
  source over `sourceMaxBytes` loses its own oldest (from its largest
  mailbox) → recipient over `recipientMaxBytes` per F-6 → store over
  `storeMaxBytes` per F-6 → mailbox caps. `evict_policy` uses upstream's
  `floor = max(4096, quota/16)`.
- **Oracle-free undeliverable behaviour:** `deliver` checks the hard
  ceiling (`storeHardMaxBytes`) *before* any mailbox knowledge, returns
  the single `Undeliverable` value for the capped path (unknown mailbox
  and hard-ceiling are indistinguishable — asserted equal in tests),
  and returns `DroppedSilently` for a cap-less send to an unknown
  mailbox, storing nothing and moving no counter.
- **The rest of the store surface:** cap state (revoke/uses), device
  bindings with upstream's conflict semantics and evictable paging,
  identity docs + index (allowlist materialisation, tombstone fields),
  seen-devices with the 2,048 cap, P4 invites (single-take, per-issuer
  counters maintained with commit-time deltas exactly as upstream,
  eviction tombstones, sweeps), and the bounded `sweep`.

### Documented divergences (none silent)

1. No background WAL-checkpoint worker thread (see §1) — SQLite
   autocheckpoint instead.
2. Synchronous `init()` — upstream's chunking is kept; its event-loop
   yields are a Node-host concern, not a store property.
3. Identity `devices`/index arrays are carried via a minimal built-in
   JSON string-array codec (the only JSON the store must parse), so the
   core has exactly one dependency: rusqlite.
4. Exact ties inside `pick_source` resolve to the earliest candidate in
   the caller's order. Upstream's candidate queries carry no ORDER BY,
   so upstream ties are storage-ordered too; ties are not part of the
   F-6 contract and the tests are written to not depend on them (one
   test was corrected during this phase for over-specifying a tie —
   see `tests/store_core.rs`).

### Coordination note (for the parent)

Mid-run, Agent 1 converted `peer2peer-rs/Cargo.toml` into a workspace
root (`members = ["crates/p2p-crypto", "crates/p2p-wire"]`) while
keeping this crate as the root package. At report time `crates/p2p-wire`
has sources and test vectors but no `Cargo.toml` yet (Agent 1 still in
flight), so the workspace as a whole does not load. This crate was
therefore verified standalone from an identical copy of its sources;
the copy was deleted after the run so the crate in `peer2peer-rs/`
remains the single canonical implementation. Once Agent 1's scaffold
settles, `cargo test -p p2p-relay-store` at the workspace root should
reproduce the recorded result unchanged.

### Real build/test output (recorded, not summarised)

```
Compiling p2p-relay-store v0.1.0
Finished `release` profile [optimized] target(s) in 53.81s

running 11 tests
test caps_state_roundtrip ... ok
test eviction_cascade_order_source_then_recipient_then_global ... ok
test deliver_global_step_evicts_largest_source_group ... ok
test ack_only_deletes_own_mailbox ... ok
test evict_global_uses_sender_first_then_largest ... ok
test expire_batch_keeps_totals_exact ... ok
test pick_source_sender_pays_first_only_when_over_fair_share ... ok
test oracle_free_undeliverable ... ok
test file_store_reopens_with_totals_intact ... ok
test mailbox_cap_evicts_oldest_first ... ok
test rid_ordering_and_paging ... ok
test result: ok. 11 passed; 0 failed; 0 ignored
```

(Full output: `peer2peer-rs/cargo-test-output.txt`. The release build of
the crate itself also completed clean, zero warnings. Build note: the
bundled SQLite amalgamation is compiled with
`[profile.release.build-override] opt-level = 1` — at the default -O3
its single-file compile took ~25 minutes on this throttled VM; the
spike's first build measured that directly.)

Test coverage maps to the acceptance list: store+forward ordering by
rid (incl. paging and the received-at floor), mailbox-cap eviction
order (count and byte caps), cascade order source → recipient → global
with the F-6 rules exercised at each step, sender-pays-first both at
the pure `pick_source` level and through `evict_global`, oracle-free
undeliverable behaviour, ack mailbox isolation, cap state, expiry, and
a totals-vs-scan invariant asserted after operations in nearly every
test, plus a file-backed reopen test.

---

## 3. Verification boundary (10-state ladder)

**TEST-VERIFIED** — for the relay store core and the spike, on this VM,
today:

- Spike: BUILD-VERIFIED + TEST-VERIFIED (binary built from source and
  executed 4 times with recorded output; verdict scoped to fresh-DB
  opens, as stated).
- Store core: IMPLEMENTED → BUILD-VERIFIED (release build, zero
  warnings) → TEST-VERIFIED (11/11 behavioural tests green, real output
  recorded above).

Explicitly **not** claimed:

- Not INTEGRATION-VERIFIED: no relay server, WebSocket framing, wire-rid
  encryption, or client exists yet in Rust — `deliver` is the store
  boundary of `onSend`, with signature/cap verification remaining the
  relay core's job (Phase 3). No upstream client has talked to this
  store; wire compatibility is untested, not established.
- Not OPERATIONALLY-VERIFIED: no deployment, no load test, no backup /
  checkpoint-under-load behaviour measured. No benchmarks were run or
  are claimed anywhere in this report.
- The identity/invite/sweep surface is implemented to upstream
  semantics but exercised only lightly by the current tests (the
  acceptance-named behaviours are the deeply tested ones); upstream's
  own resilience suite has not yet been harvested as golden tests —
  that remains a Phase-3 task, as flagged in Phase 1.

## 4. Next steps (Phase 3 candidates, from the Phase-1 plan)

1. `p2p-relay-core`: frame state machine + hello/auth + send/ack/revoke
   handlers over this store (with Agent 1's crypto for cert/cap/envelope
   verification), reusing `ref-breaker-quota` for the limiter set.
2. Harvest upstream's relay resilience suite + core vectors as golden
   tests against both the store and the relay core.
3. The Cloudflare adapter spike (Durable Object per mailbox) — its
   storage contract is exactly this store's semantics, so the DO
   implementation can be conformance-tested against these same tests.

*End of Agent 2 Phase-2 report.*
