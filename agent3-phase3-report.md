# OPERATION IX — Agent 3, Phase 3 Report: ix-render (compact `llm` renderer, byte-parity)

**Assignment:** implement `ix-render` in the ix-rs workspace — entities/relations
from ix-parse rendered to upstream's compact `llm` format exactly per spec —
with a parity harness turning every upstream render snapshot into a test.
**Status: TEST-VERIFIED for the ported subset** (ladder 5/10 for this crate's
stated scope; execution-route caveat in the boundary section — read it).

---

## 1. Oracle locations (read as text; nothing executed in the upstream tree)

| Artefact | Path |
|---|---|
| Spec (1,103 lines) | `ix-upstream/docs/llm-format.md` |
| Wire primitives | `ix-upstream/ix-cli/src/cli/llm.ts` |
| Renderers | `ix-upstream/ix-cli/src/cli/render/{nodes,edges,text,diff,patches,conflicts}.ts` |
| Slicing / rows / shape | `ix-upstream/ix-cli/src/cli/output/{slice,rows}.ts`, `output-shape.ts` |
| Byte oracles | `ix-upstream/ix-cli/src/cli/__tests__/__snapshots__/render-parity.test.ts.snap` (83 entries; 29 are `--format llm`) |
| Oracle inputs | `ix-upstream/ix-cli/src/cli/__tests__/render-parity.test.ts` |
| Short-id cases | `ix-upstream/ix-cli/src/cli/__tests__/llm-short-ids.test.ts` |

Extraction: `ix-rs/tools/extract_render_snapshots.py` parses the vitest
snapshot mechanically (verified byte-wise: real newlines, plain inner quotes,
zero backslash escapes in the file — the tool refuses any escape it cannot
unescape exactly) into `crates/ix-render/tests/fixtures/render/<case>.txt`
plus `manifest.tsv`. All 29 llm entries extracted.

## 2. What was built

Workspace: `~/workspace/operation-ix/ix-rs/`, new member `crates/ix-render`
(depends only on `ix-parse`). No git operations performed.

- `src/llm.rs` — port of `llm.ts`: `llm_quote` (quote on whitespace/`=`/`"`/`\`/C0;
  escapes only `\`, `"`, `\n`, `\r`, `\t`, exactly as upstream), `llm_short_id`
  (opaque = hex-only after dash-strip, ≥16 hex chars → first 8 chars; slugs,
  prefixed ids and short hex words stay whole), `llm_field`/`llm_line`
  (nullish/empty omitted), `llm_error` (`error code=<slug> message="..."`).
- `src/slice.rs` — port of `output/slice.ts`: `Slice`, `slice_ranked`
  (stable rank → cut → report; `total` is always the pre-cut count),
  `slice_edge_results` with upstream's row priority (resolved+pathed first,
  unresolved next, supertype-dispatch rows last), `is_raw_id_name`,
  `truncation_hint`/`capped_hint`/`page_range`/`past_end_message`/`is_past_end`,
  `EXPAND_MAX_EDGES = 1000`.
- `src/rows.rs` — port of `output/rows.ts`: `NodeRow`/`EdgeSite`,
  `row_location` (provenance `source_uri` else `attrs.path`; file rows carry
  no span), `relative_path` (cwd/home rules), `line_span`,
  `disambiguating_ids` (an id prints only when another row in the same answer
  shares name+kind+path, or `--fields id` was asked).
- `src/shape.rs` — port of `output-shape.ts`'s `--fields` projection:
  caller's field order wins; applies to rows, never headers. (Upstream keeps
  the shape in a module global; here it is an explicit parameter — same
  behaviour, visible state.)
- `src/render.rs` — the six renderers upstream ships with a real llm
  implementation: `render_nodes_llm`, `render_edge_results_llm` (header with
  `shown=`/`total=`/`resolved=`/`unresolved=`/`source=`/`candidates=`,
  candidate rows, `results_truncated`/`offset_past_end`/`no_edges`
  diagnostics, `ref` rows with `site=`/`also=`/`snippet=`, unresolved rows as
  `ref kind=… id=<short> resolved=false`, `candidate=`/`via=` tags outside
  the `--fields` projection), `render_text_results_llm` (`text` header with
  `shown=`/`scanned=`/`truncated=`, scan-window diagnostics, trimmed
  `match` rows), `render_diff_llm`, `render_patches_llm` (patch id cut to
  12 chars — that renderer's own width), `render_conflicts_llm`
  (`claim_a`/`claim_b` through `llm_short_id`).
- `src/parse_adapter.rs` — ix-parse → rows: `entities_to_node_rows` and
  `relationship_rows` (CALLS/REFERENCES/EXTENDS answered in the callers
  direction; IMPORTS/CONTAINS in the forward direction). ix-parse entities
  carry no graph id, so rows have an empty id and render without `id=` —
  the honest rendering of a parse-level entity, not a placeholder.
  `ParseResult.file_name` is the basename by ix-parse's design
  (`ix-parse/src/lib.rs:235`), so `path=` carries the basename.

**Not reused:** ix-query's `wire` module (Agent 4's prototype). Its short-id
rule accepts any long alphanumeric token; upstream's is hex-only. They
disagree on inputs the snapshot pins down, so ix-render ports `llm.ts`
directly. Flagged for the parent: the two crates now implement the same spec
differently, and ix-query's version is the divergent one (e.g. it would
shorten a 17-char alphanumeric slug upstream leaves whole).

## 3. Parity results (real run output)

Test binaries built with the workspace rustc (1.9x, edition 2021) against
the phase-2 cargo-built ix-parse rlib, and executed:

- `parity_render` integration suite: **21 passed, 0 failed** — the 18
  byte-parity cases below, the manifest-completeness test, and 2 ix-parse
  adapter end-to-end tests.
