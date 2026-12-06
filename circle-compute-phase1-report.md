# CIRCLE COMPUTE — Phase 1 Report (governor-side core)

- **Date:** 2026-11-27 (CST)
- **Pipeline:** IX-PEER, step 1 — implementation of `~/workspace/operation-ix/circle-compute-design.md` (implemented to the design, not reinterpreted).
- **Deliverable:** Rust crate at `~/workspace/operation-ix/circle-compute-rs/` — zero dependencies, stdlib only.
- **Acceptance:** `cargo build` green (no warnings); `cargo test` green — **15/15** (1 unit + 14 acceptance). Real output in §3 below.
- **No network calls, no spend, no destructive git ops.** The crate is not yet a git repo (nothing committed anywhere).

---

## 1. What was built

| Design element | Where | Notes |
|---|---|---|
| Lifecycle state machine (design §2.7 + ENDOSYMBIOSIS §11) | `src/types.rs` `JobState`; `src/governor.rs` | Happy path Requested → ConsentPending → Authorized/Leased → Queued → Running → Completed → VerifiedResult → Released; terminals Denied(code), Expired, Cancelled, Failed, Quarantined, ResourceExhausted, IntegrityFailure, Unknown |
| Twelve typed refusal codes (design §4.3) | `src/types.rs` `RefusalCode` | All twelve, exact wire strings, pinned by test |
| Consent Mode A — per-job (design §2.4) | `Governor::receive_request` → `approve`/`decline` | Operator decision mints the grant + lease + consent-receipt triple |
| Consent Mode B — standing scoped policy (design §2.4) | `ConsentMode::Standing(StandingPolicy)` | In-bounds → auto-consent with the same per-job triple; out-of-bounds → falls back to Mode A (tested) |
| Grant store + lease store | `src/governor.rs` (private) | Minted **only** by the two consent paths; no public constructor/insert exists |
| Dispatch authorization | `Governor::dispatch` — the crate's only backend-touching method | Check order: job exists → not terminal → device standing → circle standing → grant live + scope-bound (job/user/device/class/ceilings) → lease live + claim → backend matches lease → input hashes verified → execute → usage ceilings → output-hash verification → receipt |
| Result verification + receipt record (design §2.5 step 5) | `Governor::dispatch` verification step; `ReceiptRecord` | Verifier recomputes SHA-256 over returned output bytes; backend's claimed hashes are never taken on trust |
| Execution backend seam + CPU stub (design §3) | `src/backend.rs` | `ExecutionBackend` trait; `CpuStubAdapter` labelled `"cpu-stub"` in its id, its output bytes, and every receipt. Deterministic pseudo-output derived from spec hash — **no real computation, and no GPU is faked** |
| SHA-256 (content addressing) | `src/sha256.rs` | FIPS 180-4, pinned by known-answer vectors incl. the 1M-block case |
| Wire data types (design §2) | `src/types.rs::wire` | `JobRequest`, `ConsentNotice`, `JobDecline` — plain data, no authority |

### The structural security property (design §3, final paragraph)

Enforced by API shape, and the acceptance tests double as the proof because they compile against the **public API only**:

- Grant/lease stores are private fields of `Governor`; the only minting paths are Mode A `approve` and Mode B auto-consent inside `receive_request`.
- `ConsentNotice` is an **output** of consent and is never an input to any decision. `Governor::verify_notice` is a read-only lookup (so a caller can *see* a notice is forged); `dispatch` does not consult notices at all — it re-validates grant + lease against governor state, per design §2.4.
- `dispatch` is the sole method accepting an `ExecutionBackend`, and it runs the full check sequence before the backend is touched. Every negative predicate below is observable as "backend execution count stayed 0".

### Phase-1 simplifications, stated plainly (not hidden)

1. **In-crate stores vs estate organelles.** Design §3 maps consent → `ref-credential-broker`, leasing → `ref-lease-queue`, proof → Proof Ledger (wsign). Phase 1 implements those *contracts* inside the governor so the lifecycle is standalone-testable; wiring/extraction to the actual organelles is a later step. The semantics (scoped, expiring, revocable grants; bounded claimable leases; verifier-side receipt records) follow the design; the receipt record is retained in the governor's store, **not** yet appended to the Proof Ledger or signed.
2. **Logical clock.** The governor takes `now` as a value (tests drive it); production wiring feeds wall time at the inbox boundary.
3. **Request expiry vocabulary.** An already-expired `job-request` terminates in state `Expired` and is reported in the outcome with code `lease_expired` — the §4.3 vocabulary has no request-expiry code; flagged here rather than silently extended.
4. **Grant and lease share one TTL** (`consent_ttl_sec`) in phase 1; the design does not require them to differ.

---

## 2. Predicate-by-predicate results (design §5)

All predicates below were run as real cargo tests (`tests/acceptance.rs`). "Backend count" = `CpuStubAdapter::execution_count`, the observable for dispatch attempts.

