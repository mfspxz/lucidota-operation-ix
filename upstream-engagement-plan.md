# UPSTREAM ENGAGEMENT PLAN — Ix Infrastructure / Peer2Peer

**Status: RESEARCH + DRAFT ONLY. Nothing in this document has been sent, posted, or filed anywhere. First contact happens only with the operator's approved text, on the channel the operator chooses.**

Prepared 2026-11-27 (CST) under the Circle Compute strategy (`~/workspace/operation-ix/CIRCLE-COMPUTE-STRATEGY.md`) and the IX Infrastructure research report (`~/workspace/research-ix-infra/REPORT.md`).

Verdict key: **PROVEN** = primary-source evidence in hand (file or public API, cited) · **DISPROVEN** = evidence contradicts · **UNKNOWN** = not established by what was examined.

Sources: local clones `~/workspace/operation-ix/peer2peer-upstream/` (fork of ix-infrastructure/Peer2Peer @ cddb2472…) and `~/workspace/operation-ix/ix-upstream/` (fork of ix-infrastructure/Ix @ 80c278e1…), read statically; GitHub REST API reads 2026-11-27.

---

## 1. Contribution surface audit

### 1.1 Peer2Peer — the contribution contract is unusually well documented (PROVEN)

| Surface | Finding | Evidence |
|---|---|---|
| CONTRIBUTING | Full guide: dev setup (Node 22, per-package `npm ci`, strict build order core → relay → codex-bridge → p2p → ext-ix), per-package gates (`typecheck && lint && test && build`), plus repo-wide gates: layer boundaries, committed-bundle check, redaction byte-copy check, relay resilience/fuzz, cross-version matrix, cross-implementation vectors | `peer2peer-upstream/CONTRIBUTING.md` |
| PR process | Issue first for anything bigger than a small fix; protocol changes need an **accepted RFC before code**; branch prefixes `feat/ fix/ docs/ chore/`; one concern per PR; tests written with the change (a security fix ships with a test for the attack); docs updated in the same PR; PR template required | `CONTRIBUTING.md` §"Pull request process" |
| Review bar | ≥1 maintainer approval; changes to `packages/core`, relay auth/storage, hold rules, or the protocol need a **second review from a security reviewer**; a PR with an open critical/high finding does not merge; maintainer squash-merges | `CONTRIBUTING.md`; `GOVERNANCE.md` §"How decisions are made" |
| CI reality | Full CI gate is **manual-dispatch by a maintainer** (runs untrusted PR code, so a maintainer reads the change first); two workflows run automatically on every PR: the DCO check and the ~1-minute cross-version compat matrix. First-time fork contributors need a maintainer to approve the CI run | `CONTRIBUTING.md` §CI |
| CLA | **None. DISPROVEN that a CLA exists** — the project uses the **Developer Certificate of Origin v1.1**: `git commit -s` on every commit, sign-off name/email must match the author, DCO check fails the PR otherwise. Contributions licensed Apache-2.0; contributor keeps copyright | `CONTRIBUTING.md` §"Developer Certificate of Origin (DCO)" |
| Code of conduct | Contributor Covenant, applies "everywhere" | `CODE_OF_CONDUCT.md` (head read); `CONTRIBUTING.md` line 8 |
| Security reporting | Private only: GitHub Security Advisories or the address in SECURITY.md; ack target 3 business days, first assessment 10; fixes published as advisories, CVEs requested; no bounty yet, public credit given | `SECURITY.md` |
| Governance | Public document: roles (users/contributors → committers → maintainers → security reviewers → lead maintainer), lazy consensus, lead breaks ties. Maintainers: **Tanner Kocher** (lead; core, protocol, releases; security reviewer) and **Ian Hock** (p2p CLI, Claude Code mod, Codex bridge, relay). CODEOWNERS matches. Becoming a maintainer = nomination after sustained quality contributions, 7-day lazy consensus | `GOVERNANCE.md` |
| Trademark | "Peer2Peer" is an Ix Infrastructure trademark; forks/relays welcome under any non-confusing name; saying a fork is "compatible with Peer2Peer" is explicitly fine and encouraged | `GOVERNANCE.md` §"Trademark and name" |

### 1.2 The RFC process (PROVEN mechanics; external track record UNKNOWN)

