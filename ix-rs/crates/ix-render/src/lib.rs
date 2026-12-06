//! OPERATION IX — `ix-render`: the compact `--format llm` output
//! renderer, ported natively to Rust from upstream Ix at pinned commit
//! `80c278e194a457a9c6730fe9d895f4c8f8fa4591` (Apache-2.0; see the
//! workspace LICENSE/NOTICE).
//!
//! Sources ported: `ix-cli/src/cli/llm.ts` (wire primitives),
//! `output/slice.ts` (bounded lists + `shown=`/`total=` self-reporting),
//! `output/rows.ts` (locations, disambiguating ids), `output-shape.ts`
//! (`--fields` projection), and `render/{nodes,edges,text,diff,patches,
//! conflicts}.ts` (the renderers that have a real llm implementation).
//!
//! Parity is defined by upstream's own byte oracles:
//! `ix-cli/src/cli/__tests__/__snapshots__/render-parity.test.ts.snap`,
//! extracted mechanically by `tools/extract_render_snapshots.py` into
//! `tests/fixtures/render/` and asserted byte-for-byte in
//! `tests/parity_render.rs`. Renderers upstream ships without an llm
//! implementation (bugs, decisions, intents, locate, explain, context —
//! `--format llm` falls back to their chalk text renderers) are recorded
//! DEFERRED there, not silently dropped.
//!
//! This crate deliberately does NOT reuse ix-query's `wire` module:
//! that prototype's short-id rule accepts long alphanumeric tokens,
//! where upstream's `llmShortId` is hex-only — the two disagree on
//! inputs the snapshot pins down, and this crate is the parity-verified
//! implementation of the rule.

pub mod llm;
pub mod parse_adapter;
pub mod render;
pub mod rows;
pub mod shape;
pub mod slice;

pub use llm::{join_lines, llm_error, llm_line, llm_quote, llm_short_id};
pub use render::{
    render_conflicts_llm, render_diff_llm, render_edge_results_llm, render_nodes_llm,
    render_patches_llm, render_text_results_llm, Conflict, DiffChange, DiffNode, DiffResult,
    EdgeCandidate, Patch, TextPaging, TextResult,
};
pub use rows::{Diagnostic, EdgeSite, NodeRow};
pub use shape::OutputShape;
pub use slice::{slice_edge_results, slice_ranked, Slice};
