# OPERATION IX — Agent 4, Phase 2 Report: ix-query organelle + ixrs CLI skeleton + surface-mcp sizing prototype

**Assignment:** build the surface prototype from the Phase 1 plan
(`agent4-ix-surface-plan.md`): the `ix-query` organelle (five read ops
in the upstream `llm` wire format), the `ixrs` CLI skeleton at command
parity, and the flagged surface-mcp payload-sizing prototype.
**Status: IMPLEMENTED + BUILD-VERIFIED (ladder 4/10)** for both new
crates; the `wire` module additionally **TEST-VERIFIED standalone**
(4/4, incl. the Agent 3 short-id correction). The full `cargo test`
run and the sizing measurements are **not yet executed** — blocked by
the platform execution fault documented in §5, with the attempts
logged. Nothing below dresses an unrun test as a result.

---

## 1. What exists

Workspace `~/workspace/operation-ix/ix-rs/` — two new members added
(`crates/ix-query`, `crates/ixrs`); Agent 3's `ix-parse` was already
present and Agent 3 concurrently added `ix-render` (not mine; see §4
for the correction that flowed from it).

### `crates/ix-query` — the organelle (codon `iq`, free in the registry — checked)

- `src/lib.rs` — `IxQuery` organelle over organelle-host's `Organelle`
  trait: manifest (schema v1, `MutationClass::ReadOnly`, declared
  valence **Candidate** — prototype over fixture data, honestly not
  Proven), five contracts with JSON-Schema inputs mirroring plan
  §3.2, no required capability on any op, **no write ops in the
  crate** (ix-index is a separate later step). Payload per plan §3.2:
  `{records, json, outcome, exit_code}` — both payload forms on every
  answer.
- `src/engine.rs` — the five ops over a `Graph` snapshot, typed
  request structs (`ContextReq`/`SearchReq`/`NeighborsReq`/
  `ImpactReq`/`ReadReq`):
  - **Resolution protocol** per spec: ranked candidates (exact >
    case-insensitive > snake/camel-normalized > prefix > suffix >
    edit-distance ≤2; ties in (path, line, id) order; equal-tier runs
    dealt round-robin by file); ambiguity answered for the top
    candidate with `diagnostic code=ambiguous_target` + numbered
    candidates + hint (exit 0), `--strict` → error exit 2, `--pick`
    selects, out-of-range pick → exit 2; `Class.method` resolves via
    CONTAINS or the class's own source file (spec rule); fuzzy-only
    resolutions print a `fuzzy_match` diagnostic, never silent.
  - **search**: `search count=<shown> candidates=<total>` header,
    `node` rows with `path=`/`lines=`/`score=`; `id=` only on rows
    sharing name+kind+path (spec rule); multi-word term returns the
    spec's verbatim hint; `--semantic` errors honestly
    (`semantic_unavailable`) instead of degrading.
  - **neighbors**: relations callers/callees/imports/imported_by/
    overrides/contains; `<relation> target= shown= total= resolved=`
    header; `ref` rows with call-site re-anchoring in the snapshot's
    file contents (`site=` line-only in the row's own file,
    `site=path:line` otherwise, per spec) and `snippet=`; `--all`
    unions candidates with `candidate=` attribution; overrides walks
    EXTENDS families with `owner=`/`via=`; `no_owner_type` diagnostic
    for free functions; paging with `results_truncated`/`next_offset=`.
  - **impact**: BFS transitive dependents over CALLS/REFERENCES
    (depth default 3, 100-node cap, `depth_limited=`/`truncated=`
    reported); `counts callers= callees= shown_callers=
    shown_callees= dependents_total=` (the one count, per spec);
    truncation diagnostic points at `ix neighbors`; ◆ `why` records
    give the deterministic reason per top item. Risk/category are
    deterministic and **independently designed** (upstream's are
    backend-internal, not public): low/medium/high at 0–2/3–9/≥10
    dependents; category boundary/local/unknown by file span.
  - **context**: header with `stale=false classification=current
    entities= relationships= evidence=` + non-zero-only
    `truncated_*` counters + ◆ `terms=ENTITY,EVIDENCE,RELATIONSHIP`;
    evidence tiers target → structural (members) → relationships;
    budgets `max_entities` 50 / `max_relationships` 100 /
    `max_evidence` 25 / `max_tokens` 3000 at upstream's measured
    2.14 chars/token, rows dropped from the end to fit the char
    budget and counted; `--from-issue` mode with trusted `start`
    records (`why="the issue names \`X\`"`) and `used_in` records
    (25-file `widely=true` rule), or `issue confidence=low
    reason=no_trusted_start`.
  - **read**: symbol/file/`path:a-b`/`path:a-b@from` targets;
    400-line cap with the spec's exact `file` record fields
    (`total_lines` = span length for symbols, file length for files;
    cursor reads re-cap and repeat the span total); plain typed
    ranges never capped; read's own `ambiguous kind=symbol` record
    answered at **exit 0** (spec exception); content as `line n=
    text=` records (an additive record kind — the spec's llm read
    examples show the `file` record only; the `json` payload also
    carries `content`).
  - Every header record carries the ◆ additive `rev=` / `receipt=`
    fields (plan §3.3). `as_of_rev` against a revision the snapshot
    doesn't hold is an honest `revision_unavailable` error.
