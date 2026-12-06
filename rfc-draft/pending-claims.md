# PENDING CLAIMS — Circle Compute RFC package

Every claim in `rfc-issue.md` and `SPEC.md` that depends on unfinished
work, marked **[PENDING]**, with what would finish it. The drafts are
written to be submittable-honest once these resolve: no draft asserts any
item below as done, and neither draft contains a benchmark, performance
or superiority claim of any kind.

Status snapshot: 2026-11-27 (CST), from the OPERATION IX phase reports on
disk. Verdict key: PROVEN / DISPROVEN / UNKNOWN as in the phase reports.

---

## The pendings

### PC-1 — Rust Peer2Peer implementation passes upstream's in-tree vectors [PENDING]

- **Where it bears:** `rfc-issue.md` (Compatibility: test-vector paragraph;
  the filing notes; the checklist's "willing to help implement" line rests
  on being a real second implementer, per the engagement plan's sequencing:
  the RFC is not filed until this pass is real).
- **State:** crates `p2p-crypto` and `p2p-wire` exist under
  `~/workspace/operation-ix/peer2peer-rs/crates/` (implementation in
  progress). The vector sets are located and indexed
  (`~/workspace/operation-ix/compat/README.md`): v3 deterministic vectors
  (`packages/core/src/v3/__tests__/testdata/v3-vectors.json`) and the v2 Go
  cross-implementation set (`go-vectors.json`). **The pass has not been
  run.** Wire formats are PROVEN at source level (agent1 protocol audit +
  coverage completion, pin `cddb2472…` verified); execution-level
  equivalence — including the ed25519 strict-verify / torsion-rejection
  parity — is UNKNOWN until the run.
- **Finished by:** `cargo test` in `peer2peer-rs` against the transcribed
  v3 + Go vector sets, valid vectors verifying byte-identically and every
  invalid vector (incl. small-order traps) rejected, with the
  per-vector results table in the Agent 1 Phase 2 report.

### PC-2 — Live interop with upstream nodes [PENDING]

- **Where it bears:** `rfc-issue.md` (Compatibility and rollout: the
  older-client behaviour paragraphs describe protocol-text behaviour;
  demonstrating it live is this item) and `SPEC.md` §3/§7 receiver
  behaviour on a stock upstream client.
- **State:** every compatibility statement is PROVEN from primary text
  (`protocol.md:370`, `:317`, `:388`; `compatibility.md:56,132,173` —
  unknown kinds verified, opened, never parsed or authorised; fallback
  shown). No Rust↔upstream exchange has been executed. Design predicate
  **P1** (offer visible with the extension; only the fallback visible on a
  stock client) is SPECIFIED, not run.
- **Finished by:** an interop run — Rust client ↔ upstream TypeScript
  relay/client exchanging `x:lucidota.*` kinds, with the stock client
  rendering only fallbacks — captured envelopes and output recorded.

### PC-3 — The extension itself as a runnable package [PENDING]

- **Where it bears:** `SPEC.md` throughout (it specifies an implementable
  namespace) and `rfc-issue.md`'s reference-implementation offer.
- **State:** the **governor-side core exists and is test-verified**:
  `~/workspace/operation-ix/circle-compute-rs/` — lifecycle state machine,
  the 12 refusal codes, Mode A/B consent, grant/lease stores, dispatch
  re-validation — `cargo test` 15/15, with design predicates **N1, N2,
  N4, N5, N7 and the P2 shape PASS** against a CPU stub adapter that is
  labelled `"cpu-stub"` in its id, outputs and receipts (no real
  computation, no faked GPU). **Not built:** the Peer2Peer extension
  wiring itself (client-side `receive()`/render, offer/status state-kind
  publication), i.e. the transport halves of predicates N3 and N8 and all
  of P1.
- **Finished by:** the extension package (or Rust equivalent) loading in a
  client, rendering all six kinds, publishing the two state kinds, and
  handing requests to the governor core — with P1 and the transport halves
  of N3/N8 run as tests.

### PC-4 — CI-class demonstration (design predicate P4) [PENDING]

- **Where it bears:** `rfc-issue.md` Motivation and `SPEC.md` §4/§8 (the
  `ci` class is specified as a first-class shape, not an aspiration).
- **State:** SPECIFIED only. The lifecycle has run end-to-end solely
  against the labelled CPU stub (PC-3); no real test suite from a real
  repository has been executed across the lifecycle.
- **Finished by:** a `ci`-class job — a real repository's real test suite,
  pass/fail determined by the suite itself — completing the full
  offer → request → consent → execute → verify → result cycle.

### PC-5 — Serving window + data-plane lease credential (P5; design open item 2) [PENDING]

