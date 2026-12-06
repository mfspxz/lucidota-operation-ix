# OPERATION IX — Agent 3 Audit: Ix Parsing, Indexing & Structural Graph

**Assignment:** Phase 1 audit of the Ix upstream repo (parsing / indexing / structural graph slice).
**Subject:** fork `tissuethotkaliyuga/Ix`, cloned to `~/workspace/operation-ix/ix-upstream`, HEAD `80c278e194a457a9c6730fe9d895f4c8f8fa4591` — **PROVEN** identical to the pinned upstream commit. 1,486 commits, tags to `v0.9.3`, last commit 2026-11-23 (Ian Hock). License Apache-2.0, © 2026 Ix Infrastructure Inc. (LICENSE + NOTICE present, PROVEN).
**Coverage statement (honest):** all 879 files inventoried deterministically (paths, LOC, exports, test counts). Contract-bearing files read in full: README.md, CLAUDE.md, docs/architecture.md, docs/api/openapi.yaml (structure + all 54 routes), docs/api/README.md (headings/models), docs/llm-format.md (spec head + wire rules), docs-site concepts (how-it-works, output-formats), core-ingestion schema.ts / types.ts / languages.ts in full, register/commands.ts + pro-surface.ts, docker-compose.standalone.yml. The ~141k LOC of CLI implementation and ~93k LOC of tests were characterized by deterministic extraction (exports, route lists, budgets, fixtures), **not** line-read — verdicts about them rest on the repo's own architecture doc + tests-as-spec, and are marked accordingly. Status of this audit: **PARTIAL-read, contract-complete** for the Agent-3 slice.

---

## (a) What the repo actually contains — backend verdict per component

The repo is **two TypeScript packages plus docs/skills**, not a frontend monorepo. 879 files, ~36 MB, 634 `.ts` files.

| Component | Path | Size | Backend-availability verdict |
|---|---|---|---|
| **Tree-sitter ingestion library** (`@ix/core-ingestion`) | `core-ingestion/` (103 files; src 12,464 LOC + 16,192 LOC tests, 66 test files) | parseFile, per-language queries, role classifier, edge resolution, patch builder | **PROVEN present, full source.** This is the entire parsing/indexing front half of Ix and it is open. |
| **CLI + HTTP client + MCP server** (`@ix/cli` v0.11.1) | `ix-cli/` (642 files; src ~141k LOC incl. tests ~77k LOC, 282 CLI test files) | 44 OSS command modules, client for the backend API, stdio MCP server, hooks, renderers | **PROVEN present, full source.** |
| **Memory-layer backend** (graph storage, query engine, revisions, subsystems scoring, semantic search, truth/decisions store) | — | Runs as `ghcr.io/ix-infrastructure/ix-memory-layer:latest` Docker image + ArangoDB 3.12.13, HTTP on `127.0.0.1:8090` | **DISPROVEN present.** Explicitly stated three times in-repo: README "The backend ships as a released Docker image; it is not built from this repo"; docs/architecture.md "The backend is not in this repository… Backend changes happen in the backend's own repository"; CLAUDE.md "The backend is NOT in this repo". **No backend source, no AQL, no schema DDL in the repo.** |
| **Compass visualizer** (`ix view` SPA) | — | Bundle added by release workflow from elsewhere | **DISPROVEN present** (architecture.md: "also built elsewhere"). CLI-side view server/proxy code IS present. |
| **Ix Pro** (`@ix/pro`: briefing, bug, decisions, decide, goal, plan, task, tasks, truth, workflow commands) | stubs only | `ix-cli/src/cli/register/pro-surface.ts` (names + MCP tool names), pro-stubs.ts, pro-loader.ts | **DISPROVEN present** — names/contracts only; implementation is a separate undistributed package. OSS fallbacks exist for `note`/`session` only. |
| **Docs** | `docs/` (11 files: api reference 937 lines, openapi.yaml 1,664 lines, architecture.md, llm-format.md 1,103 lines, mcp.md, prerequisites, security notes) + `docs-site/` (Astro/Starlight, 38 files, full user docs) | — | **PROVEN present.** The OpenAPI + API README are written *from the client* and parity-checked in CI (`check-api-parity.mjs`). |
| **Agent skill** | `skills/ix/` (SKILL.md + references: commands 268 lines, flags, output-formats 213 lines, troubleshooting; bootstrap scripts) | — | **PROVEN present.** A complete machine-readable-ish contract surface for driving the CLI. |
| **Benchmarks** | `bench/agent-eval/` (SWE-bench-style agent eval harness, .mjs) + `ix-cli/test/perf/budgets.json` + e2e fixtures (polyglot repos) | — | **PROVEN present.** Perf budgets are real numbers (see §b). |
| **Install/release** | `scripts/install/*`, `Formula/ix.rb`, `.github/workflows/release.yml` | — | **PROVEN present.** |