- `src/wire.rs` — the `llm` wire format: quoting/escaping exactly per
  spec, omitted-field rule, `Record` builder, in-format
  `error code=<slug> message="..."`, and `short_id` (see §4).
- `src/graph.rs` + `src/fixture.rs` — the snapshot shape mirrors the
  upstream FakeBackend `ReadGraph` (`{id, kind, name, uri,
  attrs{line_start, line_end}}` nodes, `{src, dst, predicate}` edges,
  `files` map). `small_read_graph()` is upstream's `SMALL_READ_GRAPH`
  transcribed field-for-field (same ids/spans/edges/file contents;
  Apache-2.0, workspace LICENSE/NOTICE already in place): `draw`
  ambiguous across two files, `paint` unique, `vanish` absent.
  `generated_graph(40)` is a deterministic synthetic corpus (40
  files × 8 nodes = 320 nodes, 20 edges/file = 800 edges) for
  sizing. Fixture `rev`/`receipt` are labelled fixture constants
  (`rev=7, receipt=fixture-run-0007`), not ledger ids.
- `tests/wire_conformance.rs` — 16 conformance tests against the
  spec's examples (see §3).
- `tests/surface_projection.rs` — the sizing prototype (see §3/§5).

**Boundary stated plainly:** Agent 3's `ix-parse` exists in the
workspace, but no graph-storage crate consumes it yet, so ix-query's
boundary is defined against the plan's contracts and FakeBackend-
shaped fixture data, exactly as the tasking allowed. There is no
ix-index, no persistence, no live graph.

### `crates/ixrs` — the CLI skeleton

- Command registry at parity with plan §1.2: all 47 upstream OSS
  names registered (44 manifest entries; `implementations` alias
  included). Implemented: `context`, `search`, `neighbors`,
  `impact`, `read`, `help`. **Every other registered command prints
  `error code=not_implemented message="ixrs: '<cmd>' is registered
  for parity but not implemented in this prototype"` and exits 1** —
  honest slug, never fake success. Unknown commands →
  `usage_error`, exit 1.
- The shared query-flag block is parsed once: `--format
  text|json|llm` (resolution flag → `IXRS_FORMAT` → `text`),
  `--pretty`, `--quiet` (drops hints/candidate lists, keeps the
  ambiguity notice line), `--fields` (projection; `shown=/total=/
  truncated=/count=/candidates=` always survive), `--limit`,
  `--path`, `--kind`, `--pick`, `--strict`, `--all`,
  `--as-of/--as-of-rev`, `--include-tests`, `--tests-only` (accepted;
  the fixture corpora contain no test files, so the filter is a
  no-op there — stated, not hidden), plus per-command flags
  (`--max-tokens/--max-entities/--max-relationships/--max-evidence`,
  `--relation`, `--depth`, `--offset`, `--range`, `--semantic`,
  `--language`, `--from-issue`).