- **What needs an RFC:** anything a second, independent implementation would have to match — new/changed envelope kinds, fields, signed-object types, size limits, validation rules; relay behaviour clients rely on; identity/device/circle/roster/rotation semantics; **a new extension namespace (§8.1) or trust-provider proof kind (§8.2)**. Clarifications and "readings chosen while implementing" can go straight to a PR. (`GOVERNANCE.md` §"What needs an RFC")
- **How to propose:** open a **Protocol RFC issue** from `.github/ISSUE_TEMPLATE/protocol_rfc.yml` — required fields: summary, motivation, proposed spec text (written as it would appear in `docs/protocol.md`), compatibility and rollout, security analysis, alternatives. (`protocol_rfc.yml`, read in the clone)
- **Discussion:** ≥14 days open comment for normative changes; security reviewers must comment. Decision by maintainer lazy consensus, lead decides if needed; decision + reasons recorded on the issue. Then a spec PR lands the text in `docs/protocol.md` with a review-log entry and updated test vectors; implementation follows, cap-gated in two steps so older peers keep working. (`GOVERNANCE.md` §"The RFC process")
- **Numbering:** accepted RFCs live as numbered files in `docs/rfcs/` — exactly one exists: `docs/rfcs/0001-metadata-privacy-and-tor.md`. RFC 0001 header: "Accepted (2026-10-23; all eight decisions in §12.1 taken as recommended). Nothing here is implemented yet: each phase in §13 lands its own spec text in protocol.md." (file read)
- **Flag:** RFC 0001's acceptance date (2026-10-23) **predates the public repo's creation (2026-11-03, GitHub API)** — the one accepted RFC on file appears to have been decided before the repo went public. There is **no completed example of an external party's RFC** being proposed, discussed, and accepted in public. Verdict on how an outside RFC actually fares: **UNKNOWN**.
- **Live RFC queue (GitHub API, 2026-11-27):** 7 issues carry the `rfc` label in the recent sample — own-session origin fields, circle version floors, Tailcat transport, fork detection, metadata privacy, core UI support, unique usernames. Comment counts: 0–1 each. RFC discussion so far is **thin** — proposals are landing faster than public discussion is happening. (api.github.com/repos/ix-infrastructure/Peer2Peer/issues?labels=rfc)

### 1.3 Issue / PR norms and maintainer responsiveness signals (public data)

GitHub API, 2026-11-27 (`/repos/ix-infrastructure/Peer2Peer`, `/pulls?state=all`, `/issues?state=all`, `/contributors`):

- Repo created 2026-11-03; last push 2026-11-24; 39 open issues (API count); 7 stars; 2 forks. `has_discussions: true`.
- **55 PRs total: 49 merged, 6 open.** Authorship: TannerTorrey3 51, KageBinary 2, **Sarbajit-Sengupta 2 (external)**.
- Median create→merge latency across merged PRs: **~1.9 hours** (max ~172 h). Caveat: 51 of 55 PRs are the lead maintainer's own, so this measures a two-person team's internal cadence, **not** external-contributor turnaround. Verdict: internal responsiveness PROVEN fast; external responsiveness UNKNOWN.
- **The only external PRs on record (Sarbajit-Sengupta, both still open, unmerged at read time):** "Link failing doctor checks to relevant documentation" and "Add offline CLI and protocol version diagnostics" — docs/diagnostics scope. So: an outside contributor has shown up and been allowed to open PRs (PROVEN), but **no external PR has merged yet** (PROVEN as of this read). The path in is unproven, not closed.
- Issues are largely the maintainers' own work queue: recent titles are follow-ups from numbered internal reviews ("Keychain guard: low follow-ups from the #103 review", etc.), filed by TannerTorrey3; labels skew `security` (14), `roadmap` (11), `help wanted` (8), `documentation` (7), `rfc` (6), `good first issue` (6). Comment counts on issues are low (0–1 in the sample). `good first issue` and `help wanted` labels exist and are used — the repo is actively signalling where outside help is wanted (PROVEN).
- Contributors endpoint lists exactly two: TannerTorrey3 (49 commits), KageBinary (1) — matches the research report's two-person-build finding.

### 1.4 Extension namespaces — the lowest-friction protocol surface (PROVEN)

