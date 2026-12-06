# Circle Compute RFC package — LOCAL DRAFT

**Status: drafting complete. Nothing in this folder has been filed, posted
or sent anywhere, and nobody has been contacted.** Prepared 2026-11-27
(CST) under the Circle Compute strategy
(`~/workspace/operation-ix/CIRCLE-COMPUTE-STRATEGY.md`) and the upstream
engagement plan (`~/workspace/operation-ix/upstream-engagement-plan.md`).

## Contents

| file | what it is |
|---|---|
| `rfc-issue.md` | The Protocol RFC issue body, filled to upstream's `.github/ISSUE_TEMPLATE/protocol_rfc.yml`: summary, motivation, proposed spec text as it would appear in `docs/protocol.md` (the `x:lucidota.compute.v1` extension — cap string, job offer / request / consent / decline / status / result kinds, a plain-text fallback for every kind), compatibility and rollout, security analysis, alternatives considered, checklist. |
| `SPEC.md` | The namespace specification, modelled on `packages/ext-ix/SPEC.md`: envelope rules, consent and safety, one section per kind with payload schemas, the refusal-code table, the execution boundary, conformance requirements, and the §8.3 registration entry. |
| `pending-claims.md` | Every claim in the two drafts that depends on unfinished work, marked [PENDING] with what would finish it (PC-1 … PC-10), plus the list of what is already proven and safe as written. |

Design source: `~/workspace/operation-ix/circle-compute-design.md` — itself
explicit that upstream Circle Compute is five lines of roadmap prose and
that every wire element here is independently designed to be compatible
with it. Neither draft contains a benchmark, performance or superiority
claim.

## Filing gate

Filing awaits **both**:

- **(a)** the p2p-crypto / p2p-wire vector pass being real (pending-claim
  PC-1: the Rust implementation passing upstream's in-tree v3 + Go
  known-answer vectors, with results recorded) — the RFC's credibility
  rests on arriving as a second implementer, not a spec-only proposer; and
- **(b)** the operator's explicit approval of the final text **and** the
  channel (per the engagement plan §4, the repo designates two public
  routes: the Protocol RFC issue for the substance, the Ix Discord for
  conversation — the operator chooses).

Until both hold, this folder stays local. Non-response or non-acceptance
upstream changes nothing about the build: the implementation proceeds
independently under the ENDOSYMBIOSIS register either way.