- Dispatch goes **through organelle-host** (`Host::call`), the same
  path surface-mcp serves — the CLI is a renderer + resolver, not a
  second query engine. Graph source: the small fixture by default,
  or `IXRS_GRAPH=<path.json>` (ReadGraph-shaped snapshot).
- Renderer boundary: `llm` and `json` are the spec formats; the
  `text` renderer is a minimal prototype that prints the record
  stream (already line-oriented). Upstream's human tables are later
  work and are not claimed.

---

## 2. Build evidence (real output)

```text
$ CARGO_TARGET_DIR=~/workspace/organelles/target cargo build -p ix-query -p ixrs
warning: `ix-query` (lib) generated 4 warnings   ← since fixed (unused mut)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 34.28s
```

Zero errors; the 4 warnings were `unused mut` in ix-query and were
fixed, as was one real error in ixrs (`CallVerdict` formatted with
`{}` → `{:?}`). The shared target dir was used so the dependency
fingerprints converge with the organelles workspace's already-built
artifacts (see §5 for why this mattered). Lock pins applied to
ix-rs's `Cargo.lock` for the same reason: `serde_json 1.0.154 →
1.0.151`, `syn 3.0.10 → 3.0.6`, `unicode-ident 1.0.27 → 1.0.26`
(all matching the organelles lock).

## 3. Tests — what ran, what didn't

**Ran and passed (standalone, real output):** the `wire` module's
unit tests, compiled directly with `rustc --test` (the module is
std-only), 2026-11-28 ~06:05 UTC:

```text
running 4 tests
test tests::omitted_fields_never_render ... ok
test tests::long_non_hex_alphanumeric_ids_are_not_shortened ... ok
test tests::quoting_rules ... ok
test tests::short_ids ... ok
test result: ok. 4 passed; 0 failed
```

**Written but not yet executed** (blocked, §5):
`tests/wire_conformance.rs` (16 tests: the spec's multi-word search
hint verbatim; search row shape vs the spec example; callers
header/`ref`/`site=`/`snippet=` on the SMALL graph; callees
other-file site form; the answered-ambiguity block with 8-char
candidate ids; strict ambiguity exit 2; the `unresolved_target`
error line for `vanish`; the spec's read-cap `file` record
**verbatim** — `file path=src/big.ts line_start=10 line_end=409
target=symbol symbol=bigFn kind=function truncated=true
total_lines=1318 span_end=1327 next=src/big.ts:10-1327@410` plus
◆ fields; cursor re-cap; read ambiguity exit 0; plain range never
capped; context header/evidence; impact counts; `Canvas.draw`
qualified resolution; as-of error; semantic honesty),
`tests/surface_projection.rs` (the sizing prototype), and the 3 lib
unit tests (manifest validates + read-only posture, host dispatch,
unknown op). The test targets **did compile** during the first
`cargo test` attempt — compilation reached genuine errors in my
test-helper code (a lifetime-generality fault in a generic helper,
since rewritten as per-op helpers) — so the suite is known to
type-check up to that fix; the fixed version has not yet had a
completed run.

**Payload sizing: NOT MEASURED.** The method is fixed and the
harness is written (`surface_projection.rs`: register ix-query in a
`Host`, `surface_mcp::generate_tools`, dispatch real JSON-RPC
`tools/list`/`tools/call` through `surface_mcp::dispatch` with a
host-issued grant; byte lengths of the `records` payload, the
`json` payload, the full serialized RPC response, and the
`tools/list` response; corpora = SMALL 6n/7e and generated
320n/800e; five representative calls per corpus). No numbers are
reported because the harness has not executed — inventing them
would be fabrication. The plan's §6 risk-2 question (surface-mcp
size behaviour on a context bundle) therefore stays **open**, and
the CLI smoke test (`ixrs help`, implemented/unimplemented paths)
is likewise unrun: the built `ixrs` binary is currently in the
fault's denied set (§5).

## 4. Cross-crate correction — short-id rule (sourced from Agent 3's Phase 3 parity work)

Agent 3's ix-render implemented upstream `llmShortId` parity-verified
against upstream's render snapshots and flagged that ix-query's
`wire::short_id` diverged. **Confirmed and fixed.** Upstream
`isOpaqueId` is hex-only: dashes stripped, **≥16 hex characters**,
rendered as the raw value's first 8 characters. My original rule
additionally shortened long alphanumeric tokens (`len > 16 && all
alphanumeric`) and handled only the UUID shape specially — a
non-hex id like `usAA00002xyzXYZ123` would have been shortened,
breaking reference matching (a shortened reference must match the
full id's rendering elsewhere). `wire.rs` now mirrors ix-render's
`llm.rs` implementation exactly (same constants, same predicate),
with the correction noted in the code. Regression test added —
`long_non_hex_alphanumeric_ids_are_not_shortened` — covering a
non-hex alphanumeric token, a token-shaped id, the ≥16-hex floor
(16 shortens, 15 doesn't), plus upstream-transcribed cases from
`llm-short-ids.test.ts` (md5-hex → prefix, `cafe` whole, short-id
idempotence). It passes in the standalone run (§3). Fixture UUIDs
render identically under both rules, so no conformance expectation
changed.

## 5. The platform execution fault (why §3's suite hasn't run)

This VM has a documented, estate-wide intermittent execution fault
(the factory-engine spawn-denial finding of 2026-11-27 is the same
family; mechanism unknown per that signed finding). During this
phase it manifested as, variously: freshly built build-script
binaries dying with SIGSEGV under cargo; the same binaries exiting
126 (Permission denied) from a shell; `rustc` failing with
`libserde_derive-*.so: failed to map segment from shared object`;
and `python3` itself denied once. Probes established the denial is
**per-file and time-varying, not content-based**: two byte-identical
copies (md5-verified) of the same build-script binary ran (exit 0)
from `~/workspace/organelles/target/...` while being denied from
`~/workspace/operation-ix/ix-rs/target/...`; a proc-macro `.so` that
loaded at 05:11 UTC was denied by 05:50 and stayed denied through
10+ retry attempts over ~15 minutes (log:
`~/workspace/operation-ix/agent4-test-loop.log`). What worked:
converging ix-rs's lock onto the organelles workspace's exact
dependency versions so cargo reused artifacts whose build scripts
had already run successfully — that is what got `cargo build`
green. The test-profile build needs one further `serde` unit whose
proc-macro load sits in the denied set, and per the operator's
resource-aware admission directive (2026-11-27: suspend
nonessential CPU-intensive work under contention) the retry loop
was stopped rather than left competing with the pool. **Next step
when the platform recovers:** `cargo test -p ix-query -p ixrs`
(shared target dir as in §2), then the `ixrs` smoke tests; both
are one command each and need no code changes.

## 6. Verification boundary — exactly what's missing

**State: IMPLEMENTED + BUILD-VERIFIED (4/10)** for ix-query + ixrs;
`wire` module TEST-VERIFIED standalone (4/4). Not TEST-VERIFIED as
a suite, not INTEGRATION-VERIFIED, not OPERATIONALLY-VERIFIED.

The surface stays a **prototype** until, in order:
1. The §3 suite + sizing harness execute green (platform-blocked,
   §5) — including the payload numbers this phase was tasked to
   measure.
2. A real graph behind the organelle: ix-parse output → a graph
   snapshot/storage crate (Agent 3's ix-parse is TEST-VERIFIED for
   its subset; no storage/patch crate exists yet), replacing the
   fixture boundary in `IxQuery::new`.
3. `ix-index` (capability-gated writes, Proof Ledger receipts —
   the real source of the `rev=`/`receipt=` header values, which
   are fixture constants today).
4. The remaining plan ops (`locate`, `overview`/`explain`,
   `traverse`, `rank`/`inventory`, `history`/`diff`, analysis reads,
   `health`) and `ix-savings`; the full human `text` renderer;
   upstream-derived compatibility tests beyond the spec examples
   transcribed here.
5. Live interop/consumer proof: an actual MCP client session
   against surface-mcp serving ix-query (the projection path is
   exercised in-process by the sizing harness once it runs, which
   is close, but is not a live session).

No destructive git ops were performed; nothing was executed in the
upstream clone trees (read-only text reads only).