- Extensions are the protocol's sanctioned seam: envelope kinds `x:<ns>.<type>`, each with a **required plain-text fallback**, plus trust-provider badges. Hard rule, repeated in every doc: **an extension can add information or a badge, never authorisation** — who may reach whom is decided only by keys, friendships, circles and rosters, on the user's own device. Core never imports an extension (enforced by `scripts/check-boundaries.mjs`). (`docs/extensions.md`; `GOVERNANCE.md` §"Extension namespaces"; `docs/protocol.md` §8)
- Registration: namespaces are registered in `docs/protocol.md` §8.3 **by PR**, first come first served, with a SPEC.md for the kinds and a fallback per kind. `docs/extensions.md` adds: "To get a namespace, open a Protocol RFC." The two texts differ on whether the RFC issue precedes the registration PR — GOVERNANCE lists "a new extension namespace" under what needs an RFC, so the safe reading is: **RFC issue first, registration PR after acceptance** (interpretation, marked as such).
- The `ix` namespace is the one registered example, with `packages/ext-ix/SPEC.md` as the worked template (notes, subgraph refs, impact reports, footprints).
- **Why this matters for Circle Compute:** job offers, job status, and results are *information* and can ride `x:<ns>.*` kinds with plain-text fallbacks. Consent and authorisation — the part Circle Compute actually turns on — cannot be granted by an extension, and under our architecture doesn't need to be: consent is a local decision enforced by the receiving side's own governor/capability state (see §2, candidate C). That maps cleanly onto their rule instead of fighting it.

### 1.5 The Ix repo (secondary surface)

- `ix-upstream/CONTRIBUTING.md`: branch from `main`, PR template, the one required check is a CI gate ("CI Passed"); setup needs Node 22+ and Docker (backend). No DCO or CLA requirement found in the document (grep for CLA/sign-off/DCO returned no such provision) — verdict: CLA **UNKNOWN/not found** for Ix; Peer2Peer's DCO regime does not automatically carry over.
- Ix takes real outside contributions (~19 contributors per the research report) — the flagship is the more travelled contribution path, but it is not where the Circle Compute play lives.

---

## 2. Candidate contributions — ranked by (value to upstream × our readiness)

"Value to upstream" is judged **only from their own documents**: `docs/roadmap.md`, `GOVERNANCE.md`, `CONTRIBUTING.md`, issue labels. "Our readiness" cites OPERATION IX phase reports as they stand today — audits complete, implementations in progress, nothing overstated.

### Candidate A — Rust Peer2Peer implementation, proven against upstream's own vectors (interop evidence contribution)

- **Serves their roadmap/governance how:** GOVERNANCE's premise is that "any conforming client or relay must be able to interoperate" and the protocol "has to outlive any one company" — yet exactly one implementation exists, written by the two maintainers. A second, independent implementation is the strongest possible test of that premise, and their CONTRIBUTING already maintains **cross-implementation vectors** as a named gate: `packages/core/src/__tests__/go-vectors.test.ts` (a Go reference implementation's valid/invalid JWS sets) and `packages/core/src/v3/__tests__/vectors.test.ts`, with the rule "Never regenerate them to make a test pass. A vector change is a protocol change." A Rust implementation passing those vectors slots into a gate they already run.
- **What exists on our side today:** full static protocol audit with exact wire formats — identity derivation, device certs, envelope key schedule/AAD/KDF strings, JWS profile, relay-auth format — with file:line evidence (`agent1-protocol-audit.md`); transport/relay audit incl. the schema-level port plan (`agent2-transport-audit.md`); the deterministic vector sets located and indexed (`~/workspace/operation-ix/compat/README.md`). Wire-compat claims are PROVEN at source level, explicitly **not** yet at execution level.
- **What remains before submittable:** the Rust crates (`p2p-crypto`, `p2p-wire`, `p2p-identity`, `p2p-envelope`) implemented and passing the in-tree vectors locally; a live interop run (Rust client ↔ upstream TS relay and vice versa); then packaged the way upstream can consume it — most plausibly a PR adding Rust to the cross-implementation vector gate, or a linked conformance repo, scoped with a maintainer first via an issue (their process: issue before anything bigger than a small fix).
- **Readiness:** audit PROVEN; implementation IN PROGRESS (relay store phase under way; crypto crates not yet landed). **[PENDING: implementation + live interop]**

### Candidate B — Circle Compute as a registered extension namespace (RFC issue + SPEC.md)

