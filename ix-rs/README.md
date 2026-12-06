# ix-rs — OPERATION IX Rust port of Ix

Native Rust reimplementation of the Ix structural-intelligence pipeline
(upstream: https://github.com/ix-infrastructure/Ix, Apache-2.0,
Copyright 2026 Ix Infrastructure Inc. — see `LICENSE` and `NOTICE`).

Phase 2 (this workspace's first crate):

- `crates/ix-parse` — tree-sitter extraction ported from upstream
  `core-ingestion`: the per-language query definitions in
  `crates/ix-parse/queries/*.scm` are mechanical ports of upstream
  `queries.ts` (data, extracted by `tools/extract_queries.py`, never
  hand-edited), wired to the Rust tree-sitter grammars. Parity is claimed
  only where the compatibility tests in `crates/ix-parse/tests/` pass
  against upstream-derived oracles; see the Phase 2 report in
  `../agent3-phase2-report.md`.

Deliberately not here: the memory-layer backend (undistributed upstream;
independently designed in later phases), receiver/type inference
(`ix-symbols` phase), graph storage (estate `ref-graph-store`).
