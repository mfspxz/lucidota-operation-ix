# OPERATION IX — Agent 4: Ix Surface & Lucidota Integration Plan

Phase 1 deliverable (surface + integration layer). Agent 3 owns the core
(parsing/indexing/graph); this plan covers everything an agent or human touches:
the public contract upstream actually exposes, the estate surface Ix-RS must
plug into without duplicating, the Ix-RS CLI/REST/MCP design, the Lucidota
integration points, and the benchmark plan.

**Upstream pin:** `ix-infrastructure/Ix @ 80c278e194a457a9c6730fe9d895f4c8f8fa4591`
(cloned to `~/workspace/operation-ix/ix-surface`, HEAD verified = pin).
**Backend status:** the Ix Memory Layer backend is *undistributed* (released
Docker image only, `ghcr.io/ix-infrastructure/ix-memory-layer`; CLAUDE.md:
"the backend is NOT in this repo"). Everything in §1 about backend *behaviour*
is therefore client-side evidence only. Verdict discipline throughout:
PROVEN = primary source in the pinned repo or measured this phase;
UNKNOWN = not determinable from public sources; DISPROVEN = contradicted by
a primary source.

---

## 1. The upstream public interface contract (extracted, with evidence)

### 1.1 Shape of the product

Three clients read one graph (docs-site `concepts/how-it-works.md`): the `ix`
CLI, `ix mcp` (stdio MCP server), and Compass (browser visualizer, port 8080).
All three talk to one HTTP API on `127.0.0.1:8090` backed by ArangoDB 3.12
(Compose-network only, no host port). The CLI parses locally (tree-sitter,
27 languages — `core-ingestion/`, language list in
`docs-site/.../reference/languages.md`) and commits graph patches to the
backend; there is no server-side ingest endpoint (§1.4).

### 1.2 CLI command set — PROVEN

Authoritative source: `ix-cli/src/cli/register/commands.ts` (`OSS_COMMANDS`,
the single manifest from which the command table, registration and root help
are all built), cross-checked against docs-site `reference/commands.md` and
`skills/ix/references/commands.md`. 44 manifest entries, 47 top-level names
(three entries register two names each):

| Group | Commands (names as registered) |
|---|---|
| Start-here composites | `overview <target>`, `explain <symbol>`, `impact <target>`, `context [target]`, `rank`, `inventory`, `around <target>` |
| Find & read | `search <term>`, `locate <symbol>`, `text <term>`, `read <target>`, `entity <id>` |
| Relationships | `callers`, `callees`, `overrides` (alias `implementations`), `trace`, `contains`, `imports`, `imported-by`, `depends` |
| History & change | `history <target>`, `diff <from> <to>`, `conflicts`, `patches` |
| Architecture | `smells`, `subsystems [target]`, `stats` |
| Build the graph | `map [path]`, `watch`, `ingest [path]` (`--github owner/repo`, `--exclude <glob>`, `.ixignore`) |
| Setup & health | `status`, `doctor`, `verify`, `capabilities`, `docker start/stop/restart/status/logs`, `view`, `mcp` (+`install`/`doctor`), `install`, `config show/get/set/prune`, `savings` (+`reset`), `help [topic]`, `upgrade`, `reset`, `hook` (editor/hook entry points, help-hidden) |
| Deprecated | `query` ("returns oversized, low-signal answers"), `init` (replaced by `map .`) |
| OSS fallbacks (not in the manifest) | `note`, `session` — registered by `register/oss-fallbacks.ts` only when Pro is absent (CLAUDE.md) |

**Ix Pro commands** (closed; print `The '<name>' command requires Ix Pro.`
without it): `plan`, `task`, `tasks`, `workflow`, `decide`, `decisions`,
`goal`, `truth`, `bug`, `briefing`. The OSS↔Pro boundary is derived at
runtime by diffing registrations, not declared (CLAUDE.md gotcha).

