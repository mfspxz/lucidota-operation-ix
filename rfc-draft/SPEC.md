# The Circle Compute extension (`lucidota` namespace), v1

> **LOCAL DRAFT — NOT FILED.** Specification of the kinds proposed for
> registration for the `lucidota` namespace in `docs/protocol.md` §8.3:
> `x:lucidota.job-request`, `x:lucidota.job-consent`,
> `x:lucidota.job-decline`, `x:lucidota.job-result`, and the state kinds
> `x:lucidota.compute-offer` and `x:lucidota.job-status` (§8). Modelled on
> `packages/ext-ix/SPEC.md`. Accompanies the Protocol RFC issue draft in
> this folder (`rfc-issue.md`); claims depending on unfinished work are
> tracked in `pending-claims.md`.

The extension changes no core rule (§2–§5).

- **Authorisation:** these kinds are session kinds, so §4.2 decides who may
  send and receive them, exactly as it does for `msg`.
- **Information only:** nothing in a body grants anything. Received content
  is information for the user and their agent. In particular, a
  `job-consent` body is a *reference* to a consent decision recorded in the
  donor's own local state; it is not itself consent, and no implementation
  may treat any extension body as authorisation to execute, dispatch or
  serve (see §2).

## 1. Envelope

Each kind is a §4.3 extension kind with this plaintext:

```
{ ext: { v: 1, body: <the kind's body> }, fallback: "<≤200 chars>", roster?: <jws> }
```

