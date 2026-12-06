# CIRCLE COMPUTE — Phase 2 Report (Proof Ledger receipt wiring, PC-7)

- **Date:** 2026-11-27 (CST)
- **Pipeline:** IX-PEER — resolves pending claim **PC-7** in
  `~/workspace/operation-ix/rfc-draft/pending-claims.md` ("the receipt path
  wired to the Proof Ledger with signed receipts, verified by the
  requester against output hashes — design predicate P3's full form"),
  scoped exactly as stated in §5 below.
- **Deliverable:** `~/workspace/operation-ix/circle-compute-rs/` v0.2.0 —
  new `src/receipts.rs`, governor wiring in `src/governor.rs`, new test
  suite `tests/ledger_wiring.rs` (7 tests). Phase-1 suite untouched and
  still green.
- **Acceptance:** 22/22 tests pass (1 unit + 14 phase-1 acceptance +
  7 phase-2 ledger). `cargo build` green. Real output in §4 — including
  one platform caveat, stated plainly, with the workaround used.
- **No network calls, no spend, no destructive git ops.** The estate
  authority key was never used by tests (public test key only, §3).

---

## 1. How the Proof Ledger actually accepts entries (study findings)

Three distinct mechanisms live in `~/workspace/proof-ledger/`; the wiring
uses the one that is *for receipts*:

| Mechanism | Where | Shape |
|---|---|---|
| Claim ledger append | `rs/src/ledger.rs::append` → `ledger.jsonl` | Locked (flock), fsync'd, hash-chained records with `schema: 1`. The fold (`rs/src/model.rs::fold`) admits **only** kinds `claim / assertion / verification / checkpoint / repair` — an unknown kind is a hard semantics failure. Circle Compute events are none of those kinds, so they do **not** belong in `ledger.jsonl`. |
| Receipt envelope | `rs/src/envelope.rs`; doctrine in `RECEIPT-ENVELOPE.md` | `lucidota-receipt/1`: fixed fields, canonical JSON, `payload_hash`, `prev_hash` chain, `seal` = sha256 over the envelope, and a **required** `sig` = `HS256:<hex>` HMAC-SHA256 with the authority key (`$PL_SIG_KEY` or `~/workspace/keys/PL_SIG_KEY`, mode 600). Verifiers reject missing/invalid sigs — no unsigned path. "Every receipt crossing a trust boundary MUST be wrapped… New code MUST NOT invent a second envelope." |
| wsign | `rs/src/wsign.rs` | Ed25519 signing of *work artifacts* (files), with a manifest appended through `guarded_append` (flock + newline check + single write + fsync + read-back verify, the F-6 writer guard). This is the "wsign signing path" the design §2.5 cites; its writer-guard discipline is what the sink's append mirrors (§2). |

**Conclusion:** a Circle Compute execution receipt in "the ledger's real
format" is a `lucidota-receipt/1` envelope, minted and verified by the
Proof Ledger's own code, chained by `prev_hash`/`seal`. That is what was
wired. The design's `job-result.ledger_receipt` id is the envelope's
`seal`.

## 2. The wiring

### Trait boundary (`src/receipts.rs`)

```rust
pub trait ReceiptSink {
    fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String>;
}
```

- `ReceiptEvent` — the six governor decisions that are ledger facts:
  `ConsentGranted`, `LeaseIssued` (the §2.4 triple is two envelopes —
  grant and lease are separate facts), `ConsentRefused`,
  `DispatchRefused`, `ExecutionFailed`, `VerifiedResult(ReceiptRecord)`.
- `ProofLedgerSink` (production) — drives the shipped `pl` binary:
  `pl envelope op=wrap actor=circle-compute-governor
  claim_id=circle-compute:<job_id> status=… payload=… prev=<tail seal>`
  mints the envelope (all canonicalization, hashing and signing inside
  `pl`); the line is appended to the governor's receipt-chain file
  under an exclusive lock with the F-6 guard steps mirrored in std-only
  code (newline check → single write → fsync → read-back verify; the
  guard itself is library code with no CLI surface, so the *steps* are
  mirrored and the mirror is labelled as such in the code, not dressed
  as the original). At open, an existing chain is verified with
  `pl envelope op=verify` before it is extended — a chain that does not
  verify is refused, never extended.
- `RecordingSink` (tests/tools) — in-memory, sequential synthetic ids.
- Envelope `status` follows RECEIPT-ENVELOPE.md's vocabulary exactly:
  grant/lease = `claimed` (chain opened, no terminal observation);
  verified result / refusal / failure = `established` (terminal
  observation present; outcome lives in the payload, orthogonal to
  status — a refused job's receipt is `established` with
  `payload.refusal` set).

### Why the binary, not the library

Linking the `pl` crate as a path dependency was implemented first. Its
dependency graph (clap/serde derives, tracing, ureq, organelle-host…)
requires build-script and proc-macro binaries — and this VM is
currently in the documented platform exec-denial fault (AGENTS.md,
factory-engine spawn-denial finding): **binaries built by cargo since
≈05:20 CST are refused at execve (EACCES; cargo reports SIGSEGV)**,
while older binaries and direct-`rustc` binaries execute normally.
Reproduced minimally: a dependency-free cargo binary is denied; the
same source compiled by direct `rustc` runs; the phase-1 test binary
built 04:47 still runs. The `pl` *binary* interface is a first-class
Proof Ledger surface (its README's operator grammar; the estate's
tooling drives it), it is the actual shipped tool — reuse, not a fork —
and it keeps the governor crate at zero dependencies. If the platform
fault clears, a library-linked variant is a drop-in second
implementation behind the same trait; nothing in the governor would
change.

### Governor integration (`src/governor.rs`)

`Governor::attach_receipt_sink(Box<dyn ReceiptSink>)`. With no sink
attached, behaviour is exactly phase 1 (in-crate retention) — all 14
phase-1 acceptance tests pass unmodified. Emission points: consent
refusals and declines (in `receive_request` / `decline` /
standing-change re-checks in `approve`), grant+lease at mint,
dispatch-time terminal refusals (device revoked, circle removed, grant
revoked/expired, lease expired, input-hash mismatch, ceiling breach),
execution failures, and the verified result. `Governor::ledger_receipts()`
returns the `(job_id, seal)` pairs; `ledger_failure_count()` /
`last_ledger_error()` expose emission health.

**API change, stated:** `approve` now returns
`Result<ConsentIssued, ConsentError>` where
`ConsentError = Refused(RefusalCode) | LedgerUnavailable` (was
`RefusalCode` directly), and `DispatchError` gains a
`LedgerUnavailable` variant. Both are additive typings of failures that
could not be expressed before; no phase-1 test needed modification.

## 3. The structural property, preserved

Receipt emission is an **output** of governor decisions, never an
input, in three independent senses:

1. **API shape:** `ReceiptSink` has one method, `emit`, and it returns
   only a receipt id string. There is no read path. The governor stores
   the returned seals in a reporting list that no decision consults.
2. **Decision logic untouched:** dispatch still re-validates grant +
   lease against the governor's private stores; `verify_notice` is
   still a read-only lookup dispatch ignores. N4 is re-tested *with
   the wiring live* (`n4_forged_notice_and_forged_receipt_get_nothing`):
   a forged notice gets `consent_required` and zero executions, and a
   forged receipt — attacker's own `pl` wrap under a wrong key,
   claiming a verified result for a pending job — is rejected by the
   ledger's verifier (sig mismatch) and moves no governor state.
3. **Ordering:** envelopes are emitted *before* the state they record
   is committed (grant/lease stores, `VerifiedResult`), so a receipt
   can never be the *cause* of the authority it describes.

### Failure behaviour — fail closed (the implemented choice, and why)

The task offered "fail the operation closed **or** queue honestly".
**Fail-closed was implemented**, because it is the Proof Ledger's own
semantics: `envelope::wrap` fails closed without the authority key,
`verify` has no unsigned path, and `ledger::append` is all-or-nothing
under lock with fsync before success is reported. A queue would create
a window where authority exists without its proof record — precisely
what the ledger exists to prevent. Concretely:

| Path | On emission failure |
|---|---|
| Consent mint (Mode A `approve`) | Nothing minted; job stays `ConsentPending`; `Err(ConsentError::LedgerUnavailable)` |
| Consent mint (Mode B auto) | Nothing minted; job parked at `ConsentPending` (operator can approve later); outcome `PendingConsent` |
| Verified result (dispatch) | Job → `Quarantined`; `Err(DispatchError::LedgerUnavailable)`; in-crate receipt **not** retained; state never reaches `VerifiedResult` |
| Refusals | Refusal stands (it is already the fail-closed direction); failure counted, never hidden |
| All paths | `ledger_failure_count` incremented, error retained in `last_ledger_error` — no silent drops, no retry-and-hope queue |

## 4. Test evidence (real output)

Suites were compiled by `cargo` (green) and — because cargo-produced
*test binaries* are currently exec-denied by the platform fault (§2) —
executed as direct-`rustc`-built binaries of the identical sources
(direct-`rustc` binaries execute normally on this box; the commands
are reproduced below). The phase-2 tests shell out to the real `pl`
binary, so the ledger round-trip evidence is independent of which
compiler driver built the test harness.

```text
$ cargo build
   Compiling circle-compute-rs v0.2.0 (…/circle-compute-rs)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 21.28s

$ cargo test        # compiles green; the freshly built test binary is
                    # refused at execve by the platform fault:
error: test failed, to rerun pass `--lib`
Caused by: process didn't exit successfully:
  `…/target/debug/deps/circle_compute_rs-739e41dfa8d89b1e`
  (signal: 11, SIGSEGV: invalid memory reference)

# Identical sources via direct rustc (lib + both test files):
$ rustc --edition 2021 --test src/lib.rs -o libtest
$ rustc --edition 2021 --test tests/acceptance.rs  --extern circle_compute_rs=… -o acceptance-test
$ rustc --edition 2021 --test tests/ledger_wiring.rs --extern circle_compute_rs=… -o ledger-test

$ ./libtest          → 1 passed (sha256 known-answer)
$ ./acceptance-test  → 14 passed; 0 failed     (phase-1 set, unmodified)
$ ./ledger-test      → 7 passed; 0 failed:
    failing_ledger_mints_no_grant_and_no_lease ... ok
    n4_forged_notice_and_forged_receipt_get_nothing ... ok
    recording_sink_observes_full_event_sequence ... ok
    unrecordable_result_is_quarantined_not_verified ... ok
    consent_refusal_is_a_signed_ledger_record ... ok
    full_run_produces_verifiable_signed_receipt_chain ... ok
    chain_continues_across_sink_reopen ... ok
```

What the phase-2 tests prove, per test:

- **full_run…chain** — Mode B consent → dispatch → release emits exactly
  `consent_granted, lease_issued, verified_result` envelopes, in order,
  `prev_hash`-linked (`GENESIS → seal → seal`), each carrying
  `sig: HS256:…`, `claim_id = circle-compute:job-led1`,
  `actor = circle-compute-governor`; the governor's recorded receipt
  ids equal the envelopes' seals; the verified-result payload's
  `output_sha256s` equal the returned `ReceiptRecord`'s, with
  `backend_id: "cpu-stub"` and `verdict: "pass"`; and
  `pl envelope op=verify` accepts the chain.
- **consent_refusal…** — a secret-shaped spec's refusal is itself a
  signed, chained `established` envelope with
  `payload.refusal = "secret_access_denied"`.
- **chain_continues_across_sink_reopen** — two governor/sink lifetimes
  produce one continuous 6-envelope chain (reopen verifies, then
  extends from the tail seal); after a one-word tamper
  (`cpu-stub` → `amd-fake` in a payload), both reopen and
  `pl envelope op=verify` refuse the chain.
- **failing_ledger_mints_no_grant_and_no_lease** — with an always-erring
  sink: Mode B parks at `ConsentPending` with zero grants/leases/
  consent records, dispatch refuses `consent_required`, backend count
  0; Mode A `approve` returns `LedgerUnavailable`; failures counted
  with the error retained.
- **unrecordable_result_is_quarantined_not_verified** — sink failing
  only on `VerifiedResult`: dispatch returns `LedgerUnavailable`,
  job is `Quarantined`, no receipt retained (backend count 1 — the
  execution happened; it is simply never presented as verified).
- **n4_…** — §3 above.
- **recording_sink_observes…** — trait substitution: identical event
  sequence with no ledger involved.

Direct operator-level evidence (outside the test harness), from a
chain file a test run produced:

```text
$ head -1 receipts.jsonl
{"actor":"circle-compute-governor","claim_id":"circle-compute:job-led1",
 "env":"lucidota-receipt/1","payload":{"ceilings":{"max_vram_mib":8192,
 "max_wall_sec":600},"class":"inference","consent_mode":"standing_policy",
 "event":"consent_granted","expires_at":1003600,"grant_id":"grant-0001",
 "job_id":"job-led1","lease_id":"lease-0001","requester_device":"device-1",
 "requester_user":"user-requester"},
 "payload_hash":"87d14293455c172ebed3e0ab0394ef4d4beda9631a75d340464f7a3b60cf2431",
 "prev_hash":"GENESIS",
 "seal":"968a91ae5a950cb56c2c86d099ea1e52b58a8663eaa07a0669843a16ec564398",
 "sig":"HS256:840654b21404a4a1c92c3744168ae754a3f874ff513b9d2570dd3b1fbf994d57",
 "status":"claimed","ts":"2026-11-28T05:41:58Z"}

$ PL_SIG_KEY=<scratch test key> pl envelope op=verify file=receipts.jsonl
envelope chain OK (3 envelopes)        (exit 0)
```

Key hygiene: all tests use the **public** test key `0x5a * 32` (the key
the Proof Ledger's own fixtures are sealed with), written to a scratch
file and passed via `$PL_SIG_KEY`. The estate authority key was never
read by the tests, and nothing was appended to the production
`ledger.jsonl` or any production chain.

## 5. Verification boundary (10-state ladder)

**INTEGRATION-VERIFIED for the receipt path, scoped as follows** — a
real ledger round-trip is proven, not just test counts: envelopes are
minted by the shipped `pl` binary, appended to a real chain file under
lock+fsync+read-back, verified by the ledger's own verifier
(`pl envelope op=verify`, exit 0), reopened, re-verified and extended
into one continuous chain, and a tampered chain is refused by both the
sink and the verifier. Fail-closed behaviour at consent and at the
verified result is proven against failing sinks, and N4 holds with the
wiring live. **TEST-VERIFIED** overall for the crate (22/22, §4).

Explicitly **not** claimed:

- **Production-key operation is unexercised by design:** the sink's
  `open()` path (default `pl` binary + estate authority key file) is
  the identical code path with `key_file = None`, but no test minted
  envelopes under the estate key — doing so for test data would be bad
  key hygiene. First production use should be one supervised consent →
  dispatch run with the chain file inspected by hand.
- **`cargo test` execution on this VM** is blocked by the platform
  exec-denial fault (§2), not by the code: compilation is green and
  the identical sources pass 22/22 as direct-`rustc` binaries. Re-run
  `cargo test` when the fault clears (VM replacement is its documented
  cure); no code change should be needed.
- PC-7's other half — the *requester* verifying the receipt against
  output hashes (P3's full form) — is proven only for the donor side:
  the test asserts payload hashes equal the returned receipt's, which
  is the data the requester-side check consumes; a requester-side
  verifier component is PC-3 transport work, not this phase.
- Still phase-1 boundaries: CPU stub adapter only (no GPU claim),
  in-crate grant/lease stores (PC-8 organelle extraction remains
  pending), no Peer2Peer transport (PC-3).

**Follow-up for the RFC package owner:** PC-7 in
`rfc-draft/pending-claims.md` can move from [PENDING] to resolved with
the scope above (its "finished by" criterion — receipt path wired to
the Proof Ledger with signed receipts — is met; the requester-side
verification half rides with PC-3). This report did not edit the RFC
drafts.

## 6. Files

| File | Change |
|---|---|
| `circle-compute-rs/src/receipts.rs` | **New.** `ReceiptEvent`, `ReceiptSink`, `ProofLedgerSink` (via `pl` binary), `RecordingSink`, guarded-append mirror, minimal JSON chain reader |
| `circle-compute-rs/src/governor.rs` | Sink field + `attach_receipt_sink` + ledger health getters; emission at every state-changing decision; fail-closed mint and verified-result paths; `ConsentError`, `DispatchError::LedgerUnavailable` |
| `circle-compute-rs/src/lib.rs` | Exports for the wiring; phase-2 module docs |
| `circle-compute-rs/tests/ledger_wiring.rs` | **New.** 7 phase-2 acceptance tests (real `pl` round-trip) |
| `circle-compute-rs/Cargo.toml` | v0.2.0; still zero dependencies (documented why) |
| `circle-compute-rs/tests/acceptance.rs` | **Unmodified** — phase-1 set, still 14/14 |
