# RFC: Circle Compute — the `lucidota` extension namespace (`x:lucidota.compute.v1`)

> **LOCAL DRAFT — NOT FILED.** This is the body of a Protocol RFC issue, filled
> to `.github/ISSUE_TEMPLATE/protocol_rfc.yml`, prepared for later submission
> to ix-infrastructure/Peer2Peer. Nothing has been posted anywhere. Filing is
> gated on the conditions in this folder's `README.md`; every claim in this
> draft that depends on unfinished work is tracked in `pending-claims.md`.

---

## Summary

This RFC proposes registering one extension namespace, `lucidota`, for the
roadmap's Circle Compute item: members of a circle advertising spare compute
capacity to each other and exchanging job offers, requests, consent notices,
status and results as extension envelope kinds (`x:lucidota.*`, cap
`x:lucidota.compute.v1`). The extension carries **information only**, exactly
as §8 requires: a job request authorises nothing, a consent notice is a
reference to a decision the donor's own client made locally, and execution —
where a member's client supports it at all — is decided and enforced entirely
on the donor's side, against the donor's own local state, failing closed.
Clients without the extension see only the plain-text fallbacks; relays and
core change not at all.

## Motivation

`docs/roadmap.md` §"Circle compute" names the feature and its constraints —
shared CI runners and local model inference within a circle, explicit per-job
consent, isolation (containers or VMs), no access to the donor's secrets,
opt-in per circle and per member, never through relays as a general proxy —
but there is no RFC, no spec, and no wire shape for any of it. Today a circle
that wants to share compute has to coordinate out of band (chat, e-mail,
shared CI accounts), which loses every property the protocol otherwise
provides: requests are not bound to a device identity, consent leaves no
checkable record, results carry no verifiable provenance, and there is no
typed way to decline.

Who needs it: circle members with asymmetric hardware (one member's GPU or
spare CI capacity serving the circle's agents), which is the roadmap's own
stated case. The extension seam is the right vehicle because everything the
wire needs to carry — offers, requests, notices, status, result references —
is information. The one thing the wire must never carry is authorisation, and
§8 already forbids an extension from granting it; this design is built around
that rule rather than despite it (see Security analysis).

## Proposed spec text

*The normative text below is written as it would appear in `docs/protocol.md`
§8.3 plus the namespace's own SPEC.md (the full SPEC accompanies this RFC as
`SPEC.md` in the filing package). Provenance note: upstream specifies Circle
Compute only as the roadmap prose quoted in Motivation. Every wire element
below is new text proposed by this RFC.*

### Registration entry for §8.3 (Registered)

| ns | kinds | proof kinds | spec |
|---|---|---|---|
| `lucidota` | `x:lucidota.job-request`, `x:lucidota.job-consent`, `x:lucidota.job-decline`, `x:lucidota.job-result`; state kinds `x:lucidota.compute-offer`, `x:lucidota.job-status` (cap `x:lucidota.compute.v1`) | — | `packages/ext-lucidota/SPEC.md` (v1) |

### §8.4 (new) — The `lucidota` namespace: Circle Compute

The `lucidota` extension lets a session advertise compute capacity to its
circle and lets circle members exchange job requests, consent notices,
declines, status and result references. It changes no rule in §2–§5.

- **Authorisation.** These kinds are session kinds, so §4.2 decides who may
  send and receive them, exactly as it does for `msg`. Nothing in any body
  grants anything. In particular: receiving a `job-request` never obliges or
  permits the receiver to run anything, and a `job-consent` body is a
  *reference* to a consent decision recorded in the **donor's own local
  state** — it is not itself consent, and a receiver or executor MUST NOT
  treat the presence, absence or contents of any extension body as
  authorisation to execute, dispatch or serve.
- **Capability.** A client that implements this namespace advertises the cap
  `x:lucidota.compute.v1` in its session `status.caps` (and per device in
  `dinfo`). A sender MUST send `lucidota` kinds only to a peer whose live
  status or `dinfo` advertises that cap, per the §4.3 rule for kinds defined
  after 3.0.