- `ix_render` lib unit tests: **4 passed, 0 failed** — quoting rules,
  error-record shape, omitted fields, and the `llm-short-ids.test.ts`
  cases transcribed (UUID → `8ebf63f9`, MD5-hex → `d41d8cd9`, `c-8f31a2` /
  `root` / paths left whole, nullish dropped, case-insensitive prefix
  stability).

### Per-snapshot table (29 llm entries in the snapshot)

| Snapshot case | Verdict | Notes |
|---|---|---|
| formatNodes 1, 2 | **BYTE-IDENTICAL** | incl. empty list → empty output |
| formatConflicts 1, 2 | **BYTE-IDENTICAL** | non-hex claim ids stay whole |
| formatDiff 1, 2 | **BYTE-IDENTICAL** | name fallback is a raw 8-char substring, not `llmShortId` |
| formatPatches 1, 2 | **BYTE-IDENTICAL** | 12-char patch id width |
| formatTextResults 1–4 | **BYTE-IDENTICAL** | incl. window-full page (`showing 3-3; the scan stops at 3`) and offset-past-end |
| formatEdgeResults 1–4 | **BYTE-IDENTICAL** | incl. capped list (`At least 3 imports (the server returns at most 1000 edges)…`), `--all` candidate rows, unresolved row, `via=` dispatch row |
| --fields cases 1, 2 | **BYTE-IDENTICAL** | caller-order projection; unresolved row projects to a bare `ref` |
| formatBugs 1, 2 | DEFERRED | no upstream llm renderer (see §4) |
| formatContext 1 | DEFERRED | no upstream llm renderer |
| formatDecisions 1, 2 | DEFERRED | no upstream llm renderer |
| formatExplain 1, 2 | DEFERRED | no upstream llm renderer |
| formatIntents 1, 2 | DEFERRED | no upstream llm renderer |
| formatLocateResults 1, 2 | DEFERRED | no upstream llm renderer |

The completeness test (`every_llm_snapshot_is_tested_or_deferred`) parses
the extracted manifest and asserts every one of the 29 entries is in
exactly one of the tested/deferred sets — nothing is silently dropped.

Adapter end-to-end (not snapshot cases): the phase-2 TypeScript fixture
renders its snapshot-verified entities as `node` records (CheckRunner
`lines=48-62`, no invented ids, deterministic across renders), and a Rust
fixture's CALLS edge renders as
`callers target=helper shown=1 total=1 resolved=1` +
`ref name=main kind=function path=main.rs lines=2`.

## 4. DEFERRED — explicit, with reasons

The 11 deferred snapshots are **not** llm wire output. Upstream registers
no llm renderer for bugs/decisions/intents/locate/explain/context, so
`--format llm` falls back to their chalk text renderers and the snapshot
bytes are ANSI-coloured decorative text layout — the spec's first wire
rule is "no decorative whitespace". Byte-porting them means porting the
text renderers plus chalk's colour model: a text-format parity phase, not
this one. Their inputs (bugs, decisions, intents, explain/context bundles)
are also memory-layer types ix-parse never emits.

On the task's anticipated deferral reason (receiver/type inference): **no
render-parity snapshot depends on ix-symbols behaviour** — the fixtures
carry their data on the rows. The one place inference enters rendering
upstream is `site=` computation (`edge-sites.ts`: re-anchoring call sites
in files on disk), which is a *data-production* step, not a rendering
step; ix-render renders `site=` whenever a row carries one and omits it
when it does not, exactly as upstream does for rows whose file is missing.
Producing sites from ix-parse output is ix-symbols-phase work and is
recorded here as the known gap, not papered over.

Out of scope, noted for completeness: `llm-renderers.test.ts` covers
command-level renderers over backend result types (map, subsystems,
stats, smells, impact, overview) — not entities/relations from ix-parse,
and not part of the render-parity snapshot oracle. Not ported, not claimed.

## 5. Verification boundary

**TEST-VERIFIED (5/10)** for: wire primitives, slicing, rows/shape, the six
llm renderers, and the ix-parse adapter — against upstream-derived byte
oracles, executed on this machine (21 + 4 tests, real output above).

Execution-route caveat, stated plainly: `cargo build` / `cargo test` for
the workspace currently **fail before reaching this crate's code** — cargo's
spawned build-script processes (`serde_core`, `serde_json`,
`tree-sitter-language`, via tree-sitter's `cc` build-dependency) die with
SIGSEGV. This is the estate's documented intermittent spawn-denial/EPERM
fault family (see `~/workspace/factory-engine/SPAWN-DENIAL-FINDING-2026-11-27.md`
and AGENTS.md): during this session, freshly linked binaries intermittently
refused execution (EACCES from a shell, SIGSEGV under cargo) while older
binaries ran fine; windows opened and closed over minutes. The verification
above therefore ran by compiling the identical sources with the workspace
rustc against cargo's own phase-2 rlibs and executing the resulting test
binaries — the same compiler, code, fixtures and assertions `cargo test`
runs. `cargo test -p ix-render` should be re-run in a healthy window to
close the loop; nothing in the failures implicates this crate's code (the
failing processes are dependency build scripts, and the crate itself
compiles warning-free as an rlib). Four poisoned build-script output dirs
under `target/debug/build/` (serde_core/serde_json/proc-macro2/generic-array
fingerprints created during the storm) were purged during diagnosis; cargo
rebuilds them on its next healthy run.

Not claimed: INTEGRATION-VERIFIED (nothing consumes ix-render yet — the
ixrs CLI still renders through ix-parse's own `render_compact` harness
format and ix-query's wire module), text/json format parity, live interop
with upstream, and any renderer listed DEFERRED above.