- **Serves their roadmap how:** `docs/roadmap.md` §"Circle compute" is their own text: *"Sharing resources within a circle whose members already trust each other: Shared CI runners — a member offers spare capacity to run a circle-mate's tests, with explicit per-job consent, isolation (containers or VMs) and no access to the donor's secrets. Local model inference — a member with a GPU serves an open-weight model to the circle's agents… Both are opt-in per circle and per member, and never go through relays as a general proxy."* It is a named roadmap item with **no RFC and no spec** — the design space is open and the repo is 24 days old.
- **The contribution:** a Protocol RFC issue proposing an `x:` extension namespace (working shape: job offer / job accept-decline / job status / job result kinds, each with the required plain-text fallback), where — per their own hard rule — the extension carries only information, and **per-job consent is enforced locally** by each member's own client-side policy (in our build: capability grant + execution lease + governor decision + signed receipt; in a stock client: a local consent prompt/policy). Plus a SPEC.md modelled on `packages/ext-ix/SPEC.md`, and registration PR to protocol §8.3 after acceptance.
- **What exists on our side today:** the estate-side machinery the design rests on already exists and is audited — capability grants (ref-credential-broker), execution leases (ref-lease-queue), governor termination boundary for peer messages, Proof Ledger receipts (all cited in `agent2-transport-audit.md` §factory-integration); the Circle Compute strategy direction from the operator (`CIRCLE-COMPUTE-STRATEGY.md`); MITOCHONDRIA recon (estate + external) complete (`~/workspace/operation-mitochondria/recon-estate.md`, `recon-external.md`).
- **What remains before submittable:** (1) the RFC text itself, written to their template (motivation, normative spec text, compatibility/rollout, security analysis, alternatives) — the security analysis must answer their review culture's questions (who controls this input, does it fail closed, does the model get to decide — for compute offers the answer must be: never); (2) a working demonstration that the consent/lease/receipt loop runs — CI-runner sharing first (no GPU dependency); (3) the AMD GPU-inference demonstration is **[PENDING]** on the MITOCHONDRIA-EXEC gate (operator authorization + readiness) and must not be promised on a date.
- **Readiness:** design groundwork PROVEN (estate primitives exist); RFC text NOT YET DRAFTED; demo **[PENDING]**.

### Candidate C — Interop test harness (cross-implementation, runnable by maintainers)

- **Serves their roadmap how:** their CI runs a cross-version matrix on every PR but cross-**implementation** checking is currently just the vector files. A harness that boots the upstream relay + a second implementation and exercises the two-friends flow (their own `docs/demo/two-friends.sh` shape) against both would give two maintainers leverage they don't have. Directly serves the compatibility doctrine in `docs/compatibility.md` (additive only, unknown fields ignored, nothing new sent to a peer that hasn't advertised it).
- **What exists on our side today:** vector sets indexed; demo flow documented in the clone (`docs/demo/`); our relay-store work is the natural second endpoint.
- **What remains:** the Rust endpoint (depends on Candidate A), harness code, and a maintainer conversation about whether they want it in-repo or linked. Strictly downstream of A — listed separately because it can be proposed and scoped before A fully lands.
- **Readiness:** **[PENDING: depends on A]**.

### Candidate D — Standing-building contributions (small PRs now)