- **Consent is local.** Consent to run a job is an act of the donor's own
  client, taken under the donor user's policy (per-job approval, or a
  standing scoped policy the user set), and recorded locally by the donor
  (grant + lease + receipt, in the donor implementation's own stores). The
  wire carries only the resulting identifiers. An implementation that
  executes jobs MUST re-validate its local consent and lease state at
  dispatch time; a consent notice that is forged, replayed, stale or unknown
  to the donor's local state fails that lookup and nothing runs.
- **No bulk data.** Bodies carry job *descriptions, content hashes and
  references* only. Job inputs, outputs and inference traffic never travel in
  envelopes and never transit relays; they move between the two members by a
  data channel outside this protocol, content-addressed and hash-verified by
  the receiver. A body is at most 16 KiB serialised as JSON.
- **Duplicates.** A re-delivered `job-request` (the normal multi-relay
  fan-out case) carries the same `job_id`. A donor MUST deduplicate on
  `job_id`: at most one consent record, one lease, one execution and one
  result per `job_id`.
- **Declines are explicit.** A donor that does not consent, cannot run the
  job, or stops it, answers with `x:lucidota.job-decline` (or a terminal
  `x:lucidota.job-status`) carrying one typed refusal code from the SPEC's
  refusal table. Silent drops are not a conforming response to a request
  from a peer in standing.
- **Kinds.**
  - `x:lucidota.compute-offer` — **state kind** (`state: {ttl}`, default
    600 s), sent to the session's status audience like `x:ix.footprint`:
    the donor's offered job classes, backends, models, ceilings and consent
    policy. An offer is a hint about what to ask for; it grants and promises
    nothing, and expires with the session's liveness.
  - `x:lucidota.job-request` — event kind, requester → donor session:
    `job_id`, circle, job class, the job spec and inputs by hash +
    reference, an acceptance-predicate reference, the requested resource
    ceilings, and an expiry.
  - `x:lucidota.job-consent` — event kind, donor → requester: `job_id`,
    `lease_id`, `grant_ref`, the granted ceilings and the lease expiry.
    Informational only (see Authorisation).
  - `x:lucidota.job-decline` — event kind, donor → requester: `job_id`, one
    typed `refusal` code, optional short `detail`.
  - `x:lucidota.job-status` — **state kind**: `job_id` and one of `queued`,
    `running`, `verifying`, `done`, `refused`, `failed`, with coarse
    progress. Latest value only, never an event.
  - `x:lucidota.job-result` — event kind, donor → requester: `job_id`,
    `lease_id`, outputs by hash + reference, the acceptance verdict, the id
    of the donor-side execution receipt, and usage figures.
- **Fallbacks.** Every kind defines a plain-text fallback of at most 200
  characters (full set in the SPEC). A receiver without the extension shows
  the sanitised fallback and never interprets `body`, per §4.3.
- **Peer text.** Every string in every body is untrusted peer text under
  §4.3: validated against its cap and pattern on arrival, passed through
  core's single sanitiser before a person or a model sees it, and framed as
  data from a named peer, never as instructions. An implementation's
  `receive()` validates and renders; it MUST NOT act on received content —
  in particular it MUST NOT start, stop or alter any computation because a
  body arrived.

## Compatibility and rollout

- **Older clients without the extension** behave exactly as §4.3 and the
  protocol 3.1 forward-compatibility rules already specify: `lucidota`
  envelopes are verified like any other, opened, never parsed or authorised
  for anything, recorded in the replay window, and surfaced only as the
  sanitised fallback (for senders in standing). No client is required to
  upgrade; nothing breaks.
- **Older clients with strict plaintext parsing** never receive these kinds
  at all: sending is cap-gated on `x:lucidota.compute.v1` (positive evidence
  from the target session's live status or the device's `dinfo`), the same
  two-step pattern §4.3 already uses for `caps` and `agents`. State kinds
  additionally require `xstate.v1` on every live session of the receiving
  user, per the state-kind rules.
- **Relays** are unchanged: they store and forward sealed envelopes and see
  no new fields, frames or behaviour. A relay cannot distinguish a
  `job-result` from any other envelope it carries.
- **Version bumps:** none. This is an additive extension under §8.1; no rule
  in §2–§5 changes, no existing kind gains or loses a field.
- **Test vectors:** the kinds' payload schemas are deterministic JSON with
  per-field caps, so the namespace's conformance vectors (valid bodies,
  cap-violating bodies, unknown-field tolerance, fallback rendering) can be
  expressed as data files in the same style as the existing vector sets.
  Vectors ship with the spec PR, generated from the reference implementation
  and never regenerated to make a test pass. [PENDING — see
  `pending-claims.md` PC-9]