| Predicate | Result | Evidence from the run |
|---|---|---|
| **P2 shape** — consented job executes, result hash verifies, receipt emitted | **PASS** (Mode B and Mode A variants) | Receipt names job/lease/grant, spec + input hashes, adapter id `"cpu-stub"` (honest label), verdict Pass; output hash independently recomputed in the test from public data and matched; release → `Released` |
| **N1** — no consent → zero dispatches | **PASS** | Mode A, no approval: dispatch refused `consent_required`, backend count 0; after `decline`, state `Denied(consent_required)`, still 0, no lease/consent receipt exists |
| **N2** — revoked device → no execution | **PASS** | Consent minted, device revoked pre-dispatch: refused `device_revoked`, backend count 0, terminal `Denied(device_revoked)`, security event logged, no receipt |
| **N4** — forged consent notice gets nothing | **PASS** | Fabricated notice (`lease-9999`/`grant-9999`): `verify_notice` false, ids absent from stores, dispatch refused `consent_required`, backend count 0 — the local grant lookup is the only authority |
| **N5** — replayed request → single execution | **PASS** | Identical request delivered twice → `Duplicate`, exactly 1 consent record; one dispatch succeeds; second dispatch refused (lease consumed), backend count stays 1, exactly 1 receipt |
| **N7** — secret-shaped spec refused at consent | **PASS** | Spec declaring `DONOR_API_KEY`: refused at `receive_request` with `secret_access_denied` even under Mode B auto-consent; no grant/lease/consent receipt minted; dispatch refused with the same code; backend count 0 |

Supporting coverage (same run): circle-membership refusal for strangers (N3's governor half), `job_class_not_offered`, `resource_ceiling_exceeded` at admission, Mode B → Mode A fallback, grant revocation → `consent_revoked`, lease expiry → `lease_expired` + `Expired`, input hash mismatch → `input_hash_mismatch` + `IntegrityFailure` with zero executions, and the twelve-code wire-name table.

**Not implemented this phase** (per the design's own §5 boundary): P1 (transport advertisement/fallback rendering), P3's artifact-plane fetch half, P4 (a real CI job), P5 (serving data plane), P6 (adapter disconnect/re-lease), N3's and N8's transport halves, N6 (sandbox probes — the sandbox is the donor's container/VM layer, §4; the core's part, consent-time secret refusal, is N7 and passes).

---

## 3. Real run output

```text
$ cargo build
   Compiling circle-compute-rs v0.1.0 (/home/hatch/workspace/operation-ix/circle-compute-rs)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 15.30s

$ cargo test
running 1 test
test sha256::tests::known_answer_vectors ... ok
test result: ok. 1 passed; 0 failed

running 14 tests
test circle_membership_required_for_strangers ... ok
test class_not_offered_and_ceiling_exceeded_are_typed ... ok
test grant_revocation_stops_dispatch ... ok
test input_hash_mismatch_is_integrity_failure ... ok
test lease_expiry_stops_dispatch ... ok
test mode_b_out_of_policy_falls_back_to_per_job_consent ... ok
test n1_no_consent_no_execution ... ok
test n2_revoked_device_no_execution ... ok
test n5_replayed_request_single_execution ... ok
test n4_forged_consent_notice_gets_nothing ... ok
test n7_secret_shaped_spec_refused_at_consent ... ok
test p2_mode_a_operator_approval_path ... ok
test refusal_codes_have_stable_wire_names ... ok
test p2_consented_job_executes_and_receipt_verifies ... ok
test result: ok. 14 passed; 0 failed
```

---

## 4. Verification boundary (10-state ladder)

**TEST-VERIFIED (5/10)** — for the governor-core lifecycle, refusal vocabulary, both consent modes, and the structural no-transport-to-dispatch property, against the crate's public API with the CPU stub adapter.

Explicitly **not** claimed:

- **Not INTEGRATION-VERIFIED** — no Peer2Peer transport, no `ref-credential-broker` / `ref-lease-queue` / Proof Ledger wiring, no organelle-host dispatch, no Hyper9 surface. The §3 organelle mapping is implemented as in-crate contracts, not yet as composition with the estate organelles.
- **Not OPERATIONALLY-VERIFIED** — no real backend (the only adapter is the labelled stub), no sandbox/container isolation (design §4 enforcement is a later layer; N6 unrun), no live interop with upstream clients, no AMD execution (MITOCHONDRIA-EXEC remains gate-held; nothing here touches it).
- **P2's full form** (real adapter id `amd-instinct-rocm`, real workload) remains SPECIFIED-only, exactly as the design's §5 boundary states.

Next steps implied by the design (not started): transport wiring of the `x:lucidota.*` kinds in Peer2Peer-RS; store extraction onto credential-broker/lease-queue contracts; Proof Ledger append + signing of `ReceiptRecord`; sandbox layer for N6; MITOCHONDRIA backend adapters behind `ExecutionBackend`.
