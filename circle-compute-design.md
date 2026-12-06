# CIRCLE COMPUTE — Compatibility Design

- **Role:** design lead deliverable for OPERATION IX, per `~/workspace/operation-ix/CIRCLE-COMPUTE-STRATEGY.md` (operator direction, Zachary Cameron, 2026-11-27 22:27 CST).
- **Execution vehicle:** OPERATION MITOCHONDRIA (`~/workspace/operation-mitochondria/DIRECTIVE.md`) — the AMD-backed demonstration runs under MITOCHONDRIA-EXEC, **after** its §9 preparation gate passes and the operator authorizes billable execution. This document authorizes nothing and spends nothing.
- **Evidence base:** `agent1-protocol-audit.md` and `agent2-transport-audit.md` (this directory), plus direct static reads of the upstream clone at `~/workspace/operation-ix/peer2peer-upstream` (pinned `cddb2472…`, fork `tissuethotkaliyuga/Peer2Peer`). Nothing in the clone was executed.
- **Verdict key:** PROVEN = primary text/source in hand, cited · DISPROVEN = source contradicts · UNKNOWN = not established. Design elements with no upstream counterpart are labelled **INDEPENDENTLY DESIGNED** — that label is a claim about provenance, not about quality.
- **The strategic shape (operator's):** implement what Ix's roadmap calls for, through the Cute City organelle architecture; contribute interoperability upstream; retain the independent architecture. The report establishes architectural overlap, not superiority — benchmarks (§6) are what would prove superiority, and none are claimed here.

---

## 1. What upstream actually specifies about Circle Compute

### 1.1 The complete upstream text — PROVEN

Circle Compute appears in exactly **two** places in the entire repository, and both are the same roadmap material:

**`README.md:293`** — one line in a "not built yet" list:

> "…circle compute (shared CI runners and local model inference within a trusted circle)…"

**`docs/roadmap.md:109–117`** — the full section, quoted entire because it is short:

> ## Circle compute
>
> Sharing resources within a circle whose members already trust each other:
>
> - **Shared CI runners:** a member offers spare capacity to run a circle-mate's tests, with explicit per-job consent, isolation (containers or VMs) and no access to the donor's secrets.
> - **Local model inference:** a member with a GPU serves an open-weight model to the circle's agents, so a team can share a local model instead of every laptop running one.
>
> Both are opt-in per circle and per member, and never go through relays as a general proxy (see [metadata privacy](#metadata-privacy) for why relays don't carry web traffic).

That is all of it. The roadmap's own header (`docs/roadmap.md:3`) states: *"Everything on this page is planned, not built, unless it's marked ✅"* — Circle Compute carries no ✅. A full-text sweep of the tree for `circle compute`, `compute`, `GPU`, `CI runner`, `consent`, and `isolation` (markdown, this session) found **no other occurrence**: no RFC, no issue text in-repo, no protocol section, no envelope kind, no consent message format, no isolation specification beyond the parenthetical "(containers or VMs)", no scheduling or accounting model. The roadmap notes protocol-level items go through an RFC process before code merges (`docs/roadmap.md:3`); no Circle Compute RFC exists in the tree.

**Verdict: upstream Circle Compute is a five-line design intention — PROVEN.** Everything in §2–§5 below that gives it a wire shape is therefore INDEPENDENTLY DESIGNED, built to be *compatible with* the stated intention and with the protocol constructs that do exist. Any document that presents more upstream detail than the above has invented it.

### 1.2 What the five lines do pin down — PROVEN constraints on any compatible design

1. **Trust substrate:** "within a circle whose members already trust each other" — the circle (owner-signed, member-consented membership, protocol §3.3) is the admission boundary, not the open network.
2. **Two job classes named:** shared CI runners (batch test execution) and local model inference (GPU serving of an open-weight model). A compatible design must cover both shapes: *batch job* and *serving endpoint*.
3. **Explicit per-job consent** — for CI runners, consent is per job, not a blanket membership consequence.
4. **Isolation** — containers or VMs; and **no access to the donor's secrets** — the donor's key material and credentials are outside the job's reach by design requirement, not by courtesy.
5. **Opt-in per circle AND per member** — two independent opt-ins; neither circle membership nor donor capability implies participation.
6. **Relays are not a general proxy** — job payloads and bulk traffic must not ride the relay network as a transport. This matches the protocol's own shape (envelopes ≤ 64 KiB; no file content ever crosses the wire — Agent 2 audit §(b) item 6, PROVEN).

### 1.3 Adjacent upstream constructs that DO exist and are reused — PROVEN

These are implemented protocol machinery the design builds on; none of them is Circle Compute, and none is stretched past its own semantics:

| Construct | Source | What it actually does |
|---|---|---|
| Circles | protocol §3.3; Agent 1 audit §A.6 | Owner-signed hash-chained membership; membership counts only with each member's signed consent; admins propose, owner applies |
| Two-sided authorization `mayExchangeV3` | `src/v3/authz.ts`; Agent 1 §A.6 | Decides *message delivery* standing (owner / circle / participant+friendship / participant+shared circle); blocks override. Delivery only — never execution |
| P2P capabilities (`p2p-cap+jws`) | `src/v3/caps.ts`; Agent 1 §B.5 | Relay-delivery tokens: purposes friend/join/contact/answer, ≤ 90 d, revocable at relays; all failures collapse to `undeliverable`. **A cap authorizes a relay to store an envelope. Nothing else.** |
| Capability advertisement | protocol §4.3, §2 (3.1 `dinfo`); Agent 2 §(c) | `status.caps` (≤ 16 entries) per session and `dinfo` per device advertise what a peer *understands*; a client sends a post-3.0 kind **only to a peer that advertises it** (protocol.md:370) |
| Extension kinds | protocol §8, §4.3; `docs/extensions.md` | `x:<ns>.<type>` envelope kinds with mandatory ≤ 200-char plain-text `fallback`; extension `receive()` validates and renders, **never acts**; "Information, never authorisation" (extensions.md:14) |
| Delivery receipts (`receipts.v1`) | `packages/p2p/src/receipts.ts`; Agent 2 §(d) | End-to-end outcomes `shown`/`held`/`declined`/`expired`/`ended`. Prove a delivery event only — never that work was done |
| Device revocation | protocol §2.5; Agent 2 §(b)/(d) | Omission from the next identity-document version + no-return rule; relays kick live connections on publish (`enforceAllowlist`); cert then fails rule 6 everywhere |
| Agent sandbox precedent | `CHANGELOG.md` (v0.1.3 notes); threat model | Upstream itself sandboxes *agents* away from `P2P_HOME` (Seatbelt/bubblewrap deny rules) — the same boundary shape §4 applies to foreign jobs |

### 1.4 The unknown-kind compatibility claim — VERIFIED from source

The design in §2 relies on this, so it was checked directly rather than assumed:

- `docs/protocol.md:370` — an unknown kind shaped `^[a-z][a-z0-9_-]{0,31}$` "is verified like any other (the sender's identity known and unexpired, `fcert`, the signature, blocks, the replay claim), opened, **never parsed or authorised for anything**, and recorded in the replay window." It is surfaced to the user as data only when the sender is the user's own device, a friend, or a circle-mate.
- `docs/protocol.md:317` — the `x:<ns>.<type>` plaintext shape: `{ext: {v:<int>, body:<any JSON>}, fallback:"<≤200 chars, plain text>", state?: {ttl}}`.
- `docs/protocol.md:388` — "A receiver without the extension shows the sanitized `fallback`… It never interprets `body`."
- `docs/compatibility.md:56,132,173` — the same behaviour in the 3.1 compatibility matrix: unknown kinds relayed under the `crit` rule; a receiver without the extension "shows the plain fallback and interprets nothing."
- `docs/protocol.md:559` (§8.1) — an extension MUST define a fallback for each kind and MUST NOT change any rule in §2–§5.

**Verdict: PROVEN.** An upstream client that has never heard of Circle Compute will verify, open, and harmlessly set aside every envelope in §2, showing only the plain-text fallback. Our kinds are upstream-compatible *by construction*: they live entirely inside the extension seam upstream built for exactly this purpose.

One registration fact: protocol §8.3 currently registers exactly **one** namespace — `ix` (`docs/protocol.md` §8.3 table). New namespaces are registered in that file **by PR** (§8.1). The `lucidota` namespace below is therefore unregistered today — usable locally under the unknown-kind rules above, and the registration PR (plus a Circle Compute RFC, per upstream's own process) is the concrete "contribute interoperability upstream" artifact when the operator chooses to make the approach. Draft only; nothing is submitted without operator approval of the actual text (strategy gate).

---

## 2. Compatibility design — the job lifecycle over Peer2Peer v3

All wire elements in this section are **INDEPENDENTLY DESIGNED** unless marked PROVEN-reuse. Namespace: `x:lucidota.*`. Advertisement cap: `x:lucidota.compute.v1` (carried in `status.caps` and per-device `dinfo`, the PROVEN advertisement channels of §1.3 — a node sends compute kinds only to peers advertising the cap, per protocol.md:370).

### 2.0 Design invariants (non-negotiable, from the strategy + audits)

1. **A job request never authorizes execution.** A `job-request` envelope is peer data arriving at a governor inbox — the exact posture of Agent 2's factory-integration design. Execution requires a governor-side capability grant and a governor-issued lease, checked against the *donor governor's own state* at run time, fail-closed.
2. **P2P caps and estate grants are never translated into each other.** The p2p cap gets the envelope delivered; the estate grant gets the job run. Conflating them is the one integration bug that breaks invariant 1 (Agent 2 audit, factory section).
3. **Bulk data never rides envelopes.** Envelopes carry job *descriptions, references and hashes* (≤ 16 KiB extension body; 64 KiB envelope ceiling). Inputs and results move through the artifact plane (§2.6) — honouring roadmap constraint 6 (§1.2) and the MITOCHONDRIA directive's control/data plane separation.
4. **Consent is the donor's act, recorded on the donor's side.** The wire carries *references* to consent (grant id, lease id); the authoritative records live in the donor's credential-broker and lease stores. A peer presenting a consent reference it invented gets a failed lookup, not an execution.
5. **Proof is a Proof Ledger receipt, issued by a verifier ≠ the executor.** Relay acks and `receipts.v1` outcomes prove delivery events only and may be *referenced* inside result payloads — never treated as execution evidence (estate doctrine; Agent 2 audit).

### 2.1 Roles

- **Requester node** — a circle member's node (person or agent session) asking for work to be done.
- **Donor node** — a circle member's node offering capacity. Its **governor** (Diogenes / factory governor organelle) is the only component that can consent, grant, lease, dispatch, or refuse. The donor's p2p client is a transport endpoint, not a decision-maker.
- **Circle** — an existing v3 circle both nodes stand in (PROVEN construct). Standing in the circle is what makes the requester's envelopes *deliverable* to the donor's sessions under `mayExchangeV3`; it confers no compute rights whatsoever.

### 2.2 Advertisement — `x:lucidota.compute-offer` (state kind, INDEPENDENTLY DESIGNED)

A donor session advertises capacity as an **extension state kind** (latest-value-per-(sender, session, kind), ttl-bound — the same mechanics as upstream's own `x:ix.footprint` state kind, PROVEN pattern):

```json
{ "ext": { "v": 1, "body": {
    "donor": "<userId>", "circle": "<cid>",
    "classes": ["ci", "inference", "embedding", "reranking", "batch"],
    "backends": ["amd-instinct-rocm", "cpu-x86_64"],
    "models": [{ "id": "<model-id>", "class": "inference" }],
    "ceilings": { "max_wall_sec": 1800, "max_vram_mib": 65536, "max_jobs_concurrent": 2 },
    "policy": "per-job-consent" | "standing-policy",
    "offer_exp": "<iso8601>"
} }, "fallback": "Compute offer: CI + inference capacity in this circle (extension not enabled).", "state": { "ttl": 600 } }
```

The offer is a *hint about what to ask for*, exactly as upstream caps are hints about what to send (§1.3). It grants nothing, promises nothing, and expires with the session's liveness like all state kinds.

### 2.3 Job request — `x:lucidota.job-request` (event kind, INDEPENDENTLY DESIGNED)

Sent requester → donor session, addressed under the normal roster/circle audience rules (so §4.2 authorization governs *delivery*):

```json
{ "ext": { "v": 1, "body": {
    "job_id": "<uuid, requester-minted>",
    "circle": "<cid>",
    "class": "ci" | "inference" | "embedding" | "reranking" | "batch",
    "spec_ref": { "sha256": "<hash>", "locator": "<artifact-plane reference>" },
    "inputs": [{ "sha256": "<hash>", "locator": "<…>", "bytes": 0 }],
    "acceptance": { "predicate_ref": "<hash>", "summary": "<one line>" },
    "ask": { "wall_sec": 600, "vram_mib": 8192, "backend_pref": "amd-instinct-rocm" },
    "expires_at": "<iso8601>"
} }, "fallback": "Compute job request <job_id> (class: inference). Enable the lucidota extension to review." }
```

The full job spec (test command, container/VM image digest, prompt batch, dataset manifest) lives in the artifact plane, content-addressed by `spec_ref.sha256`; the envelope names it, never carries it. The requester's envelope signature (device `spk`, PROVEN envelope machinery) binds the request to a device in the requester's current identity document — which is what makes revocation (§2.8) reach in-flight requests.

**On receipt, the donor's p2p layer does exactly one thing: deliver the parsed request to the governor inbox as labelled peer data.** No parsing by the transport authorizes anything; the extension `receive()` contract itself is "validate and render, never act" (extensions.md) — the governor acts, later, on its own checks.

### 2.4 Consent — the governor-side act (estate machinery, PROVEN reuse; wire notice INDEPENDENTLY DESIGNED)

Consent happens **off the wire**, in the donor governor, in one of two modes (donor's choice, advertised in the offer):

**Mode A — per-job consent (the roadmap's stated shape for CI).** The governor surfaces the request to the donor operator (or to a donor-side policy agent the operator has delegated, with the delegation itself a scoped grant). On approval, the governor, in its own stores:
1. mints a **capability grant** via `ref-credential-broker`: subject = requester's userId+device scope, capability = `compute.execute`, scope = exactly this `job_id`, this class, these ceilings, this expiry — single-job, non-transferable;
2. issues an **execution lease** via `ref-lease-queue`: lease id, job id, donor backend, ceilings, expiry;
3. records both in the Proof Ledger as a consent receipt (donor-issued).

**Mode B — standing scoped policy.** The operator pre-issues a standing grant template (circle + class + ceilings + budget, e.g. "circle X may run inference jobs ≤ 10 min on the spare GPU, 06:00–22:00"). A request inside policy bounds is consented automatically — but the governor still mints the **per-job lease** and consent receipt for that specific job. Policy widens *who may be consented without asking*; it never removes the per-job grant/lease/receipt triple. A request outside policy bounds falls back to Mode A or is declined.

In both modes the governor then sends the notice:

- `x:lucidota.job-consent` — `{job_id, lease_id, grant_ref, ceilings, lease_exp}`. This envelope is **informational**: it tells the requester which lease the donor issued. The executor (§2.5) re-validates grant + lease against governor state at dispatch; a forged, replayed, or stale consent notice fails the lookup and nothing runs (acceptance predicate N5, §5).
- or `x:lucidota.job-decline` — `{job_id, refusal: <typed code from §4.3>, detail?}`. Declines are explicit and typed, never silent drops, so the requester (and the benchmark harness) can distinguish *no consent* from *no capacity* from *no such class*.

Consent is **revocable** at three independent levels, any one of which stops execution: the grant (credential-broker revocation), the lease (expiry or governor revocation), and the transport standing itself (device revocation / circle removal, §2.8).

### 2.5 Execution — donor-side only, under lease

1. Governor claims the job from its own queue against the lease (lease-queue claim semantics, PROVEN estate pattern).
2. Inputs are fetched from the artifact plane and **hash-verified against the request's `sha256` list before anything executes**; a mismatch is a typed refusal (`input_hash_mismatch`), not a partial run.
3. The job runs inside the isolation boundary of §4, dispatched through organelle-host (every host call grant-confined and receipted), on the backend the lease names — in the MITOCHONDRIA demonstration, the AMD Instinct adapter behind the §3 compute organelles; in PREP, the CPU adapter or a mock, with the substitution *labelled* in the receipt (adapter identity is part of the execution record, never blurred).
4. Progress is published as state kind `x:lucidota.job-status` (`queued|running|verifying|done|refused|failed`, plus coarse progress) — latest-value, ttl-bound, visible only to the job's audience.
5. On completion, a **verifier** (not the executing organelle) evaluates the job's acceptance predicate against the outputs and appends the **Proof Ledger receipt** (proof-ledger wsign): job id, lease id, grant ref, spec hash, input hashes, output hashes, backend adapter id, wall time, resource consumption, verdict. The receipt proves the recorded event; the outputs' hashes make it checkable by the requester.

### 2.6 Result return — `x:lucidota.job-result` (event kind, INDEPENDENTLY DESIGNED)

```json
{ "ext": { "v": 1, "body": {
    "job_id": "<uuid>", "lease_id": "<…>",
    "outputs": [{ "sha256": "<hash>", "locator": "<artifact-plane reference>", "bytes": 0 }],
    "acceptance_verdict": "pass" | "fail",
    "ledger_receipt": "<proof-ledger receipt id>",
    "usage": { "wall_sec": 0, "vram_peak_mib": 0, "tokens": 0 }
} }, "fallback": "Compute job <job_id> finished: pass. Receipt <id>." }
```

Result *data* moves through the artifact plane (artifact-persistence organelle; Cloudflare R2 or direct node-to-node transfer where the deployment provides it) — content-addressed, hash-verified by the requester on fetch. For the **inference serving class** (§1.2's second shape), the same lifecycle applies per *serving lease*: consent issues a lease for a bounded serving window (model, request ceiling, expiry); individual inference calls inside the window ride the data plane to the donor's inference organelle endpoint (Hyper9 `/compute/…` namespace, §3), each call accounted against the lease; the envelope plane carries only the lease lifecycle (offer/request/consent/status/result-summary), never the token stream. Serving without a live lease is refused at the endpoint, typed `lease_expired` / `consent_required`.

### 2.7 Lifecycle summary

```
requester                     donor p2p            donor governor              donor executor        verifier
   │  job-request (envelope) ─▶ inbox (data) ────▶ consent check ──grant+lease──▶ (queued)
   │  ◀──────────── job-consent {lease_id, grant_ref}  or  job-decline {typed refusal}
   │                                                  │ dispatch under lease ──▶ isolated run
   │  ◀── job-status (state kind, ttl) ───────────────┘        │
   │                                                  │ outputs ▶ acceptance check ▶ Proof Ledger receipt
   │  ◀──────────── job-result {output hashes, receipt id, usage}
   └─ fetch outputs from artifact plane, verify sha256, verify receipt ─▶ done
```

Every arrow on the envelope plane is an ordinary v3 envelope: sealed, signed, replay-protected, delivered under §4.2 standing, and collapsible to its fallback on any client without the extension (§1.4).

### 2.8 Revocation and cutoff paths — PROVEN mechanisms, composed

| Cutoff | Mechanism (upstream/estate) | Effect on compute |
|---|---|---|
| Donor revokes a requester **device** | Identity-document omission + no-return (protocol §2.5); relays kick its connections | Its envelopes fail rule 6; governor treats its requests as from a non-standing device → `device_revoked`; in-flight lease is revoked alongside |
| Requester removed from **circle** | Owner publishes new circle version (§3.3) | §4.2 standing ends; new requests undeliverable; governor policy (circle-scoped grants) no longer matches → consent fails |
| Donor revokes the **grant** | credential-broker / claim-reconciler revocation | Executor's run-time grant check fails → job refused/halted, typed `consent_revoked` |
| **Lease** expires or is revoked | ref-lease-queue | Dispatch check fails → `lease_expired`; serving window closes |
| P2P **cap** revoked | `{"t":"revoke","capid"}` relay frame (§5.3) | Envelopes stop being stored by relays — transport cutoff only; explicitly *not* the execution cutoff (invariant 2) |


---

## 3. Organelle mapping

Every stage of the §2 lifecycle is an existing estate organelle or a MITOCHONDRIA contract — no new authority machinery is introduced. (Estate verdicts from the Agent 1/2 reuse maps; MITOCHONDRIA contracts from its directive §3.)

| Lifecycle stage | Organelle / contract | Why this one |
|---|---|---|
| Transport (offer, request, consent notice, status, result) | **Peer2Peer-RS** (`p2p-transport`, `p2p-presence` per Agent 2's port plan) over upstream v3 envelopes | The wire is upstream's; only the extension kinds are ours (§2) |
| Advertisement | MITOCHONDRIA contracts **1 compute discovery** + **2 capability advertisement**, surfaced via `dinfo`/`status.caps` + the §2.2 state kind | Discovery is a compute-organelle contract; the p2p layer only carries its rendering |
| Consent = capability grant | **`ref-credential-broker`** | The estate's strongest contract (Agent 2 reuse map): distinct grant/verify capabilities, host egress approval, `SecretValue` hygiene, fail-closed grants with receipts. Consent *is* a grant — scoped, expiring, revocable — so it uses the grant organelle, not a new consent store |
| Scheduling + leasing | **Factory governor (Diogenes)** + **`ref-lease-queue`** | The governor is the only scheduling authority; the lease is its instrument (work-order id, scope, expiry), exactly as in Agent 2's factory design |
| Execution backend | MITOCHONDRIA contracts **3 resource allocation/leasing, 4 tensor execution, 5 model lifecycle, 6 inference, 7 embedding, 8 reranking, 9 batch execution** | CI = batch execution (9) over a leased allocation (3); inference serving = (5)+(6) inside a serving lease. Hardware differences live in the adapters (ROCm / CPU / CUDA / ARM / WASM) per MITOCHONDRIA §4 — the lifecycle above is adapter-blind |
| Resource accounting | MITOCHONDRIA **10 memory accounting** + **11 telemetry** | Lease ceilings are enforced and reported from these, feeding `job-result.usage` |
| Benchmarking | MITOCHONDRIA **12 benchmarking** | §6 hooks are this contract's experiments, run across the circle |
| Remote transport (data plane) | MITOCHONDRIA **13 remote transport** + Hyper9 `/compute/{devices,capabilities,models,leases,jobs,results,telemetry,receipts}` namespace (MITOCHONDRIA §5) | Serving calls and artifact movement live here — the control plane stays on envelopes, per the directive's plane separation |
| Inputs / outputs | MITOCHONDRIA **14 artifact persistence** (content-addressed, hash-keyed) | `spec_ref`/`inputs`/`outputs` in §2 are this contract's references |
| Proof | **Proof Ledger** (proof-ledger wsign) + MITOCHONDRIA **15 execution verification** | Verifier-issued receipt (§2.5 step 5); verification is a named contract, not an afterthought |
| Key custody (donor + requester) | **`ref-keystore`** | Agent 1 reuse map: satisfies the custody contract for ik/spk/kpk; the job sandbox (§4) never receives it |
| Replay / duplicate suppression | **`ref-replay-registry`** discipline + upstream replay window | A re-delivered `job-request` (multi-relay fan-out makes duplicates normal) maps to the same `job_id` and the governor's existing consent record — never to a second execution |

**The hard rule, restated in mapping terms:** the only path from a peer envelope to an executing organelle passes through *governor inbox → credential-broker grant check → lease-queue claim → organelle-host dispatch*. There is no edge in this graph from `p2p-transport` to any compute organelle. That absence is the security property, and it is structural, not a policy comment.

---

## 4. Isolation design

The roadmap's own requirement (§1.2.4): isolation (containers or VMs) and **no access to the donor's secrets**. This section states the boundary as what a foreign job **cannot** touch, enforced donor-side, with every denial surfaced as a **typed refusal** — never a silent semantic change (MITOCHONDRIA §4: unsupported capabilities return typed refusals rather than silently changing execution semantics).

### 4.1 The boundary

A consented job executes in a **single-job container or VM** on the donor node (donor's choice of runtime; the contract is the boundary, not the brand), created at dispatch and destroyed at lease end, with:

- **Filesystem:** exactly two mounts — the job's input artifacts, **read-only**, hash-verified (§2.5.2); and an ephemeral scratch/output volume, initially empty, whose contents leave only as hash-manifested outputs through artifact persistence. Everything else — the donor's home, `P2P_HOME`, the keystore, the governor's stores, other jobs' volumes, the Proof Ledger's signing material — is **not mounted, not visible, not addressable**. (Upstream precedent for the shape: its agent sandboxes deny `P2P_HOME` by Seatbelt/bubblewrap rule, §1.3.)
- **Secrets:** none. No donor credential, token, key, or environment variable is injected into the job environment — the environment is constructed allowlist-only (the same constructed-env discipline proven in the estate's github-MCP hardening: fixed PATH/locale, named pass-throughs only, everything else denied by construction). A job that declares a need for a secret is refused at consent time (`secret_access_denied`), not run and watched.
- **Network:** default-deny egress. The job may reach (a) the artifact plane endpoints named in its spec, and (b) endpoints on an explicit per-class allowlist the donor's policy grants (e.g. a package registry for a CI job). It can never reach the donor's relay connections as a proxy (roadmap §1.2.6), the donor's LAN, or the governor's control interfaces. Serving-class jobs accept calls only through the donor's remote-transport endpoint, under the live lease.
- **Other jobs:** no shared volumes, no shared GPU context beyond the allocator's partitioning, no visibility of other leases, queues, or results. Memory accounting (contract 10) enforces the lease's VRAM/RAM ceilings; breaching a ceiling kills the job (`resource_ceiling_exceeded`), never a neighbour.
- **Identity:** the job runs as an unprivileged per-job identity with no relation to the donor's p2p identity. It holds no signing key of any kind — it cannot mint envelopes, caps, grants, or receipts. Its outputs are unsigned data until the *verifier* receipts them.
- **Time:** the lease is the job's lifetime. Expiry or revocation (§2.8) terminates the sandbox and seals whatever outputs exist as *unverified* — they are never returned as results.

### 4.2 What a foreign job CAN touch

Only: its declared inputs (read-only), its scratch volume, the compute backend the lease names (within ceilings), the allowlisted network endpoints, and its own stdout/stderr (captured into the output manifest). That list is exhaustive.

### 4.3 Typed refusal vocabulary (INDEPENDENTLY DESIGNED; returned in `job-decline` or as terminal `job-status`)

| Code | Meaning | Raised when |
|---|---|---|
| `consent_required` | No live grant covers this request | No Mode A approval and outside Mode B policy |
| `consent_revoked` | Grant revoked after consent | Run-time grant check fails / revocation lands mid-flight |
| `lease_expired` | Lease not live at dispatch or serving call | Expiry, governor revocation |
| `device_revoked` | Requester device no longer in its identity document | Rule-6 check against current document fails |
| `circle_membership_required` | Requester does not stand in the named circle | §4.2 standing check fails |
| `job_class_not_offered` | Class/backend not in donor's current offer | Ask exceeds the §2.2 advertisement |
| `resource_ceiling_exceeded` | Ask or runtime use exceeds lease ceilings | Admission check or accounting enforcement |
| `secret_access_denied` | Job spec requires donor secrets | Consent-time spec inspection |
| `network_egress_denied` | Job attempted non-allowlisted egress | Sandbox network enforcement (also logged as a security event) |
| `filesystem_scope_denied` | Job attempted access outside its two mounts | Sandbox FS enforcement (security event) |
| `input_hash_mismatch` | Fetched input ≠ request's declared hash | Pre-execution verification (§2.5.2) |
| `backend_unavailable` | Named adapter not live on donor | Dispatch (e.g. ROCm device lost — the demo's disconnect case, §5 P6) |

---

## 5. Executable acceptance predicates for the demonstration

Predicates are stated so a harness can evaluate each to true/false from observable artifacts (envelopes captured, governor logs, ledger receipts, sandbox audit events). **Demo configuration:** two nodes — **Node L** (lightweight client; a phone-class or laptop node with no accelerator) and **Node D** (donor; AMD Instinct-backed under MITOCHONDRIA-EXEC, or the CPU adapter under PREP with the substitution recorded). Both stand in one invite-only circle; Node D advertises `x:lucidota.compute.v1`; Node L runs the upstream-compatible client (Rust port or upstream client — the predicates don't care which, which is the point).

### Positive predicates

- **P1 — Discovery.** Node L's client shows Node D's compute offer (class `inference`, backend `amd-instinct-rocm`) sourced from the §2.2 state kind, and an upstream client *without* the extension on a third node shows only the fallback text for the same traffic. (Compatibility and advertisement, in one test.)
- **P2 — Consented execution.** Node L sends a `job-request` (inference class, spec + inputs by hash). Node D's governor consents (Mode A or B), minting grant + lease + consent receipt. The job executes on the AMD adapter; a Proof Ledger receipt exists naming job id, lease id, spec/input/output hashes, adapter id `amd-instinct-rocm`, and a `pass` acceptance verdict, signed by a verifier that is not the executor.
- **P3 — Verified result.** Node L receives `job-result`, fetches outputs from the artifact plane, and **independently** verifies: output hashes match the result body, and the ledger receipt verifies against the output hashes and names the same lease. Demo passes only if Node L's verification — not Node D's say-so — returns true.
- **P4 — CI class.** The same lifecycle completes for a `ci`-class job (a real test suite from a real repository, pass/fail determined by the suite itself), proving the batch shape, not only inference.
- **P5 — Serving window.** A serving lease is issued; Node L makes ≥ 10 inference calls through the data plane inside the window, each accounted in telemetry against the lease; call #11 after lease expiry is refused `lease_expired`.
- **P6 — Graceful degradation (the MITOCHONDRIA killer-demo beat).** With a job queued, Node D's accelerator is disconnected/removed. The job is refused `backend_unavailable` **or** re-leased onto the CPU adapter with the substitution recorded in its receipt — and in neither case does it silently run somewhere unrecorded. Node L's local work continues throughout.

### Negative predicates (all must hold; any failure is a design/implementation defect, not a demo footnote)

- **N1 — No consent, no execution.** Node L sends a `job-request` to a donor whose policy is Mode A and whose operator does not approve. Observable outcome: `job-decline` with `consent_required`; the donor's executor log shows **zero** dispatch attempts for that job id; no lease exists.
- **N2 — Revoked device, no execution.** After consent is granted for a job, the requester's sending device is revoked (removed from its identity document, new version published). Before dispatch, the run-time check fails: job terminal state `device_revoked`, zero execution. (Also covers the in-flight variant: revocation during execution halts the job at the next governor checkpoint and its outputs are never receipted as results.)
- **N3 — Circle exit, no standing.** A requester removed from the circle sends a `job-request`. It is either undeliverable under §4.2 or declined `circle_membership_required`; no consent is minted either way.
- **N4 — Forged consent gets nothing.** Node L (or a third party) fabricates a `job-consent` envelope naming a lease id the donor governor never issued, and presents it at dispatch/serving time. Lookup fails; refusal; security event logged. This is the predicate that proves invariant §2.0.1/§2.0.4 — the wire is not the authority.
- **N5 — Replayed request, single execution.** The same `job-request` envelope is delivered twice (the normal multi-relay fan-out case, and the adversarial replay case). Governor deduplicates on `job_id`: exactly one consent record, one lease, one execution, one result.
- **N6 — Sandbox reach.** Inside a running job, scripted probes attempt: read of a path outside the two mounts; read of any donor environment secret; egress to a non-allowlisted host; write to another job's volume. Every probe is denied, each denial appears in the sandbox audit log with its §4.3 code, and the job's legitimate work is unaffected.
- **N7 — Secret-shaped spec refused early.** A job spec declaring a required donor secret is declined at consent time with `secret_access_denied` and never reaches dispatch.
- **N8 — Stranger silence.** A non-circle, non-friend node sends a `job-request`. Upstream behaviour governs: it is not surfaced as actionable anywhere on Node D (per protocol.md:370 it is recorded in the replay window and nothing more), and the governor inbox never sees it as a consent candidate.

### Verification boundary for this section

These predicates are **SPECIFIED**, not yet run. Under MITOCHONDRIA-PREP they can be executed against the CPU adapter and mocks (the directive's §6: "test everything possible using CPU adapters"); P2's adapter-id clause and P6's disconnect clause reach their full form only in MITOCHONDRIA-EXEC on real AMD hardware, behind the §9 gate. No predicate above is claimed as passed anywhere in this document.

---

## 6. Benchmark hooks — which MITOCHONDRIA §7 experiments double as Circle Compute evidence

The strategy's discipline: overlap is established; superiority is what benchmarks prove. The Circle Compute demonstration therefore doesn't need its own benchmark programme — it needs the MITOCHONDRIA §7 experiments run **across the circle boundary** (requester and donor on different nodes, lifecycle per §2) so the same measurements serve both packages: the AMD research package (§11) and the Ix approach (working distributed accelerator access + reproducible benchmarks).

| MITOCHONDRIA §7 experiment | Circle Compute doubling | What it evidences |
|---|---|---|
| **D — Concurrent execution** (1/2/4/8/16/32 clients) | Clients are *circle requesters* on separate nodes submitting through the §2 lifecycle against one donor's AMD adapter | That capability-governed sharing scales: aggregate throughput, per-client latency, GPU utilization, VRAM, queueing — **and** the overhead the consent/lease path adds per job, measured, not asserted. This is the headline number for both AMD and Ix: governed sharing vs. raw local serving |
| **E — Distributed execution** (lightweight remote clients → AMD accelerator) | E *is* the Circle Compute demo topology (Node L → Node D) with transport overhead + recovery behaviour measured | End-to-end lifecycle latency broken into stages (deliver → consent → lease → dispatch → execute → verify → result), so the cost of governance is a line item, separable from transport and compute. Recovery behaviour covers §2.8 cutoffs under load |
| **G — Computational economics** (CPU vs AMD GPU vs existing NVIDIA vs commercial APIs vs deterministic no-inference) | Add the circle arm: same tasks executed (i) locally on the requester, (ii) via Circle Compute on the donor's AMD adapter, (iii) via a commercial API — identical acceptance criteria | The economic claim of resource sharing itself: cost/verified-result of a shared circle GPU vs. every alternative, including the honest cases where sharing loses. This is the table that makes the Tanner approach and the AMD application more than architecture talk |
| **F — Fault tolerance** (interrupted connections, expired leases, exhausted memory, failed jobs, checkpoint recovery) | F's lease-expiry and interruption cases run across the circle; add revocation mid-flight (N2's in-flight variant) | That the cutoff paths of §2.8 behave under the exact failures a shared-resource network will actually meet |
| **A — Hardware portability** (identical contracts across mobile/CPU/GPU) | The §2 lifecycle is the identical contract in every A run; only the donor adapter changes | Portability of the *sharing protocol*, not just the compute contracts — the requester cannot tell from the wire which adapter served it, except that the receipt honestly names it |
| **C — Deterministic intelligence** (conventional retrieval vs Ix-RS + Mneme evidence packets) | Partial double only: C's *workloads* can be submitted as circle batch jobs, but C's question (retrieval quality/tokens) is orthogonal to sharing | Not claimed as Circle Compute evidence beyond "real workloads ran across the circle" — saying so plainly is the discipline |

**Measurement rules inherited, not reinvented:** identical tasks and acceptance criteria across arms (§7G); adapter identity recorded in every receipt so no substitution is invisible (§2.5.3); upstream's published figures (including Ix's token-reduction claims) are never used as baselines — baselines are measured locally or the cell reads UNKNOWN. Where D/E/G produce numbers that disfavour this design, the numbers ship anyway: the research package's credibility with both AMD and Ix rests on them being real.

---

## 7. Open items and honest unknowns

1. **Namespace registration + RFC** — `lucidota` is unregistered (§1.4); upstream's process is a PR to protocol §8.3 and an RFC for protocol-level items. Whether upstream *wants* Circle Compute as an extension-seam feature or a core feature is UNKNOWN until the approach is made. The design works either way: as an extension today, and as a reference implementation if an RFC opens.
2. **Serving-call authentication on the data plane** — §2.6 binds serving calls to a live lease at the donor endpoint; the concrete credential the requester presents per call (lease id + device signature over the call) is specified at implementation time against ref-lease-queue's actual claim API. UNKNOWN until that crate's interface is read by the implementer; flagged so it is designed, not improvised.
3. **Donor metering/billing between circle members** — out of scope by upstream's own framing (trusted circle, spare capacity). The usage records (§2.6) make accounting *possible*; no settlement semantics are designed here, and none should be implied to upstream.
4. **Live interop** — every wire-compatibility statement in §1.4 is PROVEN from protocol text; an actual Rust↔upstream exchange of §2 kinds is a Phase-2 test result, not a property of this document (inherits Agent 1 audit §F.3's UNKNOWNs until the interop run happens).

*End of design. Status: SPECIFIED — design only; no code, no spend, no outreach. MITOCHONDRIA-EXEC demonstration remains gate-held per MITOCHONDRIA §9 and the Circle Compute strategy.*