- **Rollout:** (1) this RFC; (2) on acceptance, a spec PR adding the §8.3
  row and §8.4 text plus the SPEC and vectors; (3) implementations enable
  the namespace opt-in, like every extension. Because sending is cap-gated,
  step 3 is safe at any adoption level, including zero.

## Security and privacy analysis

**The central property.** The extension never authorises. Consent is a local
act of the donor's client under the donor user's own policy; the donor's
executor re-checks its *own* grant and lease stores at dispatch. Wire
artefacts — requests, consent notices, caps, receipts from the relay layer —
are inputs to nothing. This is §8's "information, never authorisation" rule
applied to the one feature where confusing the two would be dangerous.

**Attacker: a peer in standing (circle member or friend).** They can send
`job-request`s. Bounded by: §4.2 delivery standing (necessary, not
sufficient); body and field caps (16 KiB body; every field capped in the
SPEC); deduplication on `job_id`; and the donor-side consent gate — no
local consent record, no execution, and the refusal is typed
(`consent_required`). A peer who floods requests gets declines, not compute;
per-sender rate behaviour is an implementation requirement in the SPEC's
conformance list. A peer can also *forge* a `job-consent` naming a lease the
donor never issued: it fails the donor's local lookup, nothing runs, and the
attempt is a security event on the donor side (acceptance predicate N4 in
the design record). A *replayed* consent or request is likewise inert:
replay protection (§4.4) covers the envelope, and the donor's lease state
covers the semantics — a consumed lease cannot be re-claimed.

**Attacker: a stranger (no standing).** Their envelopes are not surfaced as
actionable anywhere: §4.2 governs delivery, and under the unknown-kind rules
a stranger's envelope is recorded in the replay window and nothing more.
The donor's consent machinery never sees a stranger's request as a
candidate.

**Attacker: a relay.** Learns nothing new. Envelopes are sealed as usual; a
relay sees the same outer metadata it sees for any session kind (sender,
recipient device, size, timing). Job *contents* — specs, inputs, outputs,
prompts, token streams — never enter an envelope, so there is nothing extra
to harvest. The one new metadata signal is at the *peer* layer, not the
relay layer: a compute offer tells its session audience that the donor has
certain capacity (classes, backends, model ids, ceilings). That audience is
the §4.2 status audience the donor already shares its status with, the offer
is opt-in per member and per circle, and it expires with the session.

**Attacker: a network observer.** No change: sealed envelopes, unchanged
relay protocol, no new plaintext anywhere. The data channel used for inputs,
outputs and inference traffic is outside this protocol and is the two
members' own choice; the SPEC requires it to be content-addressed and
hash-verified, and this RFC claims nothing about its confidentiality beyond
what the members choose there.

**Attacker: a malicious job (the "malicious repo" case, one step on).** A
consented job is still foreign code on the donor's machine, so consent is
necessary but not sufficient — the SPEC's conformance requirements make the
isolation boundary normative for any implementation that executes: a
single-job container or VM; exactly two mounts (hash-verified read-only
inputs, an ephemeral output volume); **no donor secrets in the job
environment** (a spec that declares a need for a donor secret is refused at
consent time, `secret_access_denied`); default-deny network egress with a
per-class allowlist; per-job unprivileged identity holding no keys; lease
ceilings enforced by accounting, where breaching a ceiling kills the job,
never a neighbour. Every enforcement denial surfaces as a typed refusal code
(`network_egress_denied`, `filesystem_scope_denied`,
`resource_ceiling_exceeded`) and a local security event — never a silent
semantic change.

