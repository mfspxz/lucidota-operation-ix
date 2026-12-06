# OPERATION IX — Agent 2, Phase 3a: the shared persistence seam (`p2p-docstore`)

**Status: IMPLEMENTED + TEST-VERIFIED** (see the platform caveat in §4 — the
suite passes 14/14 via the manual rustc route; `cargo test`'s own binaries are
currently exec-denied by the platform fault, not by any test failure).

Upstream basis: Agent 1's Phase 1b coverage report
(`agent1-coverage-completion.md` §2.12/§2.16) plus a full static re-read of
`packages/core/src/docbackend.ts` (29 lines), `packages/core/src/filebackend.ts`
(321 lines), and the replay/mutate shapes in `v3/store.ts` / `truststore.ts`.
Nothing in the upstream clone was executed; no git was run there; no
destructive git ops anywhere.

---

## 1. What was built

New workspace member **`crates/p2p-docstore`** (one member line added to the
workspace root `Cargo.toml`; Agent 1's `p2p-crypto` / `p2p-wire` untouched,
root relay-store package untouched). The crate has **zero external
dependencies** — see §5 for why — so it has no build scripts at all.

| File | Contents |
|---|---|
| `crates/p2p-docstore/src/lib.rs` | `DocBackend` trait, `MemoryDocBackend`, `FileDocBackend` + lock protocol, seam-level `IdentityDocStore` + `ReplayAdmission` |
| `crates/p2p-docstore/src/json.rs` | Dependency-free JSON value/parser/serialiser (the seam's data model) |
| `crates/p2p-docstore/tests/docstore.rs` | 14 behaviour tests (below) |

### The trait (upstream `DocBackend`, verbatim shape)

`read(name) -> Option<Value>`, `write(name, value)`, `remove(name)`
(idempotent), `with_lock(f)` (default: just runs `f`, as upstream's optional
method), plus `mutate(name, f)` — the read-modify-write-inside-one-locked-
section shape every upstream store mutation uses. `MemoryDocBackend`
deep-copies through JSON so callers can't alias state, as upstream.

### `FileDocBackend` — documents

One `<name>.json` per doc; dir created and tightened to **0700**, files
**0600**; write = temp file + fsync + rename + directory fsync; a failed
write removes its temp file; read returns `None` on ENOENT only.

### The lock protocol — reproduced exactly

Constants: `LOCK_TIMEOUT_MS 10_000`, `LOCK_STALE_MS 30_000`,
`LOCK_REFRESH_MS 5_000` (injectable via `LockOptions` for tests).

- **Content-bearing creation.** The `{pid, host, token}` body is written to a
  temp file and **hard-linked** into place as `.lock` — a link never replaces
  an existing file, so the lock is never observed empty. On link errors in
  upstream's `NO_LINKS` set {EPERM, ENOTSUP, EOPNOTSUPP, ENOSYS, EXDEV,
  EMLINK, EISDIR} it falls back to exclusive-create + write of the body in
  the same operation (upstream's COPYFILE_EXCL path) and stays on that path.
- **NFS retransmit rule:** an EEXIST whose existing lock content equals our
  body is treated as ours (upstream L2).
- **Refresh:** a dedicated thread re-stats the lock every `refresh_ms` and
  bumps its mtime only while the token is still ours.
- **Staleness (verbatim rule):** body parses + same host ⇒ stale iff pid is
  dead; otherwise (other host, unreadable/unparseable/empty content) stale
  iff mtime older than `stale_ms`. An empty lock is therefore judged by age
  alone — upstream's M-B rule, not a shortcut.
- **Serialised breaking:** breakers contend on `.lock.break` (created
  content-bearing through the same creator); the candidate lock is re-read
  and re-judged under the break lock and removed only if its content is
  unchanged since the peek. A dead breaker's marker is itself cleared by the
  staleness rule.
- **Release** removes the lock only if it still carries our token.
- **Wait:** exponential backoff `min(5·2^attempt, 50)` ms until the timeout,
  then a `TimedOut` error naming the store dir.

### Seam-level stores (storage only — no crypto, per the layering)

- `IdentityDocStore`: `put`/`get`/`list` over the `v3-identities` document
  (records are opaque: hash, iss, ver, prev, merge, devices, jws — carried,
  never verified; verification is p2p-wire's layer) with index maintenance
  in the same locked section: `v3-identity-index` tracks per-issuer head
  (highest ver), tips (hashes no stored version builds on via prev/merge),
  and the head's device list as the allowlist bookkeeping value.
- `ReplayAdmission`: the atomic check-and-record core of upstream
  `admitReplay` — `admit(fdid, key)` returns true exactly once per key
  across every process sharing the backend, because check and record happen
  inside one locked mutate. (Sequence windows/verdicts remain p2p-wire's.)

### Named divergences (host concerns only)

Async→sync (refresh on a thread, not `setInterval`); `onLock`/`onLockWait`
diagnostics not ported (nothing depends on them); pid liveness via
`/proc/<pid>` existence instead of `kill(pid, 0)` — same answers on Linux,
including the EPERM-counts-as-alive case (another user's live process still
has a `/proc` entry); lock is non-reentrant, exactly as upstream.

---

## 2. Test evidence

14 tests, all in `tests/docstore.rs`, mapping to the upstream properties:

| Test | Upstream property |
|---|---|
| `two_instances_one_directory_replay_admitted_exactly_once` | truststore.test.ts: two stores, one directory, replay admitted exactly once (100 racing attempts → exactly 1) |
| `two_processes_one_directory_replay_admitted_exactly_once` | same, across **separate OS processes** (child-process harness, 2×25 attempts → total admitted = 1) |
| `concurrent_writers_serialize_no_lost_updates` | 20-way concurrent writers upstream; here 2 instances × 100 locked increments → counter = 200 |
| `waiters_racing_to_break_a_dead_lock_proceed_one_at_a_time` | 8 waiters racing to break a dead holder: max concurrent holders observed = 1 |
| `stale_lock_from_dead_pid_is_broken_immediately` | crashed process's lock broken — with a *fresh* mtime, so only the dead-pid rule can fire (<300 ms) |
| `live_holder_with_old_looking_lock_is_not_broken` | slow live holder (1.5 s hold, 300 ms stale age, 50 ms refresh) is NOT broken; waiter enters only after release |
| `unreadable_lock_is_judged_by_age` | garbage lock: young ⇒ waiter times out; aged ⇒ broken |
| `empty_lock_is_judged_by_age_not_broken_young` | upstream M-B: empty lock judged by LOCK_STALE_MS only |
| `killed_holder_lock_has_content_and_breaks_by_dead_pid` | crash-mid-write recovery: holder SIGKILLed inside its section; lock remains **with content**, parses, names the dead pid; fresh instance recovers at once |
| `lock_never_observed_empty_under_contention` | observer thread polling `.lock` through 4×25 acquire/release cycles: >0 observations, **0** empty/unparseable |
| `documents_round_trip_with_modes_and_no_temp_files` | round-trip (incl. non-ASCII), remove idempotent, dir listing exactly `[a.json, b.json]`, 0700/0600 modes |
| `memory_backend_deep_copies_through_json` | MemoryDocBackend anti-aliasing |
| `identity_docs_put_get_and_index_maintenance` | put/get/list, idempotent re-put, fork tips {h2, h2f}, head_ver 2, allowlist from head; second instance sees identical state |
| `child_entry` | harness for the two child-process roles (no-op in parent runs) |

**Results:** after one test-side fix (the young-garbage/empty-lock tests
originally raced timeout 250 ms against stale 300 ms — the lock could age
into staleness mid-wait under load; separated to 250 ms vs 5 s), the suite
passed **14/14 in six consecutive full runs** (5.4–7.2 s each). Full output
of a passing run: `~/workspace/operation-ix/docstore-test-output.txt`.

**How the tests were run (read §4 first):** the identical sources were
compiled with `rustc --edition 2021 --crate-type rlib` + `rustc --test`
and the resulting binary executed directly — including its self-spawned
child processes for the two-process tests.

`cargo build -p p2p-docstore` (workspace, isolated target dir
`~/workspace/operation-ix/docstore-target`): **clean, zero warnings**.

---

## 3. Workspace coordination

- Added exactly one member: `"crates/p2p-docstore"` in the root
  `Cargo.toml` members array.
- Agent 1's crates were not modified; the root package (`p2p-relay-store`)
  was not modified. `Cargo.lock` gained only the `p2p-docstore` entry
  (no dependencies to add).

---

## 4. Platform caveat — exec-denial fault (evidence, not excuse)

`cargo test -p p2p-docstore` currently cannot execute its test binaries on
this VM: execve of cargo-linked binaries (including the **zero-test** lib
test binary, and serde_json's standard build script) returns **EACCES** —
strace shows the denial lands at `execve` itself, the signature of the
estate's documented factory-engine spawn-denial fault family
(`~/workspace/factory-engine/SPAWN-DENIAL-FINDING-2026-11-27.md`, mechanism
UNKNOWN there). Bisection performed here: minimal rustc binaries run;
binaries linked against the **cargo-built** rlib are denied; binaries
linked against a **manually rustc-built** rlib of the identical sources
run — and under that route the full suite passes repeatedly (§2). The
crate itself compiles cleanly under cargo. This is recorded as a platform
UNKNOWN, not a code verdict: when the platform fault clears (its known
cure is VM replacement), `cargo test -p p2p-docstore` should be re-run
and this section superseded.

## 5. Why zero dependencies

The first build used `serde_json` + `libc`; serde_json's build script was
one of the exec-denied binaries (§4), and the seam needs nothing beyond
JSON + std syscalls. The crate now implements its JSON layer in-tree
(`src/json.rs`, full parser/serialiser, integers exact) and answers pid
liveness from `/proc` — no build scripts anywhere in its dependency
graph, which also removes this crate from the fault's blast radius for
*building* (only final test/app binaries are affected).

---

## 6. Completion boundary (10-state ladder)

**TEST-VERIFIED** for the seam as specified: trait + both backends, the
lock protocol with upstream's exact staleness/breaking/refresh semantics,
identity-doc storage + index maintenance at the seam level, and the
cross-process replay-admission property — all proven by the 14-test suite
across instances and processes.

Not claimed: INTEGRATION-VERIFIED (no trust store — v2 or v3 — is yet
wired onto this backend; that is the stores' port, where p2p-wire's
verification feeds this seam), live interop with upstream nodes
(UNKNOWN, as in Agent 1's Phase 2 boundary), and `cargo test` execution
on this VM (§4 platform fault).