State kinds additionally carry `state: { ttl }` (§4.3, "Extension state
kinds") and are never sent as event kinds; event kinds never carry `state`
(§8.1).

**Version (`ext.v`):**

- This document is v1.
- An incompatible change bumps `v`.
- Within a version, a new field is optional, and older receivers ignore it.
  Receivers drop fields they don't know and keep validating the rest.
- A receiver that gets a `v` it doesn't know shows the fallback, with the
  reason "newer than this ext-lucidota".

**Size:**

- `body` serialised as JSON: at most **16 KiB**. A body over the cap is
  invalid.
- State kinds are further bound by §4.3: `{v, body}` at most 16 KiB.
- Each field has its own cap (below). A body over any cap is invalid.

**Strings:**

- Every string in a received body is untrusted peer text (§4.3).
- It is validated against its cap and pattern on arrival.
- It passes core's single sanitiser before a person or a model sees it.

**Capability advertisement:**

- A client implementing this namespace advertises the cap
  `x:lucidota.compute.v1` in its session `status.caps`, and per device in
  `dinfo` where the client supports it.
- A sender sends `lucidota` kinds only to a peer that advertises the cap
  (positive evidence: the target session's live status, or the device's
  `dinfo` entry or latest status), per §4.3.
- State kinds are sent only under the §4.3 state-kind rules (cap
  `xstate.v1` on every known live session of the receiving user, to the
  session's status audience, never to a single chosen peer).
- A cap is a hint about what to send, never authorisation (§4.3).

**Identifiers and references:**

- `job_id`: a UUID minted by the requester, at most 64 characters of
  `[A-Za-z0-9_-]`. It is the deduplication key for the whole lifecycle (§2).
- `lease_id`, `grant_ref`: donor-minted opaque strings, at most 64
  characters of `[A-Za-z0-9_-]`. They are references into the donor's local
  stores; they mean nothing on any other node.
- Content references (`spec_ref`, `inputs[]`, `outputs[]`) are
  `{sha256, locator, bytes?}`: `sha256` is 64 lower-case hex characters;
  `locator` is at most 512 characters and names a location on the data
  channel the two members share (never a relay); `bytes` is a
  non-negative integer. The protocol does not define the data channel; it
  requires only that content is fetched by reference and verified against
  `sha256` before use.
- Times (`offer_exp`, `expires_at`, `lease_exp`) are ISO 8601 strings.

## 2. Consent and safety

| | Who starts it | What runs |
|---|---|---|
| Receiving any kind | (automatic) | Validate, sanitise and render. **No execution, no write, no consent decision.** |
| Consenting to a `job-request` | **the donor user** (per-job approval), or a standing scoped policy **the donor user set in advance** | Donor-side only: the donor's client records a grant + a lease + a consent receipt in its own local stores, then sends `x:lucidota.job-consent` (§5) |
| Declining | the donor's client (policy check or user refusal) | Sends `x:lucidota.job-decline` with one typed refusal code (§9) |
| Dispatching a consented job | the donor's executor | Re-validates grant + lease against local state at dispatch time; fetches inputs by reference and verifies hashes **before** anything executes; runs inside the §10 boundary |
| Fetching a result | the requester | Fetches outputs by reference, verifies each `sha256`, verifies the donor-side execution receipt against the output hashes |

- A received `job-request` is **never** executed, queued for execution, or
  consented to automatically on arrival. It is rendered for the donor user
  (or evaluated against the donor user's standing policy) like any other
  peer content.
- A `job-consent` body is **informational**. It tells the requester which
  lease the donor issued. The donor's executor never reads consent from the
  wire: at dispatch it looks up its own grant and lease stores. A forged,
  replayed or stale consent notice — one naming a `lease_id` / `grant_ref`
  the donor's stores do not hold, or whose scope does not match the job —
  fails the lookup and nothing runs.
- Consent is revocable at three independent levels, any one of which stops
  execution: the grant (donor revokes it), the lease (expiry or donor
  revocation), and transport standing itself (device revocation, §2.5;
  circle removal, §3.3). Dispatch-time re-validation is what makes the
  first two effective for jobs consented earlier.
- The model boundary: in an agent client, the model can prepare and send a
  `job-request` and can read rendered kinds as framed peer data. The model
  cannot consent on the donor side (consent is the user's act or the user's
  standing policy), cannot mint a grant or lease, and cannot make a
  `job-result` trustworthy — verification is hash- and receipt-based, not
  model judgement.
- Delivery receipts (`receipts.v1`) and relay acknowledgements prove
  delivery events only. They are never execution evidence and never appear
  in this namespace as such; execution evidence is the donor-side receipt
  referenced by `job-result.ledger_receipt` (§8).

## 3. `x:lucidota.compute-offer`: advertised capacity (state kind)

A donor session advertises capacity as an extension **state kind**:
latest value per (sender, session, kind), `state: {ttl}` with ttl 600 s
unless the sender declares otherwise within the §4.3 range (10–3600). It
is sent to the session's status audience, and only to users whose live
sessions advertise `xstate.v1` and `x:lucidota.compute.v1`.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `donor` | string | Required. The donor's userId. |
| `circle` | string | Required. The circle id this offer is made in. |
| `classes` | string[] | Required. 1–8 entries, each one of `ci`, `inference`, `embedding`, `reranking`, `batch`. |
| `backends` | string[] | Required. 1–8 entries, each at most 40 characters (`[a-z0-9][a-z0-9._-]*`), e.g. `amd-instinct-rocm`, `cpu-x86_64`. |
| `models` | object[] | Optional. At most 16 entries `{id, class}`; `id` at most 128 characters; `class` as in `classes`. |
| `ceilings` | object | Required. `{max_wall_sec, max_vram_mib, max_jobs_concurrent}`, non-negative integers. |
| `policy` | string | Required. `per-job-consent` or `standing-policy` (§2). |
| `offer_exp` | string | Required. ISO 8601 expiry of the offer itself. |

The offer is a hint about what to ask for. It grants nothing, promises
nothing, and is dropped when the session goes un-live or the ttl lapses,
per the state-kind rules. It is never an event: never logged as one, never
delivered to a model.

**Fallback:**

```
Compute offer: CI + inference capacity in this circle (extension not enabled).
```

(Composed from the body's `classes`; at most 200 characters.)

**Receiver with ext-lucidota:** keeps the latest value per (sender,
session) after strict validation; renders a bounded summary (classes,
backends, ceilings) when the user or their agent browses capacity. Nothing
runs.

**Receiver without ext-lucidota:** keeps the sanitised `fallback` only,
per the state-kind rules; never interprets `body`.

## 4. `x:lucidota.job-request`: a request for work (event kind)

Sent requester → donor session, addressed under the normal roster/circle
audience rules; §4.2 governs delivery.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `job_id` | string | Required. Requester-minted UUID (§1). |
| `circle` | string | Required. The circle both members stand in. |
| `class` | string | Required. One of `ci`, `inference`, `embedding`, `reranking`, `batch`. |
| `spec_ref` | object | Required. Content reference (§1) to the full job spec on the data channel: test command or image digest for `ci`; model + prompt-batch manifest for the serving classes. |
| `inputs` | object[] | Optional. At most 32 content references (§1). |
| `acceptance` | object | Required. `{predicate_ref, summary}`: `predicate_ref` is a content reference to the acceptance predicate; `summary` is one line, at most 200 characters. |
| `ask` | object | Required. `{wall_sec, vram_mib, backend_pref?}`: non-negative integers; `backend_pref` as in §3 `backends`. |
| `expires_at` | string | Required. ISO 8601; a request past expiry is not consented to. |

The full job spec never travels in the envelope. The requester's envelope
signature (device `spk`, core machinery) binds the request to a device in
the requester's current identity document, which is what makes device
revocation (§2.5) reach in-flight requests.

**On receipt, the receiver's extension layer does exactly one thing:**
validate and render the request for the donor-side consent path (§2). No
parsing by any layer authorises anything.

**Fallback:**

```
Compute job request <job_id> (class: <class>). Enable the lucidota extension to review.
```

**Receiver with ext-lucidota:** renders `{type:"job-request", job_id,
circle, class, spec_ref, inputs?, acceptance, ask, expires_at, consent}`
where `consent` reports the local consent state (pending / consented /
declined) from the donor's own stores. A second delivery of the same
`job_id` renders the same record — deduplication (§2) means there is only
ever one.

**Receiver without ext-lucidota:** the fallback.

## 5. `x:lucidota.job-consent`: notice of a local consent (event kind)

Sent donor → requester **after** the donor-side consent act of §2 has
recorded the grant, lease and consent receipt locally.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `job_id` | string | Required. The request's `job_id`. |
| `lease_id` | string | Required. Donor-minted lease reference (§1). |
| `grant_ref` | string | Required. Donor-minted grant reference (§1). |
| `ceilings` | object | Required. The granted `{max_wall_sec, max_vram_mib}`; never wider than the request's `ask` or the offer's `ceilings`. |
| `lease_exp` | string | Required. ISO 8601 lease expiry. |

This envelope is **informational**. It exists so the requester can follow
the lifecycle and present the lease reference on the data channel. It is
not an input to any authorisation decision on either side: the donor's
executor re-validates its own stores at dispatch (§2), and the requester
gains no capability from holding it.

**Fallback:**

```
Compute job <job_id> consented (lease <lease_id>). Enable the lucidota extension to review.
```

**Receiver with ext-lucidota:** records the notice against the job's local
lifecycle view; renders it as a status line. Nothing runs.

**Receiver without ext-lucidota:** the fallback.

## 6. `x:lucidota.job-decline`: a typed refusal (event kind)

Sent donor → requester when the donor does not consent, cannot run the
job, or stops it before dispatch.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `job_id` | string | Required. |
| `refusal` | string | Required. Exactly one code from the refusal table (§9). |
| `detail` | string | Optional. One line, at most 200 characters. Peer text; sanitised on receipt. |

Declines are explicit, never silent drops, so a requester can distinguish
*no consent* from *no capacity* from *no such class*.

**Fallback:**

```
Compute job <job_id> declined: <refusal>. Enable the lucidota extension to review.
```

**Receiver with ext-lucidota:** renders the refusal and closes the job's
local lifecycle as declined with that code.

**Receiver without ext-lucidota:** the fallback.

## 7. `x:lucidota.job-status`: progress (state kind)

Published by the donor while a consented job is queued or running:
latest value per (sender, session, kind), `state: {ttl}` (sender-declared
within 10–3600; 300 s is the reference value). Audience and gating as §3.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `job_id` | string | Required. |
| `state` | string | Required. One of `queued`, `running`, `verifying`, `done`, `refused`, `failed`. |
| `progress` | integer | Optional. 0–100, coarse. |
| `refusal` | string | Optional. Required when `state` is `refused`: one code from §9. |
| `at` | integer | Optional. Last-change time, ms since epoch. |

A terminal `refused` status and a `job-decline` carry the same code
vocabulary; an implementation sends the decline as the event record and
may mirror the terminal state here.

**Fallback:**

```
Compute job <job_id> status: <state>. Enable the lucidota extension to follow.
```

**Receiver with ext-lucidota:** keeps the latest value; renders a bounded
summary. A state kind is never delivered to a model (§4.3).

**Receiver without ext-lucidota:** the sanitised `fallback` only, in a
state-aware client's bounded listing; nothing interprets `body`.

## 8. `x:lucidota.job-result`: the outcome (event kind)

Sent donor → requester on completion (or final failure) of a consented
job.

**Body (v1):**

| field | type | rule |
|---|---|---|
| `job_id` | string | Required. |
| `lease_id` | string | Required. The lease the job ran under. |
| `outputs` | object[] | Optional. At most 32 content references (§1) on the data channel. |
| `acceptance_verdict` | string | Required. `pass` or `fail`, as evaluated donor-side against the request's acceptance predicate by a verifier that is not the executing component. |
| `ledger_receipt` | string | Required. Id of the donor-side execution receipt: job id, lease id, grant reference, spec hash, input hashes, output hashes, backend adapter id, wall time, resource use, verdict — recorded in the donor's local receipt store. |
| `usage` | object | Required. `{wall_sec, vram_peak_mib, tokens}`: non-negative integers (`tokens` 0 for non-inference classes). |

Result *data* moves on the data channel only. The requester verifies each
output's `sha256` on fetch and verifies the receipt against the output
hashes and the lease before treating the job as done; the donor's say-so
alone is not verification.

For the **serving classes** (`inference`, `embedding`, `reranking`), the
same lifecycle runs per *serving lease*: consent issues a lease for a
bounded window (model, request ceiling, expiry); individual calls inside
the window ride the data channel, each accounted against the lease; the
envelope plane carries only the lease lifecycle. A call presented outside
a live lease is refused donor-side (`lease_expired` / `consent_required`).

**Fallback:**

```
Compute job <job_id> finished: <verdict>. Receipt <ledger_receipt>.
```

**Receiver with ext-lucidota:** renders the result, fetches and verifies
outputs (§2), and closes the lifecycle. Verification failure is surfaced
as failure, never as a pass.

**Receiver without ext-lucidota:** the fallback.

## 9. Refusal codes

Returned in `x:lucidota.job-decline.refusal`, or as the `refusal` of a
terminal `x:lucidota.job-status`. The vocabulary is closed for v1: a
receiver that meets an unknown code renders it verbatim as an opaque
refusal string (peer text, sanitised) and treats the job as declined.

| code | meaning | raised when |
|---|---|---|
| `consent_required` | No live grant covers this request | No per-job approval, and outside any standing policy |
| `consent_revoked` | Grant revoked after consent | Dispatch-time grant check fails, or revocation lands mid-flight |
| `lease_expired` | Lease not live at dispatch or at a serving call | Expiry, or donor revocation of the lease |
| `device_revoked` | Requester device no longer in its identity document | §2.5 check against the current document fails |
| `circle_membership_required` | Requester does not stand in the named circle | §4.2 standing check fails donor-side |
| `job_class_not_offered` | Class or backend not in the donor's current offer | The ask exceeds the §3 advertisement |
| `resource_ceiling_exceeded` | Ask, or runtime use, exceeds lease ceilings | Admission check, or accounting enforcement during the run |
| `secret_access_denied` | Job spec requires donor secrets | Consent-time spec inspection |
| `network_egress_denied` | Job attempted non-allowlisted egress | Sandbox network enforcement (also a donor-side security event) |
| `filesystem_scope_denied` | Job attempted access outside its two mounts | Sandbox filesystem enforcement (security event) |
| `input_hash_mismatch` | A fetched input ≠ the request's declared hash | Pre-execution verification |
| `backend_unavailable` | Named adapter not live on the donor | Dispatch (e.g. accelerator removed) |

## 10. Execution boundary (normative for implementations that execute)

Consent makes a job *eligible*; this section is the boundary it runs
inside. An implementation that executes jobs and does not enforce this
section is non-conforming.

- **Isolation unit:** a single-job container or VM, created at dispatch
  and destroyed at lease end.
- **Filesystem:** exactly two mounts — the job's inputs, read-only and
  hash-verified; and an ephemeral scratch/output volume, initially empty,
  whose contents leave only as hash-manifested outputs. The donor's home,
  `P2P_HOME`, key material, consent/lease stores, other jobs' volumes and
  receipt-signing material are not mounted, visible or addressable.
- **Secrets:** none. No donor credential, token, key or environment
  variable is injected; the job environment is constructed allowlist-only.
  A spec declaring a need for a donor secret is refused at consent time
  (`secret_access_denied`), not run and watched.
- **Network:** default-deny egress. Reachable: the data-channel endpoints
  named in the spec, and endpoints on an explicit per-class allowlist in
  the donor user's policy. Never reachable: the donor's relay connections
  as a proxy, the donor's LAN, or the donor's consent/executor control
  interfaces.
- **Other jobs:** no shared volumes or state; lease memory ceilings are
  enforced by accounting, and breaching one kills the job
  (`resource_ceiling_exceeded`), never a neighbour.
- **Identity:** the job runs as an unprivileged per-job identity holding
  no signing key of any kind. It cannot mint envelopes, caps, grants or
  receipts. Its outputs are unsigned data until the donor-side verifier
  receipts them.
- **Time:** the lease is the job's lifetime. Expiry or revocation
  terminates the sandbox; outputs existing at termination are sealed as
  *unverified* and are never returned as results.

## 11. Conformance requirements

An implementation claims conformance with this SPEC only if all of the
following hold. (Requirements on *executing* implementations are marked
†; the rest bind every implementation of the namespace, including
render-only ones.)

1. It changes no rule in §2–§5, defines a fallback of at most 200
   characters for every kind, and sends each kind only as its declared
   form (state kinds carry `state`, event kinds never do).
2. It advertises `x:lucidota.compute.v1` when it implements the
   namespace, and sends `lucidota` kinds only to peers advertising that
   cap (state kinds additionally under the `xstate.v1` audience rules).
3. Its `receive()` validates strictly — one bad field (type, pattern or
   cap) makes the whole body invalid; it is then rendered as the fallback
   only — sanitises all peer text through core's sanitiser, frames it as
   data from a named peer, and **never acts** on received content.
4. † Consent is decided only from local state: the donor user's per-job
   approval, or a standing scoped policy the donor user set. No extension
   body, cap, relay artefact or delivery receipt is an input to the
   consent decision or to dispatch.
5. † At dispatch, the executor re-validates the grant and the lease
   against local stores: scope (job, requester user + device, class,
   ceilings), liveness, and the requester device's current standing in
   its identity document and in the named circle. Any failure is a typed
   refusal (§9) and zero execution.
6. † A forged, replayed or stale `job-consent` — unknown `lease_id` /
   `grant_ref`, or scope mismatch — fails closed: no execution, and the
   attempt is recorded as a local security event.
7. † Deduplication on `job_id`: at most one consent record, one lease,
   one execution and one result per `job_id`, however many times the
   request envelope is delivered.
8. † Inputs are fetched by reference and hash-verified before anything
   executes; a mismatch is `input_hash_mismatch` and zero execution.
9. † Execution happens only inside the §10 boundary, under the lease's
   ceilings and lifetime, dispatched through the donor's own
   grant-confined execution path. There is no path from envelope receipt
   to a compute backend that skips the consent and lease checks.
10. † Declines and terminal refusals are explicit and typed (§9), never
    silent drops, for any request from a peer in standing.
11. † The execution receipt (§8) is issued by a verifier that is not the
    executing component, names the backend adapter that actually ran the
    job (adapter substitutions are recorded, never blurred), and is
    checkable by the requester against the output hashes.
12. † Per-sender request handling is rate-bounded, so a peer in standing
    can consume declines but not unbounded donor attention; the bound is
    an implementation parameter, stated in the implementation's docs.
13. Bulk data — job inputs, outputs, inference traffic — never travels in
    envelopes and never transits relays.
14. Revocation at any of the three levels of §2 (grant, lease, transport
    standing) stops execution, including for jobs consented earlier; an
    in-flight job whose standing is revoked is halted and its outputs are
    never receipted as results.

## 12. Registration entry (for `docs/protocol.md` §8.3)

| ns | kinds | proof kinds | spec |
|---|---|---|---|
| `lucidota` | `x:lucidota.job-request`, `x:lucidota.job-consent`, `x:lucidota.job-decline`, `x:lucidota.job-result`; state kinds `x:lucidota.compute-offer`, `x:lucidota.job-status` (cap `x:lucidota.compute.v1`) | — | `packages/ext-lucidota/SPEC.md` (v1) |
