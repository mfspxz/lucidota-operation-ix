# peer2peer-rs — p2p-relay-store

OPERATION IX · Agent 2 (transport, persistence, factory integration) · Phase 2.

A native Rust port of the Peer2Peer relay store, from upstream
`ix-infrastructure/Peer2Peer` @ `cddb24722a94211ff2e091a6a885961cbcd89ffd`
(`packages/relay/src/store.ts` + `sqlite-store.ts`), Apache-2.0 — see
`LICENSE` and `NOTICE.md`. The TypeScript is not wrapped; the storage
contract is re-implemented against rusqlite (bundled SQLite).

## What is here

- The upstream SQLite schema, ported table-for-table (schema version 1):
  `meta`, `devices`, `envelopes`, `totals`, `caps`, `identity_docs`,
  `identity_index`, `allowed_devices`, `identity_seen`, `invites`,
  `invite_iss`, `invite_evicted`, with upstream's indexes.
- WAL mode, `synchronous = NORMAL`, `secure_delete = ON` — as upstream.
- `totals` counters (kinds `all`, `mbox`, `rcpt`, `src`, `rsrc`, `smbox`)
  maintained **in the same transaction** as every insert/delete; no hot
  path aggregates over `envelopes`. Totals are rebuilt only in `init()`,
  in 2,000-row keyset chunks, as upstream.
- Store-and-forward mailbox semantics: `put_envelope` with per-mailbox
  caps (oldest dropped first), rid-ordered paging (`envelopes_after`),
  mailbox-scoped `ack_envelopes`, batched `expire_batch`.
- The eviction fairness engine (upstream F-6): `pick_source` — the
  sending source pays first when over its fair share, then the largest
  group above the floor, then the largest overall — and the server-side
  cascade from `storeAndDeliver` (source quota → recipient quota →
  global quota → mailbox caps), as `RelayStore::deliver`.
- Oracle-free undeliverable behaviour: `deliver` returns the single
  `Undeliverable` error for the capped path's failures and a silent
  `DroppedSilently` outcome for a cap-less send to an unknown mailbox;
  nothing is stored and no counter moves in either unknown case, so the
  store cannot be used as a mailbox-existence oracle.
- Cap state (`caps`), device bindings (`devices` + evictable flags),
  identity documents/index/seen-devices, and P4 invite mailboxes,
  ported with upstream semantics.

## Deliberate divergences from upstream (all documented, none silent)

1. **No background WAL-checkpoint worker thread.** Upstream runs
   checkpoints on a Node worker thread with a watchdog. This core relies
   on SQLite autocheckpoint. Reason: the Phase-2 spawn spike (see
   `../agent2-phase2-report.md`) and the estate's spawn-denial finding —
   thread/process topology around the store is a deployment decision,
   and the store core stays single-connection and spawn-free: **no code
   path in this crate spawns a process**, so the store can live in a
   DB-only process under the finding's split architecture (DB process
   never spawns; a DB-free broker spawns) without change.
2. **Synchronous `init()`** instead of async chunked init with
   event-loop yields: yields are a Node event-loop concern; the chunked
   rebuild itself is preserved.
3. **Identity document `devices`** is carried as a JSON string produced
   by a minimal built-in codec for string arrays (the only JSON shape
   the store itself must parse). No serde dependency in the core.

## Tests

`cargo test` — ordering by rid, mailbox-cap eviction, the eviction
cascade order (source → recipient → global), F-6 sender-pays-first,
oracle-free undeliverable behaviour, totals-vs-scan invariant, ack
mailbox isolation.