**Net verdict on the "undistributed backend" flag:** the flag is **PROVEN correct but narrower than stated**. What is missing is exactly one tier: the memory-layer service (patch commit/reconciliation, graph storage in ArangoDB, traversal/query execution, revision/provenance store, subsystem decomposition scoring, semantic search, conflict/confidence engine for AssertClaim). Everything that *produces* the graph (parsing, extraction, resolution, patch construction, incremental logic) and everything that *presents* it (CLI, MCP, renderers, llm format) is full source. The backend's *contract* is unusually well pinned from the client side: OpenAPI spec, client types, feature gates (`MIN_BACKEND_VERSION 1.0.30`, feature versions to 1.0.33), and a 1,007-line `FakeBackend` test double (`ix-cli/src/cli/__tests__/helpers/fake-backend.ts`) that encodes expected backend semantics (idempotent patch commit, tombstoning, source-hash answers, degraded-health behaviour) — i.e. the backend is **behaviourally specified, source-undistributed**.

---

## (b) Observable contract surface

### Graph model (canonical: `core-ingestion/src/schema.ts`, byte-identical copy at `ix-cli/src/client/graph-schema.ts`)
- **24 node kinds:** file, module, class, interface, trait, function, method, constant, macro, table, view, label, config, config_entry, frontmatter, heading, section, environment, chunk, intent, doc, decision. (Parser folds struct/enum/record/union/impl/type-alias/annotation into `class`.)
- **8 edge predicates:** CONTAINS, CALLS, IMPORTS, EXTENDS (incl. implements — no separate IMPLEMENTS), REFERENCES, CONTAINS_CHUNK, DEFINES, NEXT.
- **Patch ops (the write contract):** UpsertNode, UpsertEdge, DeleteNode, DeleteEdge, AssertClaim (`field = "<predicate>:<target>"`, confidence nullable → backend scores), RetractClaim (no writer in-repo). Patch envelope `GraphPatchPayload`: patchId, actor, timestamp, source {uri, sourceHash (SHA-256), extractor (`tree-sitter/1.31` current; 31 previous extractor versions listed — a bump forces full re-ingest), sourceType, workspaceId = SHA-256 of workspace root path, systemId/repoId for multi-repo}, baseRev, ops[], replaces[], intent?.
- **Node identity:** `fileNodeId(workspaceId, filePath)`, `symbolNodeId(workspaceId, filePath, qualifiedKey)` (patch-builder.ts). Chunk attrs carry SHA-256 content_hash, byte/line spans, parser_version. Resolved edges carry `confidence` + `tier ∈ {type, binding, import, transitive, qualifier, global}`.
- **Unresolved calls are data, not silence:** nodes carry `unresolved_calls[]` (cap 20) + `unresolved_call_count`.