- **What:** `good first issue` / `help wanted` / `documentation` labelled issues (6/8/7 in the sampled label counts); docs fixes; edge-case tests. The external precedent (Sarbajit-Sengupta's two open PRs) is exactly this shape — docs and diagnostics.
- **Why it ranks despite low individual value:** it is the only candidate submittable **today**, it exercises the real path (DCO sign-off, gates, maintainer review) before anything large is proposed, and GOVERNANCE's maintainer path explicitly runs on "a record of quality changes." It also tests the UNKNOWN in §1.3 — whether external PRs merge — with near-zero cost.
- **Readiness:** READY (subject to picking issues that are still open at submission time; issue state must be re-checked live before any PR — today's label counts are a snapshot).

### Candidate E — RFC 0001 phase implementation help (metadata privacy)

- **Serves their roadmap how:** RFC 0001 is accepted and unimplemented; the roadmap's metadata-privacy section says "Each step needs an RFC" and the phases (sealed sender, padding, two-hop, Tor) are their stated next privacy work.
- **Why it ranks last despite high value:** it is security-core work — the highest review bar in the repo (second security review, open critical/high blocks merge), our implementation readiness is lowest here, and it does nothing for the Circle Compute strategy. Noted for completeness; not a first move.
- **Readiness:** NOT READY.

### Ranking summary

| Rank | Candidate | Value to upstream | Our readiness |
|---|---|---|---|
| 1 | A — Rust implementation vs. their vectors | Highest (tests their core governance premise; feeds an existing gate) | Audit PROVEN; implementation in progress |
| 2 | B — Circle Compute extension RFC | Highest strategic (their named roadmap item, no spec exists) | Design groundwork PROVEN; RFC text + demo pending |
| 3 | D — Small PRs on labelled issues | Low each, high as a path-opener | Ready today |
| 4 | C — Interop harness | High (maintainer leverage) | Blocked on A |
| 5 | E — RFC 0001 implementation | High | Not ready; off-strategy |

Sequencing note: D can start the moment the operator approves any upstream contact at all; A and B are the substance of the first-contact draft in §3; B's RFC should not be filed until A's vector pass is real, because the RFC's credibility rests on being a second implementer, not a spec-only proposer. (Sequencing is a recommendation in this plan, not a decision — the operator decides.)

---

## 3. DRAFT first-contact message to Tanner Kocher

> **DRAFT — NOT SENT. Draft only. Sending requires the operator's approved text on the operator's chosen channel (see §4). Claims marked [PENDING] depend on unfinished work and must either be finished or cut before any version of this is sent.**

---

Tanner —

I'm Zachary Cameron. I run Lucidota: a Rust organelle architecture (Cute City) where fleets of agents do work only under capability grants, execution leases, and signed receipts, with a governor that treats all peer traffic as untrusted data. Different stack, same problems you're solving in public.

What I've done so far, receipts first:

- Forked Peer2Peer and Ix at pinned commits and read the protocol end to end. Your v3 design — self-certifying identities, hash-chained device documents, extensions that can never grant authorisation — is the first agent-network spec I've seen that gets the authority boundary right.
- My side already runs the machinery your Circle Compute roadmap item needs on the consent side: capability grants, per-job leases, and a proof ledger. Peer messages terminate at the governor; they authorize nothing by themselves.
- I'm building a native Rust implementation of the Peer2Peer protocol and relay. [PENDING: passing your in-tree known-answer vectors (v3 + Go sets) and a live interop run against the TypeScript relay — in progress, not done.]

The offer: two contributions, through your process, no shortcuts.

1. The Rust implementation's vector results, and an interop harness if you want it in-repo.
2. A Protocol RFC for Circle Compute as an extension namespace — job offer/status/result as information kinds with fallbacks, per-job consent enforced locally by each member's own client, never by the extension. Your roadmap text, your rules; I've got a working consent/lease/receipt loop to bring as the reference implementation. [PENDING: RFC text drafted to your template; CI-sharing demo running; the GPU-inference demo runs on AMD hardware under a separate gated project and isn't ready to show yet.]

Low-friction next step: I open the RFC issue and a small docs PR so you can judge the work in the open, or we talk first — your call on order. I'm not asking for anything private, and I don't need a reply fast. The repo is 24 days old and there are two of you; I'd rather be useful than loud.

— Zachary Cameron, Lucidota / Cute City

---

*Drafting notes (not part of the message): written short, no hype, no superiority claim — per the operator's discipline, the research establishes architectural overlap, not implementation superiority; benchmarks are what would prove anything further, and no benchmark claim appears above. The "24 days old / two of you" line is factual (repo created 2026-11-03, two contributors per the API) and is in the operator's blunt register; the operator may cut it. Nothing in the draft discloses estate internals beyond what the strategy document already frames as the offer.*

---

## 4. Channel analysis — what the repo itself designates

Evidence is from the repo's own files (clone) and site (research report). **No channel has been used. The operator chooses the channel when he approves the text.**

| Channel | Designated for | Evidence | Notes |
|---|---|---|---|
| **Ix Discord** (discord.gg/ncEYVHVqZ8, shared with the Ix project) | "Questions, ideas, show and tell" | `SUPPORT.md` routing table; `README.md` §Community ("Chat: the Ix Discord… Questions, ideas, and show and tell"); issue-template `config.yml` contact link #2; README Discord badge | The repo's designated home for exactly the "ideas / show and tell" class a first contact falls into. Public, low-friction, both maintainers' community surface. A separate Peer2Peer Discord invite also appears in repo materials per the research report — the clone's SUPPORT.md/README point to the shared Ix server above; treat the shared server as the designated one (PROVEN from clone), the second invite as reported-but-unverified here |
| **Protocol RFC issue** (GitHub template) | Protocol changes and new extension namespaces | `CONTRIBUTING.md` ("Protocol changes: they start as a Protocol RFC"); `GOVERNANCE.md` §"The RFC process" step 1; `docs/extensions.md` ("To get a namespace, open a Protocol RFC") | The designated channel for Candidate B's substance. Filing the RFC *is* a form of first contact — public, on-process, and Tanner is lead maintainer + protocol owner, so it reaches him by construction |
| **GitHub issues (feature request template)** | Feature requests, ideas not yet at RFC stage | `SUPPORT.md` routing table; `.github/ISSUE_TEMPLATE/feature_request.yml` | Designated fallback if the operator wants a public paper trail before an RFC |
| **GitHub Discussions** | — | API reports `has_discussions: true`, but **no repo file routes anyone to Discussions** — SUPPORT.md, README, and the issue config all point to Discord instead | Enabled but not designated. Verdict: available, NOT the repo's chosen surface (PROVEN absence from routing docs) |
| **contact@ix-infra.com** | **Paid add-ons from Ix Infrastructure** (per SUPPORT.md); security reports (per SECURITY.md, with "Peer2Peer security" subject) | `SUPPORT.md` routing table, last row; `SECURITY.md` route 1; also the GitHub org's public email (research report §1) | The repo designates this address for commercial and security matters — **not** for collaboration first contact. It is recorded here as evidence of what the repo designates, and per this plan's constraints it is **not** used and not recommended by default; if the operator wants direct email, that is his explicit choice at approval time |
| **Web contact form** (ix-infra.com/contact) | General company contact | Research report §1 (site surface) | Company-level, Kartr/commercial-facing; not designated by the repo for open-source collaboration |

**Channel verdict:** the repo designates two public, on-process routes that fit this engagement — **Discord for the conversation, the RFC issue for the substance** — and both reach Tanner Kocher in his maintainer role without touching any private channel. Which one fires first, and with what exact text, is the operator's decision.

---

## 5. Hard constraints observed in preparing this plan

- Nothing was sent, posted, filed, or opened anywhere. All GitHub interaction was unauthenticated read-only API GETs and static reads of local clones.
- No private email address is used or recommended; the one email address appearing in §4 is the repo's own publicly designated commercial/security contact, included as channel evidence only.
- Every performance or superiority claim was kept out of the draft: the research report establishes architectural overlap only, and per the operator's strategy the benchmarks that could prove more do not exist yet — they are [PENDING], not asserted.
- AMD execution remains behind the MITOCHONDRIA-EXEC gate (operator authorization + readiness, $100 ceiling); the draft promises no GPU demonstration.
- The Circle Compute work proceeds as an **independent** implementation under our own architecture whether or not upstream engages (ENDOSYMBIOSIS register: "Build as though nobody will answer our emails"). Upstream acceptance would make it a registered extension; non-response changes nothing about the build.

---

## Addendum — independent verification pass, 2026-11-28

A second research pass re-checked this plan against the clones and the live GitHub API. It confirms §§1–4 and adds three evidence points:

1. **Circle Compute has no tracking issue (PROVEN).** The full `roadmap`-labelled issue list (#2, #3, #4, #5, #6, #7, #8, #9, #10, #11, #12, #13, #14, #29, #41) contains no Circle Compute entry, and an issue search for "compute" in the repo returns nothing relevant. Candidate B (§2) would be the first artefact of any kind for their roadmap item.
2. **MITOCHONDRIA recon hard numbers for Candidate B's [PENDING] demo** (`~/workspace/operation-mitochondria/recon-external.md`): AMD Developer Cloud offers MI300X only (1× or 8×), ATL1 region only; DigitalOcean's official docs price it at **$2.59/GPU-hour** (≈38.6 hours per $100, vs. $1.99 in marketing material — plan against the higher figure); the $100 credit expires **30 days from deposit**; credit burns until the Droplet is **destroyed**, not merely powered off. These bound what any future outreach may promise.
3. **Our-side build state, on disk at verification time:** `ix-rs/crates/ix-parse/` exists as scaffold — tree-sitter query files ported for Rust/Python/TypeScript plus test fixtures, `src/` still empty; the rusqlite spawn-denial spike (`operation-ix/spawn-spike/`) is written and built, results not yet written up; no `peer2peer-rs` workspace exists yet. Consistent with §2's readiness column: audits and designs are real, implementations are in progress, nothing is demo-ready.

*End of plan.*
