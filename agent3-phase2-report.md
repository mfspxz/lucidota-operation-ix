# OPERATION IX — Agent 3, Phase 2 Report: ix-rs scaffold + ix-parse

**Assignment:** scaffold the Rust workspace and build the first
parity-verifiable crate (`ix-parse`) per the Phase 1 plan
(`agent3-ix-core-audit.md` §d sequencing, step P2 pulled forward as the
first crate, with the render-parity harness).
**Status: TEST-VERIFIED for the ported subset** (ladder position 5/10
for this crate's stated scope; see boundary below).

---

## What was built

Workspace: `~/workspace/operation-ix/ix-rs/` (upstream LICENSE + NOTICE
copied to its root; no git operations performed anywhere).

- `crates/ix-parse` — tree-sitter extraction over Rust, Python,
  TypeScript:
  - `queries/{rust,python,typescript}.scm` — upstream's query
    definitions **ported mechanically**: `tools/extract_queries.py`
    extracts the `RUST_QUERIES` / `PYTHON_QUERIES` / `TYPESCRIPT_QUERIES`
    template literals from upstream `core-ingestion/src/queries.ts`
    byte-for-byte (template-unescaped; the tool refuses any escape it
    cannot unescape exactly). Each `.scm` carries an attribution header
    naming the upstream constant, license, and pinned commit
    `80c278e1`. Extracted sizes: rust 4,107 chars, python 6,237,
    typescript 6,734.
  - `src/lib.rs` (~700 lines) — `parse_file(path, source, lang)`:
    runs the ported queries via the Rust tree-sitter bindings, folds
    definition captures through upstream's `DEFINITION_KIND_MAP`
    (struct/enum/type/impl → class, etc.), computes containers and
    container-qualified names (`Service.run`, `Counter.build`), and
    emits parse-level relationships: CONTAINS, CALLS (with
    bare/member flags and raw qualifier forms), IMPORTS (with
    `import_raw`, alias flag, Python import bindings + module alias
    map), EXTENDS (extends + implements + Rust heritage), REFERENCES.
    Parse-level naming rules implemented: `Self::` → enclosing
    `impl_item` type read from the syntax tree (works for trait impls,
    whose methods are bare-named); `super()` → enclosing class's base.
    `(#eq? …)` text predicates are evaluated by the crate (the Rust
    bindings return matches unfiltered); only `#eq?` occurs in the
    three ported query sets (Python's `super` pattern).
  - `render_compact()` — deterministic compact text rendering of a
    parse result. **This is ix-parse's own harness format, not
    upstream's `llm` query format**; no llm-format parity is claimed.
  - Grammar crates (Cargo.lock): tree-sitter 0.25.10,
    tree-sitter-rust 0.24.0, tree-sitter-typescript 0.23.2 — both
    language grammars identical to upstream's pins in
    `test-fixtures/extractor-output.json`. **Exception:**
    tree-sitter-python is 0.23.6 here vs upstream's pinned 0.25.0
    (newer Rust grammar crate not in the local registry cache);
    Python parity below rests on the passing tests under 0.23.6,
    not on version identity.

## ref-code-graph-parse: read first, not duplicated

The estate crate (org-038, syn-based, Rust-only) was read in full
before scaffolding. Its contract — Rust source → org-033 graph-store
`Assertion`s with Proven/Claimed honesty and `thing_id` node ids —
does **not** satisfy ix-parse's contract (upstream query-capture
extraction across three languages, byte-span entities feeding
ix-patch), and ix-parse does not duplicate it: no syn parsing, no
assertion graph, no storage, no dependency on it. The Rust lane here
is tree-sitter because upstream parity is *defined* over the
tree-sitter queries. The composition seam stays where the Phase 1
plan put it: both parsers can feed ix-patch / ref-graph-store in
later phases.

## What the parity tests prove (real run output)

Final run (this machine, offline, `CARGO_BUILD_JOBS=2`):
`cargo build` — Finished dev profile, zero warnings.
`cargo test` — **16 passed, 0 failed**:

- `parity_typescript` (2 tests): `typescript_snapshot_entity_parity`
  — the render-parity harness. Oracle = upstream's vitest snapshot
  `parseFile.test.ts.snap` ("a TypeScript command module"), its
  entity array extracted mechanically by
  `tools/extract_ts_snapshot.py` into
  `tests/fixtures/sample-command.entities.tsv`. ix-parse's entity
  set for the same frozen fixture equals the snapshot's **exactly**:
  all 12 non-file entities (interface CheckResult 14–18, class
  CheckStatus 20, class Loader 22, functions runChecks/runOne/
  statusOf, class CheckRunner 48–62, methods constructor/load/
  describe with container CheckRunner, module entities node:fs and
  node:path) match on kind, name, lineStart, lineEnd, container.
  Plus a render-determinism test.
- `parity_rust` (10 tests): every case in upstream
  `queries.rust.test.ts` ported — definitions+imports; REFERENCES
  for bare / `&Type` / `Box<Type>` / `impl Trait` / `Box<dyn Trait>`
  fields; qualified scoped-constructor CALLS; bare and member CALLS
  flags; the `Self::` naming case including the trait-impl rule
  (calls equal `Counter.build → Counter.fresh` and
  `default → Counter.build`, no `Self.` dst anywhere).
- `parity_python` (4 tests): the parse-level assertions of upstream
  `queries.python.test.ts` cases 1–4 and 6 — entities, relative and
  absolute IMPORTS with `importRaw`, imported-name edges, import
  bindings (incl. alias binding), module alias map, EXTENDS
  inheritance, bare/member CALLS with qualified srcNames.

Two defects were found and fixed against these oracles during the
phase (recorded, not hidden): Python statement-level calls lost
their bare/member flags because `expression_statement` shares the
call's byte range (node lookup now prefers the deepest exact-range
node); `Self::` in trait impls needed the syntax-tree impl type
rather than the def container.

## What remains / NOT proven

- **Receiver/type inference (ix-symbols phase, per plan):** upstream
  cases deliberately not ported — Python Pattern-1 constructor
  assignment (`conn.execute()` → `MyClass.execute`), typed-receiver
  substitution (`value.save()` → `User.save`; ix-parse emits the raw
  `value.save` qualifier form), keyword-argument class REFERENCES.
  No parity is claimed for any of these.
- **Chunks / contentHash:** upstream snapshot chunks and their
  SHA-256 content hashes are not yet emitted; the snapshot's
  *relationships* array was likewise not used as an oracle this
  phase (entities were).
- **Scala parse snapshots** in the same `.snap` file (Node.scala,
  Identifiers.scala) — Scala is not among the three ported languages.
- **Remaining 24 upstream languages**, ix-patch golden parity
  (Phase 1 predicate 1), resolution, incremental indexing, storage:
  untouched, per sequencing.
- Upstream `TYPE_BUILTINS` exclusion for REFERENCES is not applied;
  extra REFERENCES edges to builtin type names may appear where
  upstream suppresses them. Ported assertions are unaffected
  (upstream uses contains-style assertions), but full-set REFERENCES
  equality with upstream is **not** claimed.
- Python grammar version delta (0.23.6 vs upstream pin 0.25.0),
  above.

## Verification boundary

**TEST-VERIFIED (5/10)** for: query-definition port fidelity
(mechanical extraction), entity extraction parity for one frozen
TypeScript fixture against upstream's snapshot, and the ported
Rust/Python query-test assertions — all against upstream-derived
oracles on this machine. Not INTEGRATION-VERIFIED (nothing consumes
ix-parse yet), not OPERATIONALLY-VERIFIED, and no parity claim
extends beyond the cases enumerated above.