**Flags — PROVEN.** Every flag of every OSS command is tabulated in
`skills/ix/references/flags.md` (1,082 lines), *generated* from the registered
command tree by `ix-cli/scripts/dump-cli-surface.mjs` (the file's own header:
the previous hand-written docs covered 27 of 76 implemented flags, #575).
The shared query-command flag block is:

`--format text|json|llm` (default `text`), `--pretty`, `--quiet` (drops
headers/hints, keeps `shown=`/`total=`/`truncated=`), `--fields <list>`
(field projection in caller order), `--limit <n>`, `--path <substr>`
(case-insensitive substring, `\`=`/`), `--kind <kind>`, `--pick <n>`,
`--strict`, `--all`, `--as-of/--as-of-rev <rev>`, `--include-tests`,
`--tests-only`. Notable per-command flags: `context` adds `--max-tokens`
(default 3000, converted at 2.14 chars/token), `--max-entities` (50),
`--max-relationships` (100), `--max-evidence` (25), `--from-issue <file>`,
`--lean`, `--save/--resume/--diff <id>` (persisted investigations);
`search` adds `--semantic` (embedding search) and `--language`;
`depends`/`trace` are bounded at depth 3 / 100 nodes by default;
`read` caps at 400 lines with a `next=` paging target; `savings` adds
`--detail` and `--model opus|sonnet|haiku|gpt-4o`.

**Configuration — PROVEN** (docs-site `reference/configuration.md`):
`~/.ix/config.yaml` via `ix config`; env overrides `IX_FORMAT`, `IX_HOME`,
`IX_TOKEN`, `IX_ENDPOINT`, `IX_MCP_SUBPROCESS=1`, plus a large documented
family of commit/parse/stitch tuning variables (`IX_PARSE_BUDGET_MS`,
`IX_COMMIT_*`, `IX_STITCH_*`, `IX_PATCH_ACTOR`, …). Local backend is
unauthenticated on localhost by default; an opt-in bearer token
(`ix docker start --local-token`) is stored in `~/.ix` and never sent to a
non-local endpoint.

### 1.3 MCP surface — PROVEN

Source: docs-site `integrations/mcp.md` + flags.md MCP section. `ix mcp` is a
stdio MCP server, registered with clients as server name **`ix-memory`** via
`ix mcp install` (hosts: claude, codex, cursor, vscode, gemini, openclaw,
opencode; `--host`, `--dry-run`, `--force`; `ix mcp doctor` checks/repairs
registrations). Default toolset (`--tools=core`) is exactly **five tools**:

| Tool | Question it answers | Key arguments (from docs) |
|---|---|---|
| `ix_context` | Where do I start on this target/issue? Ranked evidence with `path:lines` | target, or `issue=<text>` |
| `ix_search` | Which definition does this name mean? | term, kind |
| `ix_neighbors` | Callers/callees/imports/importers/overrides, picked by `relation` | `symbol`, `relation` ∈ {callers, callees, imports, imported_by, overrides} |
| `ix_impact` | What does a change to this reach? | symbol/target |
| `ix_read` | Source of a symbol by name, or a line range | target |

`--tools=all` advertises the full OSS catalog (25 tools named in the docs:
the 5 core plus `ix_health`, `ix_text`, `ix_locate`, `ix_overview`,
`ix_explain`, `ix_map`, `ix_diff`, `ix_callers`, `ix_callees`,
`ix_imported_by`, `ix_imports`, `ix_overrides`, `ix_depends`, `ix_trace`,
`ix_rank`, `ix_inventory`, `ix_smells`, `ix_stats`, `ix_subsystems`,
`ix_history`, `ix_ingest`; flags.md describes the all-set as 26 tools, so
one tool is unnamed in the docs — UNKNOWN which). Behavioural contract: the
server sends `instructions` at `initialize` (when to prefer Ix over
Grep/Read, which tool first); hints and `next` records are phrased as tool
calls with arguments, never CLI flags; core tools answer in the `llm` format
(§1.5); `IX_MCP_SUBPROCESS=1` isolates each call in its own process.

### 1.4 REST / HTTP API — PROVEN as a client-side contract

Source: `docs/api/openapi.yaml` (52 `/v1` paths, 56 operations) and
`docs/api/README.md` (937 lines), the latter *hand-written from the client
source* and kept honest by `ix-cli/scripts/check-api-parity.mjs` (OpenAPI
paths/methods must match what the client calls, both directions) plus an e2e
existence check against the pinned backend image. Areas:

- Health/meta: `GET /v1/health` (`{status, schema_version: 3,
  release_version}`), `GET /v1/capabilities` (`{proFeaturesEnabled}` —
  absent field means *unknown*, not false).
- QA: `POST /v1/context` `{query, asOfRev?, depth?}` → `StructuredContext`
  (claims, conflicts, decisions, intents, supporting subgraph).
- Ingestion support (ingest itself is client-side parse + patch commit):
  `POST /v1/map`, `POST /v1/source-hashes`, `GET /v1/source-hashes/exists`,
  `POST /v1/stitch` (cross-repo provides/consumes join → cross-repo IMPORTS
  edges, with documented client-side admission control).
- Search & discovery: `POST /v1/search`, `POST /v1/search/semantic`,
  `POST /v1/list`.
- Entities & traversal: `GET /v1/entity/{id}`, `POST /v1/nodes`,
  `GET /v1/resolve-prefix/{prefix}` (accepts the 8-char short ids of §1.5),
  `POST /v1/expand`, `POST /v1/degree`, `POST /v1/expand-by-name`.
- Patches & provenance: `POST /v1/patch`, `POST /v1/patches/batch`,
  `POST /v1/patches/bulk`, `GET /v1/patches`, `GET /v1/patches/{id}`,
  `GET /v1/revisions/current`, `GET /v1/provenance/{entityId}`.
- Analysis: `POST /v1/diff`, `GET /v1/conflicts`, `POST /v1/smells`,
  `POST /v1/subsystems`, `POST /v1/subsystems/score`,
  `POST /v1/subsystems/map`, `GET /v1/stats`, `GET /v1/savings`
  (+ session/lifetime scopes, `DELETE /v1/savings`).
- Planning artifacts (Pro-adjacent): `/v1/truth`, `/v1/decide`,
  `/v1/decisions`.
- Notes & sessions (OSS fallbacks): `/v1/note(s)`, `/v1/note/{id}`,
  `/supersede`, `/retract`, `/v1/session(s)`, `/join`, `/pin`, `/notes`.
- Reset (dangerous, global by default): `/v1/reset`, `/reset/async`,
  `/reset/status/{opId}`, `/reset/code`, `/reset/workspace`.

Scoping: optional `workspace_id` / `system_id` in body/query; the Compass
proxy stamps `x-ix-workspace` / `x-ix-system` headers as fallback. Errors,
timeouts and versioning are specified in README §8–10 (client's expected
schema version mismatch forces a clean re-ingest). **Response shapes are
described from the client's side only** — the README states this explicitly;
backend-internal behaviour (ranking, BM25/embedding internals, AQL) is
UNKNOWN and not parity-claimable.

### 1.5 Output formats — PROVEN, and the part worth copying verbatim

`--format text|json|llm` on every query command; resolution order: flag →
`IX_FORMAT` → config `format` → `text`. JSON is single-line when piped.
The **`llm` format** is fully specified in `docs/llm-format.md` (1,103 lines)
and is the estate-relevant artifact:

- One record per line, no nesting; tabular rows = leading record-kind token
  + space-separated `key=value`; values with space/`=`/`"`/`\`/controls are
  double-quoted with backslash escapes, so a record never spans lines.
- Null/empty/default fields are omitted. Opaque ids are truncated to 8
  chars (accepted back by `/v1/resolve-prefix`); slugs/prefixed ids stay
  whole. Search/edge rows omit `id=` unless it is the only disambiguator.
- Every bounded answer self-reports: `shown=` / `total=` / `truncated=true`
  / `depth_limited=true` / `next=<target>` paging records.
- Errors are data: `error code=<slug> message="..."` in-format, with a
  stable exit-code contract — 0 results (incl. answered ambiguity with a
  printed `ambiguous_target` notice), 2 ambiguous under `--strict`,
  3 `unresolved_target`, 4 `workspace_not_mapped`, 1 other; JSON form
  `{"error": slug, "message": ..., "next": ...}`.
- Ambiguity is a first-class, deterministic protocol: candidates ranked
  (exact > qualified-segment > snake/camel-normalized > prefix/suffix >
  edit-distance ≤2), dealt round-robin by file, numbered stably so
  `--pick <n>` means the same thing every run; `--all` answers every
  candidate (≤25) with per-row `candidate=` attribution.
- Misses explain themselves: `reason=file_not_in_graph |
  symbol_file_not_indexed | symbol_not_extracted | symbol_not_in_source`,
  plus `didYouMean` (≤5 `{name, kind, path, line}`).
- Measured size claim (upstream's own measurement, in
  `concepts/output-formats.md`): `llm` context output ≈ 1/9 the bytes of
  the same answer in `json`; `llm-format.md` header says 2–4× vs json on
  tree/table output generally. Token conversion measured by upstream:
  cl100k ≈ 3.7 chars/token on llm output, 2.7 on JSON.
- `ix savings` is the built-in token-savings ledger: it reports tokens saved
  vs reading files directly, per session and lifetime, `--detail` per
  command, priced by `--model`. This is the benchmark contract §5 mirrors.

### 1.6 Verdicts on the contract as a whole

| Claim | Verdict | Basis |
|---|---|---|
| CLI command/flag surface above is complete for OSS @ pin | PROVEN | `commands.ts` manifest + generated flags.md + doc-parity CI scripts in-repo |
| MCP default toolset = 5 tools, all-set ≈ 26 | PROVEN | mcp.md + flags.md |
| REST surface = 52 `/v1` paths as listed | PROVEN (client-side) | openapi.yaml + parity-checked README |
| Backend ranking/answer internals match the docs' implications | UNKNOWN | Backend undistributed; README disclaims shape-checking |
| `ix query` is the primary QA path | DISPROVEN | Deprecated in commands.md; targeted commands replace it |
| MCP advertises every tool by default | DISPROVEN | Default is the 5-tool core set |
| Semantic search exists in OSS | PROVEN (surface) | `search --semantic`, `POST /v1/search/semantic`; embedding model/backend internals UNKNOWN |
| Compass internals | UNKNOWN (out of scope) | SPA ships only via `ix upgrade`; not in repo |

Public-issue corroboration (GitHub API, 2026-11-27): repo 1,255 stars,
106 forks, 90 open issues, Apache-2.0. Open proposals confirm the llm
format is actively token-audited ("ix context llm output spends tokens on
zero header fields…", "callers and imported-by rows print the file path
twice in llm output") and that plugin consumers depend on "the JSON fields
and MCP result names … not only commands and flags" — i.e. the surface
contract in §1.2–1.5 is load-bearing for third parties, so Ix-RS parity
targets must include field names, not just command names.

---

## 2. The estate surface today — what already exposes structural queries

Registry: `~/workspace/capability-registry/registry.jsonl` (136 entries);
crates: `~/workspace/organelles/crates/`; MCP servers: `~/workspace/mcp-servers/`.

| Estate component | What it actually exposes | Structural code queries? |
|---|---|---|
| **surface-mcp** (organelle, installed) | Generates one MCP tool per `codon.op` from organelle manifests routed through organelle-host / `TypedDispatcher::typed_manifests()`; serves JSON-RPC 2.0 on stdio; strips caller capability claims, honours host-issued grants only. Tool names are `{organelle-name}.{op}`. | It is the *projection layer* — whatever organelles register becomes MCP tools automatically. |
| **surface-rest**, **surface-unix** (organelles, installed) | Same manifest→surface projection over REST and Unix-socket transports. | Same — projection, not content. |
| **organelle-manifest / organelle-host / organelle-typed** (installed) | Manifest schema v1 (name, 2-char codon, version, contracts = op + JSON-Schema input, authority/mutation class, receipt policy), fail-closed validation at registration; host owns registry, routes, receipts, write roots, default-deny egress. | The contract system Ix-RS ops must be declared in. |
| **ref-code-graph-parse** (codon `cg`, installed) | Rust-only (syn-based) parse: node ids `kind:crate:module:name`, `enclosing_functions` compatibility op (built so wreck-graph could drop tree-sitter). | Partial: definitions/containment for **Rust only**; no cross-language symbols, no callers/callees/impact surface. Agent 3's audit owns its reuse decision. |
| **ref-graph-store** (codon `gs`, installed) | Assertion graph store (SQLite + in-memory backends): `declare_node`, `assert`, `get`, `lookup`, `neighbors`, `traverse` (bounded, exact depth), temporal `at_ms` filtering; every assertion carries ternary state (`proven/claimed/unknown`) + provenance. | Generic graph substrate — a candidate Ix-RS graph backend, not a code graph itself. |
| **trufflepig** (`~/workspace/bin/trufflepig` v0.1.0 pre-alpha, GPLv3 — subprocess only, never linked) | Per-repo index; text search and `sym:` symbol search (Rust, TS/JS, C#, PHP, Luau, DreamMaker); one ranked page under a 600-token (`o200k_base`) budget; stable handles + `show <handle>` (source verified against disk bytes); `hist`/`since`/`diff`/`blame` over local git objects. Skill: `~/workspace/custom-skills/local-trufflepig/SKILL.md`. | The current agent code-search tool. Text+symbol *search* only — no callers/callees/depends/impact, no persistent cross-repo graph. Measured performance §5.1 is poor on this VM. |
| **mcp-servers/graph** (Python, `graph` v0.2.0) | 15 MCP tools: `entity.get`, `relationship.get`, `path.find`, `observation.record`, `temporal.query`, `provenance.trace`, `contradictions.find`, `relation.assert_typed`, `relation.query_typed`, `hunch.*` (propose/investigate/resolve/get/metrics), `sql.raw`. | No — this is the *knowledge/entity* graph (people, cases, hunches) over the hypertimeline store, not source code. Name collision risk with "graph" queries only. |
| **mcp-servers/** (other Python servers + `-rs` ports) | filesystem, github, governor, receipt, shell, web, exchange, experiment-desk, failure-shape, project-shape, owntracks. | No code-structure surface. `governor` (factory scheduling/leases) and `receipt` are integration points (§4), not query surfaces. |
| **full-take-graph-v4** (registry: proven) | SQLite nodes/edges/receipts graph with merge-seal recompute — built for document/URL corpora. | Document graph, not code. |
| **capreg-serve** (reachable) | Capability registry over Unix socket: `/health`, `/list`, `/query?term=`, `/audit`. | Discovery of *capabilities*, not code. |
| **ref-ontology-terms** (crate present) | Ontology term handling against the estate ontology files. | The validation hook for §4.3. |

**Gap statement (PROVEN from the inventories above):** nothing in the estate
today answers *callers / callees / depends / impact / contains* over a
persistent, multi-language code graph, and nothing exposes code structure
through surface-mcp. Trufflepig is the closest surface and it is search-only,
per-repo, and (measured, §5.1) slow to index on this VM. That gap is exactly
Ix-RS's mandate — and it means Ix-RS duplicates *no* existing organelle if it
is built as parse/index/graph organelles behind the existing surfaces.

### 2.1 Where Ix-RS plugs in (no new surface machinery)

1. **MCP:** Ix-RS registers its manifests with organelle-host; surface-mcp
   projects one tool per op automatically. Building a bespoke Ix MCP server
   (the upstream `ix mcp` shape) is DISPROVEN as an estate design — it would
   duplicate surface-mcp and bypass its grant-stripping boundary.
2. **REST:** if a REST surface is needed, surface-rest projects the same
   manifests. No hand-written HTTP layer.
3. **CLI:** one thin native binary (`ixrs`, §3.1) that calls the organelles
   in-process (or via surface-unix) and renders the §3.3 format. The CLI is
   a renderer + resolver, not a second query engine.
4. **Storage:** Agent 3's call, but the surface constraint is recorded here:
   ref-graph-store (SQLite, ternary state + provenance per assertion) and
   ref-file-cas / ref-kv-store already satisfy "no ArangoDB, no Docker"
   (directive §4) — the surface design assumes whichever Agent 3 picks is
   behind the organelle contracts, so the surface never names a database.
5. **Search fallback:** trufflepig stays the text/`sym:` fallback inside
   `ixrs text` / miss-explanation paths (subprocess, GPL-clean), exactly as
   upstream falls back to ripgrep. It is not the graph.

---

## 3. Ix-RS surface design

### 3.1 CLI — `ixrs`

Parity rule: every OSS command in §1.2 that is answerable from the Ix-RS
graph gets the same name, same positional shape, and same shared flags
(`--format/--pretty/--quiet/--fields/--limit/--path/--kind/--pick/--strict/
--all/--as-of`), so upstream-derived compatibility tests and agent habits
transfer. Estate deltas are additive and marked ◆.

| Group | Ix-RS commands | Notes |
|---|---|---|
| Composites | `overview`, `explain`, `impact`, `context`, `rank`, `inventory`, `around` | `context` keeps the token budget contract (default 3000, `--max-tokens/--max-entities/--max-relationships/--max-evidence`); `--from-issue` retained (BM25 over issue text is Agent 3's ranking problem; surface shape identical). |
| Find & read | `search` (`--semantic` only when an embedding backend is configured — otherwise the flag errors honestly, never silently degrades), `locate`, `text` (trufflepig/rg fallback), `read` (400-line cap + `next=`), `entity` | Miss protocol of §3.3 applies verbatim. |
| Relationships | `callers`, `callees`, `overrides`, `trace`, `contains`, `imports`, `imported-by`, `depends` | Depth/node caps with `truncated=`/`depth_limited=` reporting, defaults matching upstream (3 / 100). |
| History & change | `history`, `diff`, `conflicts`, `patches` | Backed by revisioned patch commits (§4.1) — every ingest is a patch with actor + receipt id ◆ (upstream has `IX_PATCH_ACTOR`; Ix-RS makes the actor a capability-checked identity, §4.2). |
| Architecture | `smells`, `subsystems`, `stats` | Scoring internals are Agent 3 / independently designed — labelled as such wherever upstream parity is claimed (backend undistributed). |
| Build | `map`, `watch`, `ingest` | `--github` via the existing github MCP/connector path, not a new credential. Per-workspace lock + coalesce semantics copied from upstream (a second run asks the holder for one more pass and exits 0 with `{"coalesced": true}` in json). |
| Setup & health | `status`, `doctor`, `verify`, `capabilities`, `config show/get/set/prune`, `savings` (+`reset`), `help`, ◆`receipt <id>` | `capabilities` must report, in json: version, organelle codons registered, embedding backend present/absent, hypertimeline link present/absent — plugins read this instead of probing (upstream issue: "Give plugins a cheap way to ask what the installed CLI supports"). No `docker` group (no Docker dependency, directive §4); no global `reset` — reset is per-workspace only, deliberately breaking upstream's global-reset semantics (safety; recorded as an intentional divergence). |
| Not ported | `query` (deprecated upstream), `init`, Pro commands, `view`/Compass (UNKNOWN internals; a visualizer is not on the critical path), `note`/`session` fallbacks (estate already has hunch/observation tools on the graph MCP server — duplicating them in Ix-RS would collide) | Each exclusion is a decision, recorded here, not an omission. |

### 3.2 MCP — organelle ops behind surface-mcp

Ix-RS registers three surface-facing organelles (names/codons provisional,
2-char codon rule from organelle-manifest; final allocation is Agent 3 /
host-registry business — the *ops* are this plan's contract):

**`ix-query` (codon `iq`)** — read-only, MutationClass::ReadOnly, receipt
policy: none per call (high volume), aggregate counters feed `savings`.

| Op | Input schema (required *) | Answers |
|---|---|---|
| `context` | `target*` \| `issue*`, `max_tokens`, `max_entities`, `max_relationships`, `depth`, `as_of_rev` | Bounded context bundle (the `ix_context` parity tool) |
| `search` | `term*`, `kind`, `language`, `path`, `limit`, `as_of_rev`, `semantic` | Ranked definitions (parity `ix_search`) |
| `neighbors` | `symbol*`, `relation*` ∈ callers/callees/imports/imported_by/overrides/contains, `path`, `kind`, `pick`, `all`, `limit`, `offset` | One-hop edges (parity `ix_neighbors`) |
| `impact` | `target*`, `depth`, `all`, `pick` | Bounded transitive reach (parity `ix_impact`) |
| `read` | `target*`, `range`, `all` | Source by symbol or `path:lines`, 400-line cap + `next` (parity `ix_read`) |
| `locate` | `symbol*`, `kind`, `path` | Definition + miss protocol |
| `overview` / `explain` | `target*` | Structural summary / what-it-touches |
| `traverse` | `symbol*`, `mode*` ∈ depends/trace, `depth`, `cap` | Multi-hop walks with truncation reporting |
| `rank` / `inventory` | `by`, `kind`, `path`, `top` / `limit` | Weight ranking / scoped enumeration |
| `history` / `diff` | `target*` / `from*`, `to*`, `summary` | Revision history / structural diff |
| `smells` / `subsystems` / `stats` / `conflicts` | scoped filters | Analysis reads |
| `health` | — | Graph freshness: last index run id, rev, per-workspace staleness (parity `ix_health`) |

**`ix-index` (codon `ii`)** — MutationClass::Write, capability-gated
(§4.2): ops `map {path*}`, `ingest {path*|github*}`, `verify {paths}`.
Every successful `map`/`ingest` emits a Proof Ledger receipt (§4.2) and
returns its id in the result — the surface makes indexing *receipted by
construction*, which upstream does not do.

**`ix-savings` (codon `iv`)** — read-only: op `report {detail, model}`
returning the §5.4 counters (tokens emitted by `iq` ops vs modelled
read-the-files cost), so any MCP client can ask what the graph saved.

Tool naming note: surface-mcp generates `{organelle}.{op}` names
(`ix-query.context`, …), not upstream's `ix_context`. That is the estate
convention and wins; the *schemas and semantics* are the parity target, not
the tool-name strings. A compatibility alias layer is explicitly NOT
proposed (two names for one op is how surfaces rot).

All `iq` ops return the §3.3 record format as their text content (surface-mcp
already wraps outputs as canonical JSON text content; the op payload carries
both `records` (llm-format lines) and `json` (the same answer as one JSON
document) so MCP clients pick their poison — mirroring upstream, whose MCP
core tools answer in llm format).

### 3.3 Compact agent-oriented output format — adopt upstream `llm`, verbatim where possible

Ix-RS adopts the §1.5 wire format as its native agent format, named
`--format llm` for parity:

- Record grammar, quoting/escaping, field omission, 8-char short ids
  (resolvable via an `iq`-op `resolve {prefix}` — parity with
  `/v1/resolve-prefix`), `shown=/total=/truncated=/depth_limited=/next=`
  self-reporting, and the error/exit-code contract (0/2/3/4/1 with slugs
  `ambiguous_target`, `unresolved_target`, `workspace_not_mapped`) are
  copied **exactly** — they are specified in a public doc, battle-tested,
  and covered by upstream tests we can derive compatibility tests from.
- ◆ Estate additions, additive only: index-backed answers carry
  `rev=<n>` and `receipt=<ledger-id>` on the header record, so an agent can
  cite the exact graph revision and the signed run that produced it;
  `context` bundles carry `terms=` listing the GO-50 LOCK terms the bundle's
  claims are typed under (§4.3). Neither breaks an upstream-format parser:
  unknown fields are ignorable by construction of the format.
- `text` (human tables/trees) and `json` (one document, single-line when
  piped, full ids) formats exist with upstream's resolution order
  (flag → `IXRS_FORMAT` → config → `text`).
- Deterministic explanations (directive §4): every composite answer
  (`context`, `impact`, `overview`) ends with `why=` records naming the
  deterministic reason each top item ranked (edge counts, depth, kind
  boost) — no model-generated prose in the ranking path. Ranking internals
  beyond upstream's documented candidate ordering are *independently
  designed* and labelled as such (backend undistributed).

### 3.4 REST

No new REST contract is designed in this phase. If a non-MCP consumer needs
HTTP, surface-rest projects the §3.2 manifests; endpoint shapes then follow
the estate surface-rest convention, not upstream's `/v1/*`. Porting the
`/v1/*` shapes is recorded as UNKNOWN-value work: the only consumers of
`/v1/*` upstream are its own CLI and Compass, neither of which Ix-RS ships.

---

## 4. Lucidota integration points

### 4.1 Hypertimeline provenance for structural history

Store: `~/workspace/drive-archive-embed/work/state-2026-11-18.sqlite`
(tables include `sources`, `source_events`, `graph_nodes`, `graph_edges`,
`assertions`, `assertion_evidence`, `timestamps`, `receipts`).

- Each `ix-index` run registers as a **source** (repo path + upstream remote
  + HEAD commit) with one **source_event** per run (started/finished,
  files/nodes/edges counts, receipt id from §4.2).
- Structural history lands as graph data, not blobs: a symbol's
  `history`/`diff` answer is derived from revisioned patches in the Ix-RS
  store; the hypertimeline receives the *provenance spine* — node per
  (workspace, symbol-id) with `first_seen`/`last_seen` timestamps and edges
  `revised_in` → run event — so "when did this function appear / change /
  vanish, and which index run saw it" is answerable from the timeline
  without duplicating the whole code graph into it.
- Write path discipline: the query surface (`iq`) is read-only and never
  writes the timeline. Writes happen inside `ix-index` runs through the
  existing hypertimeline ingest conventions (same transaction/batching
  shape as other source ingests), so a crashed query can never corrupt
  provenance, and a failed index run writes a `failed` event, not silence.
- Meghan-Moug attribution landmine (standing memory rule) applies to any
  repo of uncertain ownership ingested estate-wide: provenance records the
  source as found; ownership claims stay UNKNOWN unless independently tied.

### 4.2 Proof Ledger receipts for index runs

- Every `ix-index` `map`/`ingest` run appends one ledger receipt via the
  estate's proven append path (~/ledger, `ledger.py`; organelle-side:
  ref-ledger-append / ref-hash-seal for hash-chained, Ed25519-signed
  records where the host requires them). Receipt payload: workspace id,
  repo path, git HEAD, upstream pin if the repo is an Ix/Peer2Peer fork,
  files indexed/skipped/failed (with skip reasons, upstream's
  `skipReasons` taxonomy: unchanged/emptyFile/unparsed/parseTimeout/
  skippedDirs/unreadable), nodes/edges added/removed, graph revision
  before→after, wall time, tool version. Content hash over the run manifest.
- The receipt id is returned by the op and stamped on every subsequent
  answer header (`receipt=` in §3.3) until a newer run supersedes it —
  any structural claim an agent makes can be walked back to a signed run.
- Authority boundary (directive §3, restated for this layer): an index
  receipt proves a run happened and what it saw; it authorizes nothing.
  Peer2Peer messages and Ix-RS outputs never grant execution — capability
  grants and leases stay with the factory governor (`mcp-servers/governor`)
  and ref-credential-broker / ref-lease-queue. `ix-index` write ops require
  a host-issued grant for the target workspace's write roots (surface-mcp /
  host already strip caller-claimed capabilities; Ix-RS inherits that).

### 4.3 Ontology validation against the countersigned GO-50 LOCK

The LOCK (`~/workspace/go50-lab/canonical/GO_ONTOLOGY_v1_LOCK.md`) is
**LOCKED — countersigned as canonical by the operator, Zachary Cameron,
2026-11-27** (file lines 6–10; §9 ratification CLOSED). Ix-RS validates
against it and never modifies it (directive §7).

- Mapping rule: every Ix-RS domain concept that crosses the surface
  (entity kinds in `search`/`inventory`, edge kinds in `neighbors`,
  claim types in `context` bundles) must name either (a) a LOCK board term
  (e.g. ENTITY, EVENT, CLAIM, EVIDENCE, SIGNAL, RELATIONSHIP, ARTIFACT —
  used only where the LOCK's own grammar seats them), or (b) a Domain-ring
  (≤25, LOCK §7) composition of board terms, recorded in an Ix-RS domain
  manifest — code-structure kinds (function, class, call, import) are
  Domain-ring terms, *not* new Global terms.
- Mechanical check, run in CI for the Ix-RS pipeline: extract the surface's
  kind/edge vocabularies from the organelle manifests; assert each resolves
  via ref-ontology-terms against the LOCK file + the Ix-RS domain manifest;
  fail closed on an unmapped term (same fail-closed posture as
  validate_manifest). The LOCK file is read-only input; its sha256 is
  pinned in the check so a changed LOCK fails the build loudly rather than
  silently re-validating against a moved target.
- Ternary discipline: `context` bundles type their claims as
  proven/disproven/unknown per estate doctrine (ref-graph-store assertion
  states are the same three); upstream's numeric "confidence scores"
  (output-formats.md) are NOT ported into claim typing — a score may ride
  along as a ranking field, but verdicts stay ternary.
- Open forks D2–D8 (slot1b decision sheet) stay open: this plan depends
  only on D1 (LOCK canonical), which the operator has closed. If D2's
  stack mapping later rules against the harness stack, the domain-manifest
  mechanism above is where Ix-RS adapts — the surface contract does not
  change.

---

## 5. Benchmark plan

Rules (directive §8 + estate doctrine): measured baselines only where
actually measured; everything else is a *planned* measurement with its
method stated. No invented numbers, no percentages without a denominator.
All runs disclose: machine (this VM: shared 1.5 CPU / 6 GB), corpus, tool
versions, cold/warm state. Release builds for any Rust numbers.

### 5.1 Measured this phase (baselines, 2026-11-27, this VM)

Corpus: the pinned Ix clone — `ix-cli/src` = 536 files, 7.1 MB TypeScript;
small sub-corpus `ix-cli/src/cli/register` = 9 files, 39,464 bytes.
Method: wall clock via shell timestamps around a single invocation;
output size in bytes.

| Measurement | Result | Verdict |
|---|---|---|
| trufflepig `index`, small corpus (9 files / 39 KB) | **33.2 s** wall, rc=0, coverage report clean (9/9 files, 0 parse failures) | MEASURED |
| trufflepig `index`, full `ix-cli/src` (536 files / 7.1 MB) | **did not complete within 60 s** (timeout kill, rc=124) | MEASURED (lower bound only) |
| trufflepig `search 'sym:registerOssCommands'`, small corpus (post-index) | **timed out**: 27.6 s, `{"error":"timed_out: query deadline expired"}`, rc=2 | MEASURED |
| `rg -n 'registerOssCommands'`, small corpus | 0.57 s, 1,721 bytes / 11 lines | MEASURED |
| `rg -n 'registerOssCommands'`, full `ix-cli/src` | 4.7 s, 8,783 bytes / 58 lines | MEASURED |

Caveats, stated once and applying to all five: single runs, cold caches,
shared-CPU VM under multi-agent load, trufflepig is v0.1.0 pre-alpha.
These numbers convict nothing about trufflepig on a quiet machine; they
are the honest *current-workflow baseline on the machine the factory
actually runs on*, which is the comparison that matters for §5.4.
Why trufflepig's index is slow (embedding step? startup? parse?) is
UNKNOWN — not investigated this phase.

### 5.2 Ingestion speed — PLANNED

Method: `ixrs map` (Agent 3's pipeline) on three fixed corpora — (a) the
pinned Ix clone (536-file TS corpus above, sha-pinned), (b) one mid-size
estate Rust workspace (organelles/, ~46 crates), (c) the full accessible
estate repo set (§7 of the directive: index every accessible repository —
the corpus list is enumerated and hashed before the run). Report files/s
and MB/s, cold (empty store) and warm (incremental re-map with 0, 1% and
10% of files touched), plus per-language breakdown. Comparator: the §5.1
trufflepig index numbers on identical corpora, re-measured in the same
session. Upstream comparator: upstream publishes `ix-cli/scripts/
bench-bm25-index.mjs`, `bench-startup.mjs`, `perf-gate.mjs` and a
ranking-eval harness (`scripts/ranking-eval/` with recorded result files)
— reuse their corpus/method shape where it transfers; upstream's own
recorded results are *their* numbers on *their* hardware and are never
quoted as Ix-RS expectations.

### 5.3 Query latency & memory — PLANNED

Method: a fixed query battery (the 25 MCP-catalog questions of §1.3, each
with a pinned target that exists in corpus (a)) run against `iq` ops via
surface-mcp and against `ixrs` CLI; 30 repetitions each, report p50/p95/
max wall latency, cold (first call after server start) separated from
warm. Memory: peak RSS of the surface-mcp host process during the battery
and during a full-corpus index, sampled from `/proc`. Storage: store size
on disk per corpus, reported as bytes/file and bytes/symbol. Comparators:
the same battery's questions answered by the current workflow (trufflepig
search + `show`, rg + read) where the question is answerable at all —
callers/impact questions are *unanswerable* by the current workflow, and
the plan records them as capability gaps, not as infinite latency.

### 5.4 Token savings — PLANNED (method fixed now, mirroring `ix savings`)

Upstream's model, adopted: for each battery question, savings =
(tokens of the naive workflow's evidence) − (tokens of the Ix-RS answer).
Naive workflow evidence = the files (or file sections) an agent would have
to read to answer without the graph, taken as the rg/trufflepig hit files'
relevant spans, counted with the same tokenizer throughout (state which:
cl100k; upstream's measured conversions — 3.7 chars/token llm, 2.7 JSON —
are the sanity check, not the counter). The `ix-savings` organelle (§3.2)
accumulates exactly these two counters per op in production, so the
benchmark is not a one-off: `ixrs savings --detail` reports it
continuously, per command, like upstream. First production numbers come
from the §5.3 battery; any number quoted before that run exists is
fabrication and will not be produced.

### 5.5 Sixteen-agent coordination throughput — PLANNED

Method: with Ix-RS live, run the FULL THROTTLE pool's real code-search
load for one production day against `iq` ops; measure (from host receipts)
queries/agent/hour, p95 latency under concurrent load, and contention
failures (lock coalesces on `ix-index`, grant denials). Comparator: the
same pool's preceding day on trufflepig/rg (from lane receipts where they
exist; where they don't, the honest verdict is UNKNOWN baseline, not a
reconstructed one). This is the directive §7 "sixteen-agent coordination
throughput" metric; it is measured last, on the integrated system, or
not at all.

### 5.6 Benchmark verdict summary

| Metric | State |
|---|---|
| Current-workflow baselines (trufflepig index/search, rg) | MEASURED this phase (§5.1, caveated) |
| Ix-RS ingestion speed / latency / memory / storage | PLANNED (§5.2–5.3) — no numbers exist yet |
| Token savings of Ix-RS answers | PLANNED (§5.4) — method fixed, counters designed into the surface |
| Coordination throughput | PLANNED (§5.5) — requires the integrated system |
| Upstream Ix performance | UNKNOWN — backend undistributed; only upstream's own harnesses/results exist, on their hardware |

---

## 6. Risks & open questions for the parent

1. **Codon allocation** for `iq`/`ii`/`iv` must be checked against the host
   registry before Agent 3 freezes manifests (2-char codons are a scarce,
   estate-wide namespace).
2. **surface-mcp output wrapping**: it emits canonical-JSON text content;
   §3.2's dual `records`+`json` payload needs one prototype call to confirm
   size behaviour on a 3,000-token context bundle (PLANNED, not measured).
3. **Semantic search**: upstream surface PROVEN, internals UNKNOWN. Ix-RS
   either wires the estate's existing embedding path (NVIDIA NIM per
   estate routing) behind `search --semantic` or ships without it;
   shipping a flag that silently degrades is prohibited by §3.1.
4. **Compass/visualizer**: out of scope this phase; if the operator wants
   a visual surface, that is a separate build against `iq` ops, not a port.
5. Nothing in this plan requires modifying the GO-50 LOCK, the Scram
   build, or any production repo. Ix-RS development belongs in the
   `tissuethotkaliyuga/Ix` fork's Rust pipeline per the directive.