- **Where it bears:** `SPEC.md` §8's serving-classes paragraph.
- **State:** the lifecycle-per-serving-lease shape is designed; the
  concrete per-call credential the requester presents on the data channel
  (lease id + device signature over the call) is specified only at design
  level — the design record flags it UNKNOWN until it is pinned against
  the lease implementation's actual claim interface. P5 (≥10 accounted
  calls inside a window; call after expiry refused `lease_expired`) is
  SPECIFIED, not run.
- **Finished by:** the per-call credential pinned in the implementation,
  and a P5 run recorded.

### PC-6 — AMD GPU inference demonstration (P2 full form; P6) [PENDING]

- **Where it bears:** `SPEC.md` §3 (`amd-instinct-rocm` named as a
  backend example) and §8 (adapter identity in receipts). **Neither draft
  promises this demonstration, on any date.**
- **State:** gate-held under OPERATION MITOCHONDRIA §9: nothing is
  provisioned or spent until local preparation passes **and** the
  operator authorises billable execution ($100 ceiling; recon notes
  MI300X-only, ATL1, ≈38.6 GPU-hours per $100 at the documented
  $2.59/GPU-hour, credit expiring 30 days from deposit). P2 currently
  passes only in its CPU-stub shape (PC-3); P6 (accelerator disconnect →
  `backend_unavailable` or a recorded CPU re-lease) is SPECIFIED, not run.
- **Finished by:** MITOCHONDRIA-EXEC executing after the §9 gate, with
  receipts naming adapter id `amd-instinct-rocm`.

### PC-7 — Proof Ledger wiring of the execution receipt [PENDING]

- **Where it bears:** `SPEC.md` §8 (`ledger_receipt`) and §11 item 11.
- **State:** phase 1's receipt is a `ReceiptRecord` held in the governor
  core's own store — **not yet appended to the estate Proof Ledger and not
  yet wsign-signed** (phase-1 report, simplification 1, stated there
  plainly). The verifier≠executor separation holds inside the core
  (verification recomputes output hashes; the backend's claimed hashes are
  never taken on trust).
- **Finished by:** the receipt path wired to the Proof Ledger with signed
  receipts, verified by the requester against output hashes (design
  predicate P3's full form).

### PC-8 — Estate organelle wiring (grant/lease stores) [PENDING]

- **Where it bears:** `rfc-issue.md`'s consent description (grant + lease
  + receipt in the donor's stores) — true of the core's in-crate stores;
  the estate-organelle form is this item.
- **State:** phase 1 implements the credential-broker / lease-queue
  *contracts* inside the governor so the lifecycle is standalone-testable.
  Extraction/wiring to the actual estate organelles (`ref-credential-broker`,
  `ref-lease-queue`) is a later step, per the phase-1 report.
- **Finished by:** the governor core dispatching against the real
  organelles with the same acceptance tests green.

### PC-9 — Conformance test vectors for the new kinds [PENDING]

- **Where it bears:** `rfc-issue.md` (Compatibility: "Test vectors" —
  marked [PENDING] inline there as well).
- **State:** no vector files for `x:lucidota.*` kinds exist yet. Upstream's
  RFC process lands vectors with the spec PR, generated from the reference
  implementation.
- **Finished by:** vector files (valid bodies, cap violations, unknown
  fields, fallback rendering for all six kinds) generated from the PC-3
  implementation and shipped with the spec PR — never regenerated to make
  a test pass.

### PC-10 — Sandbox probe suite (design predicate N6) [PENDING]

- **Where it bears:** `SPEC.md` §10 (the execution boundary is stated
  normatively) and `rfc-issue.md`'s malicious-job analysis.
- **State:** §10 is a conformance requirement, not a measured result. The
  governor core's consent-time part (secret-shaped spec refused — N7)
  passes; the runtime probes (read outside the two mounts, read a donor
  secret, non-allowlisted egress, write to another job's volume) run
  against the donor's container/VM layer, which is not yet built.
- **Finished by:** the isolation runtime in place and the N6 probe script
  run inside a live job, every probe denied with its §9 code in the audit
  log.

---

## What is NOT pending (safe as written)

- All protocol mechanics cited (extension rules §8, unknown-kind
  behaviour, cap gating, state-kind rules, fallback semantics): PROVEN
  from `docs/protocol.md` / `docs/compatibility.md` / `docs/extensions.md`
  text in the pinned clone.
- The upstream Circle Compute source text: exactly `README.md:293` and
  `docs/roadmap.md:109–117`, quoted verbatim in the design record; the
  drafts attribute nothing further to upstream.
- The governor-core predicate results N1, N2, N4, N5, N7 and the P2 shape:
  PROVEN as scoped — real `cargo test` output, CPU stub adapter honestly
  labelled, recorded in `circle-compute-phase1-report.md`. The drafts cite
  them only as design-record predicates, never as production evidence.
- The 12 refusal codes and the lifecycle state machine: implemented and
  pinned by tests in `circle-compute-rs`.