### Ingestion pipeline (docs/architecture.md + core-ingestion source, PROVEN)
`git ls-files`/walk discovery → `.ixignore`/extension filter → mtime baseline skip → SHA-256 vs `POST /v1/source-hashes` → worker-pool parse (`parseFile`, 10s default budget/file) → `buildGlobalResolutionIndex` + `resolveEdges` (cross-file, using per-file `FileSummary` so unchanged files aren't re-parsed) → `buildPatchWithResolution` / `buildDeletionPatch` → batched commit `POST /v1/patches/bulk` (split on payload-too-large; `/v1/patch` singly where required) → reconcile + orphan sweep → re-resolve dependents (`findDependents`) → `POST /v1/stitch` for multi-repo systems → baseline saved **only on a clean run**.

### Languages (languages.ts + queries.ts, PROVEN)
35 `SupportedLanguages` enum values; **27 code languages** with symbols/calls/imports (JS, TS, Python, Java, C, C++, C#, Go, Ruby, Rust, PHP, Kotlin, Swift, Scala, R, SAS, Elixir, Makefile, Lua, Bash, PowerShell, Haskell, Zig, HTML, XML, HCL, CSS; CUDA via C++ grammar incl. kernel-launch) + **8 config/data formats** (YAML, Dockerfile, SQL, JSON, TOML, Markdown, LaTeX, Proto) yielding config keys/headings/tables/messages. Per-language tree-sitter query strings live in `queries.ts` (2,123 LOC, one exported query set per language) — these are the extraction spec, and they are portable assets for a Rust port. Grammar availability is runtime-checked (`grammarStatus()`, `isGrammarSupported()`); some grammars are optional deps.

### HTTP API (docs/api/openapi.yaml — 54 routes, PROVEN as client contract)
Health/capabilities; context (`/v1/context`, `/v1/map`); ingestion (`/v1/source-hashes[/exists]`, `/v1/patch`, `/v1/patches[/bulk|/batch|/{id}]`, `/v1/stitch[/system/{id}]`); search (`/v1/search`, `/v1/search/semantic`); entities/traversal (`/v1/entity/{id}`, `/v1/nodes`, `/v1/expand`, `/v1/expand-by-name`, `/v1/degree`, `/v1/resolve-prefix/{prefix}`, `/v1/list`); planning (`/v1/truth`, `/v1/decide`, `/v1/decisions` — backend-served, OSS CLI commands are Pro); provenance (`/v1/provenance/{entityId}`, `/v1/revisions/current`); analysis (`/v1/diff`, `/v1/conflicts`, `/v1/smells`, `/v1/subsystems[/score|/map]`, `/v1/stats`, `/v1/savings`); notes/sessions; reset family. Local deployments: no auth (optional local token); scoping via workspace_id/system_id.

### CLI commands (44 OSS entries, `register/commands.ts`, PROVEN)
map, ingest, watch, search, text (ripgrep), locate, read, explain, overview, context, around, callers, callees, overrides/implementations, imports, imported-by, contains, depends, trace, impact, rank, inventory, entity, history, diff, conflicts, subsystems, smells, stats, savings, patches, status, doctor, verify, capabilities, config, init, query (deprecated), reset, docker, upgrade, view, mcp, install, hook, session/note (fallbacks). Pro stubs: briefing, bug, decide, decisions, goal, plan, task, tasks, truth, workflow.
**Bounded-answer contract (how-it-works.md):** depends/trace cap depth 3 / 100 nodes with `truncated=`/`depth_limited=` reported; read caps 400 lines with `next=` paging; context budgets evidence in tokens (3,000 default). Limits are flags, and cuts are always reported — this matches estate doctrine (no silent truncation).

### Output formats (docs/llm-format.md, 1,103-line spec, PROVEN)
`--format text|json|llm` on all query commands. `llm` = newline-delimited `key=value` records, no nesting, nulls/defaults dropped, **ids truncated to 8 chars** (accepted back via `/v1/resolve-prefix`), quoting/escaping rules fixed, uniform `error code=<slug>` line, exit codes contractual. JSON compact when piped. `--fields`, `--limit/--offset`, `--quiet` trimming. MCP server is not separate logic: each tool runs the matching CLI command in-process with `--format json|llm` (server.ts 1,237 LOC; serialized calls; `IX_MCP_SUBPROCESS=1` alternative).

### Documented behaviours usable as test oracles (PROVEN in-repo)
- Golden snapshots: `patchBuilder.golden.test.ts.snap` (163 KB), `parseFile.test.ts.snap`, CLI render-parity + plugin-output snapshots.
- `core-ingestion/test-fixtures/extractor-output.json` — extractor name + pinned grammar versions manifest.
- Per-language query tests (38 files), resolveEdges suites (batching, heritage, scope, property-based via fast-check, python-imports, rust-paths), receiver-inference cases.json fixture.
- E2E polyglot fixture repos + `api-reference.e2e.ts` (every documented route exists on the pinned backend — requires the Docker backend, so **not runnable against source alone**).
- Perf budgets (`ix-cli/test/perf/budgets.json`): map-fresh 9 requests/940 KB/16.2 s on the perf fixture; map-noop 448 ms; one-line edit 5.7 s. These are upstream's own fixture numbers — **not** estate benchmarks, never to be quoted as ours.

---

## (c) Directive §4 features — parity-verifiable vs independently designed

Legend: **PV** = parity-verifiable from in-repo source/tests/fixtures. **ID** = must be independently designed (backend source absent); only the contract/output shape can be parity-checked. **PV\*** = client half PV, storage half ID.

| §4 feature | Verdict | Basis |
|---|---|---|
| Tree-sitter ingestion | **PV** | Full core-ingestion source; queries.ts is the extraction spec; 66 test files + golden snapshots + per-language suites are executable oracles. |
| Incremental repository indexing | **PV\*** | Skip/hash/summary/dependent logic is client source (ingest-baseline.ts, symbol-index.ts, index.ts). Backend hash-store + reconciliation semantics only via FakeBackend/OpenAPI → that half ID. |
| Symbol resolution | **PV** | resolveEdges + receiver inference full source; 6-tier model with confidence; dedicated suites incl. property tests. |
| Dependency graph construction | **PV\*** | Patch construction PV (patch-builder). Graph *storage* (Arango collections/indexes) DISPROVEN present → ID (and per directive, replaced by estate storage, §d). |
| Callers / callees | **PV\*** | Commands + traversal client-side (tree-walk/type-walk over /v1/expand); FakeBackend encodes read semantics. Real-backend ranking/paging behaviour UNKNOWN → verify against fixtures, not the live backend. |
| Impact analysis | **PV\*** | Client traversal + risk semantics in-repo (impact/, risk-semantics.ts, impact-schema tests, JSON baseline fixture). Optional LLM leaf classification exists upstream — **excluded** from deterministic parity (generative in a deterministic path violates estate doctrine). |
| Execution tracing | **Split verdict** | `ix trace` is *structural* flow tracing over the static graph (client source, PV). **Runtime** execution tracing/instrumentation: **DISPROVEN present** anywhere in the repo — if the directive means runtime traces, that is new, independently designed functionality and must be labelled as such. |
| Architectural decomposition | **ID** (output shape PV) | Subsystem detection/scoring is backend-side (`/v1/subsystems`, `/score`, `/map` — no algorithm in repo). Client has hierarchy/explain/render only. The decomposition algorithm must be designed by us; only output shapes are checkable against tests/fixtures. |
| Revision history | **ID** (contract PV) | `/v1/revisions/current`, `/v1/provenance/{id}`, patch store, `ix history` rendering — all contract/client. The revision model itself (how patches compose into revisions) is backend-internal → ID. |
| Structural diffing | **PV\*** | `ix diff` client logic + context-diff in-repo; depends on the ID revision model underneath. Diff *presentation/semantics over two patch sets* is PV if we define revisions as patch ranges. |
| Deterministic explanations | **PV\*** | explain pipeline is largely client-side deterministic code (explain/facts.ts, flow-semantics, hierarchy-semantics, BM25-over-facts, importance ranking). Upstream also has LLM tiers (llm-tier2..5 tests) — those are **not** deterministic and are excluded; the deterministic core is PV. |
| Compact agent-oriented query output | **PV** | llm-format spec (1,103 lines) + renderers + render-parity snapshots give byte-level oracles. The single most parity-verifiable surface in the product. |

**Hard line:** nothing in the ID rows may ever be reported as "upstream parity". The honest claim available is *contract compatibility* (same patch schema, same API shapes, same output formats) with *independent implementation* of storage, decomposition, and revision internals.

---

## (d) Rust implementation plan — estate primitives first, no Node/Docker/ArangoDB

### Reuse before building (checked against `~/workspace/organelles/crates/` + registry)
- **ref-graph-store (org-033, ~1.7k LOC)** — typed triple store, ternary State on every assertion, temporal validity, sha256 content ids, rusqlite bundled SQLite backend. **This is the ArangoDB replacement.** Ix edge predicates map onto its open predicate vocabulary; Ix node kinds onto classes. Its doctrine (no bare facts, no invented edges, exact-depth traversal) is stricter than upstream's and compatible.
- **ref-code-graph-parse (org-038, ~1.2k LOC)** — syn-based Rust-only parser emitting the same graph shape (symbols, call/import/ownership edges, Proven/Claimed resolution honesty). Reuse for the Rust language lane and as the node-id/provenance convention reference; it explicitly does **not** cover other languages (stated limit) — tree-sitter is still required for polyglot parity.
- **trufflepig** (`~/workspace/bin/trufflepig`, GPLv3 — subprocess only, never linked) — existing estate symbol/text search over repos + git history. Serves as (i) the `ix text`/search fallback comparator and (ii) an independent differential oracle for symbol extraction on Rust/TS/C#/PHP. Its index is *not* a call graph — do not present it as one.
- **Hypertimeline** (`state-2026-11-18.sqlite`, 15.6 GB, graph_nodes/graph_edges/assertions/timestamps tables, FTS5) — the integration target for provenance/historical structural change (directive §7), via indexed writes of revision events; not the hot query store for per-repo graphs (per-repo SQLite via ref-graph-store keeps repos independently deployable).
- **organelle-host / organelle-manifest / organelle-typed** — capability manifests and typed I/O contracts for the extracted organelles. **organelle-equivalence** — the behavioural-equivalence harness: the natural home for upstream-derived compatibility tests (golden patch fixtures in, graph assertions out). **ref-file-cas** (content-addressed file store) for source/chunk storage by hash; **ref-ledger-append + proof-ledger wsign** for signed verification receipts; **ref-credential-broker / ref-epistemic-gate / ref-evidence-gate** for authority/ternary gating where Agent 4 wires MCP surfaces. **surface-mcp** for MCP exposure instead of a new MCP stack.
- GO-50 LOCK is **not** modified (D1 countersign respected); Ix predicates (CALLS/IMPORTS/…) are a domain vocabulary layered over ref-graph-store's open predicates, not an ontology change.

### New Rust crates (two canonical pipelines per directive, shared organelles)
1. **`ix-parse` (source parsing organelle)** — tree-sitter via Rust bindings (`tree-sitter` crate + per-language grammar crates; the same grammar versions pinned in extractor-output.json where Rust crates exist). Port `queries.ts` S-expression query sets mechanically — they are data, not code. Output: `FileParseResult` equivalent (entities, chunks, relationships, imports, unresolved calls). Grammar gaps (any language without a maintained Rust grammar crate) are reported as UNKNOWN-coverage, never silently dropped — mirror upstream's `grammarStatus()`.
2. **`ix-symbols` (symbol indexing organelle)** — FileSummary/global resolution index + `resolveEdges` port with the 6-tier confidence model and receiver inference; pure functions over parse results, property-testable against upstream's fast-check suites re-expressed as fixtures.
3. **`ix-patch` (structural graph organelle, write side)** — patch builder producing byte-stable `GraphPatchPayload` JSON identical in shape to schema.ts (same node kinds, predicates, id derivation, extractor versioning rule: extractor bump ⇒ full re-ingest). This is the wire-compat seam: a Rust patch must be indistinguishable from a TS patch to any consumer of the contract.
4. **`ix-store` (structural graph organelle, storage)** — composition over ref-graph-store/SQLite: patch commit (idempotent by patchId, tombstone deletes, orphan sweep, replaces[] handling), source-hash registry, revision log (append-only patch ranges = revisions — our ID design, labelled as such), provenance by entity. No Arango, no Docker, no server required: embedded-first, optional HTTP surface later by Agent 4.
5. **`ix-index` (incremental indexing organelle)** — discovery (git ls-files parity), mtime+SHA-256 skip, baseline persisted only on clean runs, dependent re-resolution. Filesystem walking + hashing are native/deterministic ops — no LLM anywhere in this path (estate Computers-First rule).
6. **Decomposition (ID, ours)** — subsystem detection over the stored graph (community detection over CALLS/IMPORTS/CONTAINS with deterministic tie-breaking), output shaped to the `/v1/subsystems` contract. Labelled independently designed in every surface.

### Sequencing (Agent-3 slice)
P1 ix-patch schema + golden-fixture harness (equivalence vs patchBuilder.golden snapshot) → P2 ix-parse for the estate's working languages first (Rust via ref-code-graph-parse reuse + tree-sitter; TS/JS, Python, Go next — estate repo reality) with per-language query-test fixtures → P3 ix-symbols resolution → P4 ix-store + ix-index → P5 callers/callees/impact/traversal over the store (shared with Agent 4) → P6 decomposition + revision/diff.

---

## (e) Executable acceptance predicates for the port

Each predicate is a command whose exit status decides it. "Upstream fixture" = files already in the cloned repo.

1. **Patch golden parity:** run Rust `ix-patch` over `core-ingestion/test-fixtures/mini-repo` + `scala-repo` inputs; canonical-JSON diff against `patchBuilder.golden.test.ts.snap`-derived expected ops = empty (node kinds, predicates, ids, attrs). *Decides: patch-schema parity (PV claim).*
2. **Parse extraction parity:** for each ported language L, run Rust parse over upstream's per-language query-test fixture inputs; extracted (kind, name, span) sets equal the sets asserted in `core-ingestion/src/__tests__/queries.<L>.test.ts`. Any language failing or unported is listed UNKNOWN-coverage in the release manifest — predicate fails if an unlisted language silently yields empty output.
3. **Resolution parity:** resolveEdges fixture corpus (incl. python-imports, rust-paths, heritage, scope cases from upstream tests, converted to JSON fixtures) → Rust resolver emits identical (src, dst, predicate, tier) edge sets; unresolved calls appear in `unresolved_calls`, never dropped.
4. **Incremental correctness:** map a fixture repo; re-map unchanged → 0 patches, 0 re-parses (counter assertion). Touch one file → patch set touches exactly that file + its `findDependents` closure. Baseline file exists **iff** previous run was clean (inject a failing file → baseline absent).
5. **Idempotence & tombstones:** commit the same patch twice → graph assertion count unchanged, second commit reports already-applied. Commit a deletion patch → node + incident edges gone, revision log records the tombstone.
6. **Bounded answers:** `depends`/`trace` on a synthetic deep graph stop at depth 3 / 100 nodes and emit `truncated=`/`depth_limited=`; `read` caps at 400 lines with a `next=` target. (Contract predicates from how-it-works.md.)
7. **llm-format byte parity:** for the shared query fixture set, `--format llm` output byte-equals the format rules in docs/llm-format.md (8-char ids, dropped nulls, quoting) as checked by golden files generated from the spec examples + CLI render-parity snapshots.
8. **No forbidden dependencies:** `cargo tree` of every shipped crate contains no Node/Docker/Arango client; binaries run with Docker absent and network disabled (loopback-only test) — map+query a fixture repo end-to-end offline.
9. **Estate integration (directive §7, Agent-3 half):** index one real estate repo (e.g. `~/workspace/organelles`) → stats predicate: files parsed = `git ls-files` count of supported extensions; every CALLS edge's endpoints exist as nodes; provenance query for a chosen symbol returns its revision chain; revision events for the run are present in the hypertimeline-side export.
10. **Receipt:** the verification run emits a signed receipt (proof-ledger wsign) over the test log + fixture hashes; receipt verifies. No benchmark numbers are claimed anywhere that were not produced by this run on this machine.

**Explicit non-predicates (cannot be acceptance criteria):** behavioural identity with the real memory-layer backend (source undistributed — unknowable), subsystem-decomposition identity with upstream (algorithm undistributed), semantic-search parity (`/v1/search/semantic` internals undistributed). These ship as independently designed, contract-shaped implementations or not at all.

---

## Bottom line for the parent

- The directive's principal blocker is real but bounded: **only the memory-layer tier is undistributed** (PROVEN, three in-repo statements). Ingestion, resolution, CLI, MCP and the llm format are full source with executable oracles.
- Strongest parity assets: `queries.ts` (data-portable), `schema.ts` (the patch contract), golden snapshots, FakeBackend semantics, llm-format spec.
- Estate reuse is unusually direct: ref-graph-store replaces ArangoDB, ref-code-graph-parse covers Rust parsing, organelle-equivalence hosts compat tests, trufflepig is a differential oracle (GPL: subprocess only).
- Two labelling traps flagged for all four agents: (1) upstream "trace" = static flow tracing, not runtime execution tracing; (2) upstream token-savings figures (30–99.7%) are internal/unpublished — never quote as benchmarks.