**Attacker: a prompt-injected model.** Received bodies are peer text under
§4.3: sanitised, capped, framed as data from a named peer. `receive()`
validates and renders and never acts, so no body can cause a model-driven
client to run, consent to, or pay for anything. Consent in the reference
design is an operator act (per-job approval) or a standing policy the
*user* set in advance; a model session can prepare a request but cannot mint
the donor-side grant or lease, and on the requester side a `job-result` is
data to verify (hashes + receipt), not an instruction to trust.

**Revocation and cutoff.** Consent is revocable at three independent
levels, any one of which stops execution: the donor's grant, the donor's
lease (expiry or revocation), and transport standing itself (device
revocation under §2.5, circle removal under §3.3). The SPEC requires the
dispatch-time re-check that makes the first two effective, including for
jobs consented earlier.

**Fail-closed summary.** Unknown or malformed body → fallback only.
Consent lookup fails → no execution. Lease not live → refusal. Input hash
mismatch → refusal before anything executes (`input_hash_mismatch`).
Device no longer in its identity document → `device_revoked`. Every failure
mode in the design terminates in a typed refusal or a dropped envelope,
never in a best-effort run.

**What this does not claim.** No confidentiality for job contents beyond
the envelope layer described above; no fairness or billing semantics
between circle members (usage figures are reported in `job-result` so
members *can* account, but settlement is out of scope); no protection
against a donor user who deliberately consents to a hostile job outside the
isolation boundary — the boundary is the conformance requirement, and an
implementation that executes without it is non-conforming.

## Alternatives considered

1. **Core protocol kinds** (a `compute` kind in §4.3 proper). Rejected: it
   would change rules every implementation must match, for a feature that
   is opt-in per circle and per member and that a minority of clients will
   execute. The extension seam exists for exactly this shape, and the
   roadmap's constraints (consent local, relays not a proxy) fit it without
   touching §2–§5.
2. **Relays as the job transport / a general proxy.** Rejected outright: the
   roadmap forbids it, envelope size limits forbid it in practice, and it
   would hand relays a metadata and liability position the protocol
   deliberately denies them.
3. **Out-of-band coordination + direct APIs** (members exchange HTTPS
   endpoints in chat and call each other). This is the status quo the
   Motivation describes. It works mechanically but binds nothing to device
   identity, leaves consent and results unrecorded in any verifiable form,
   and re-implements badly what envelopes already do (signing, replay
   protection, standing). The design here deliberately keeps bulk traffic
   on such a data channel — but puts the *lifecycle* on the wire, where it
   inherits the protocol's properties.
4. **A trust-provider proof kind instead of envelope kinds** (§8.2).
   Rejected: badges attest facts about an identity; they cannot carry a
   job lifecycle (offer → request → consent → status → result), and a badge
   that looked like compute permission would violate §8.2's "never grant
   authorisation" in spirit.
5. **Consent recorded on the wire as a signed object both sides honour.**
   Rejected, and this is the load-bearing alternative: a portable signed
   consent token would make the wire the authority, so a stolen or replayed
   token could start work on a donor whose local state says no. Keeping
   consent as local state with wire *references* is what makes forged and
   replayed notices inert. The cost — consent is not portable between a
   donor's own implementations — is accepted.
6. **Do nothing.** The roadmap item stays five lines of prose and every
   implementation invents its own incompatible shape, or shares compute
   through channels with none of the protocol's guarantees.

## Checklist

- [x] Extensions only add information or badges, never authorisation (§8)
- [x] I'm willing to help implement or review the reference implementation

---

*Filing notes (not part of the issue body): the reference implementation
status at filing time, and the evidence behind the security predicates
cited above (N1/N2/N4/N5/N7 and the P2 shape, currently passing against a
labelled CPU stub adapter in the proposer's governor-side core), are tracked
in `pending-claims.md`. No benchmark, performance or superiority claim is
made anywhere in this RFC.*
