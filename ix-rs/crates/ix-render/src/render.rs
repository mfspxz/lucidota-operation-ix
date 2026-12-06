//! The llm renderers: ports of upstream `ix-cli/src/cli/render/{nodes,
//! edges, text, diff, patches, conflicts}.ts` (pinned commit 80c278e1).
//! Each returns the exact lines the upstream renderer prints, in order.
//!
//! Renderers upstream registers WITHOUT an llm implementation (bugs,
//! decisions, intents, locate, explain, context) are not ported here:
//! `--format llm` falls back to their chalk text renderers upstream, so
//! their snapshot bytes are ANSI text output, not the llm wire format.
//! They are recorded as DEFERRED in the parity harness.

use crate::llm::{field, llm_line, llm_short_id, opt_field, LlmField, LlmValue};
use crate::rows::{
    disambiguating_ids, line_span, relative_path, row_location, site_label, Diagnostic, NodeRow,
};
use crate::shape::{project_row, OutputShape};
use crate::slice::{
    is_past_end, page_range, past_end_message, truncation_hint, Slice,
};

// ── nodes (render/nodes.ts) ────────────────────────────────────────────

fn node_name(n: &NodeRow) -> String {
    match &n.name {
        Some(name) if !name.is_empty() => return name.clone(),
        _ => {}
    }
    if let Some(a) = &n.attrs_name {
        if !a.is_empty() {
            return a.clone();
        }
    }
    if let Some(t) = &n.attrs_title {
        if !t.is_empty() {
            return t.clone();
        }
    }
    "(unnamed)".to_string()
}

/// Render a flat node list as llm `node` records (upstream
/// `renderNodesLlm`).
pub fn render_nodes_llm(nodes: &[NodeRow], shape: &OutputShape) -> Vec<String> {
    nodes
        .iter()
        .map(|n| {
            let loc = row_location(n);
            llm_line(
                Some("node"),
                &project_row(
                    shape,
                    vec![
                        opt_field("kind", Some(n.kind.clone())),
                        opt_field("id", llm_short_id(Some(&n.id))),
                        opt_field("name", Some(node_name(n))),
                        opt_field("path", loc.path.clone()),
                        opt_field("lines", line_span(&loc)),
                    ],
                ),
            )
        })
        .collect()
}

// ── edges (render/edges.ts) ────────────────────────────────────────────

/// The candidates an `--all` edge query ran over (upstream
/// `EdgeCandidate`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeCandidate {
    pub n: i64,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub path: Option<String>,
}

struct RefView {
    resolved: bool,
    name: String,
    kind: Option<String>,
    id: Option<String>,
    site: Option<crate::rows::EdgeSite>,
    candidate: Option<i64>,
    via: Option<String>,
    path: Option<String>,
    line_start: Option<i64>,
    line_end: Option<i64>,
}

fn ref_site_label(
    site: &crate::rows::EdgeSite,
    row_path: Option<&str>,
    shape: &OutputShape,
) -> String {
    let path_shown = shape
        .requested_fields()
        .map(|f| f.iter().any(|k| k == "path"))
        .unwrap_or(true);
    if path_shown && row_path.is_some() && site.path == row_path.unwrap() {
        format!("{}", site.line)
    } else {
        site_label(site)
    }
}

/// Render edge-query results as llm records: a header line keyed by the
/// relation, optional candidate/diagnostic lines, then one `ref` row per
/// related entity (upstream `renderEdgeResultsLlm`). `source` is the
/// upstream `ResultSource` string (`"graph"`, `"graph+text"`, ...);
/// `"graph"` is the default and is not printed.
pub fn render_edge_results_llm(
    slice: &Slice<NodeRow>,
    relation: &str,
    symbol: &str,
    source: Option<&str>,
    diagnostics: Option<&[Diagnostic]>,
    candidates: Option<&[EdgeCandidate]>,
    shape: &OutputShape,
) -> Vec<String> {
    let refs: Vec<RefView> = slice
        .rows
        .iter()
        .map(|n| {
            let name = n.edge_name();
            let loc = row_location(n);
            RefView {
                resolved: !name.is_empty() && !crate::slice::is_raw_id_name(&name),
                name,
                kind: Some(n.kind.clone()).filter(|k| !k.is_empty()),
                id: Some(n.id.clone()).filter(|i| !i.is_empty()),
                site: n.site.clone(),
                candidate: n.candidate,
                via: n.dispatch_via.clone(),
                path: loc.path,
                line_start: loc.line_start,
                line_end: loc.line_end,
            }
        })
        .collect();
    let ids = disambiguating_ids(
        &refs,
        |r| format!("{}\u{0}{}\u{0}{}", r.name, r.kind.as_deref().unwrap_or(""), r.path.as_deref().unwrap_or("")),
        |r| r.id.as_deref(),
        shape,
    );
    let unresolved = refs.iter().filter(|r| !r.resolved).count();
    let mut lines = vec![llm_line(
        Some(relation),
        &[
            field("target", symbol),
            opt_field(
                "offset",
                slice.offset.filter(|o| *o != 0).map(|o| LlmValue::Int(o as i64)),
            ),
            field("shown", slice.shown),
            field("total", slice.total),
            field("resolved", refs.len() - unresolved),
            opt_field(
                "unresolved",
                if unresolved > 0 { Some(LlmValue::Int(unresolved as i64)) } else { None },
            ),
            opt_field(
                "source",
                source.filter(|s| *s != "graph").map(|s| LlmValue::Str(s.to_string())),
            ),
            opt_field(
                "candidates",
                candidates.map(|c| LlmValue::Int(c.len() as i64)),
            ),
        ],
    )];
    for c in candidates.unwrap_or(&[]) {
        lines.push(llm_line(
            Some("candidate"),
            &[
                field("n", c.n),
                field("name", c.name.clone()),
                field("kind", c.kind.clone()),
                opt_field("path", c.path.as_deref().and_then(|p| relative_path(Some(p)))),
                opt_field("id", llm_short_id(Some(&c.id))),
            ],
        ));
    }
    if slice.truncated {
        lines.push(llm_line(
            Some("diagnostic"),
            &[
                field("code", "results_truncated"),
                opt_field("next_offset", slice.next_offset.map(|o| LlmValue::Int(o as i64))),
                field("message", truncation_hint(slice, relation)),
            ],
        ));
    }
    if refs.is_empty() && is_past_end(slice) {
        lines.push(llm_line(
            Some("diagnostic"),
            &[
                field("code", "offset_past_end"),
                field("message", past_end_message(slice, relation)),
            ],
        ));
    } else if refs.is_empty() && !slice.truncated && diagnostics.map(|d| d.is_empty()).unwrap_or(true) {
        lines.push(llm_line(
            Some("diagnostic"),
            &[
                field("code", "no_edges"),
                field("message", format!("No {relation} edges found.")),
            ],
        ));
    }
    for d in diagnostics.unwrap_or(&[]) {
        lines.push(llm_line(
            Some("diagnostic"),
            &[field("code", d.code.clone()), field("message", d.message.clone())],
        ));
    }
    for (i, r) in refs.iter().enumerate() {
        // candidate/via ride outside the --fields projection: a row that
        // lost them could not be attributed at all.
        let mut tag: Vec<LlmField> = Vec::new();
        if let Some(c) = r.candidate {
            tag.push(field("candidate", c));
        }
        if let Some(v) = &r.via {
            tag.push(field("via", v.clone()));
        }
        if r.resolved {
            let loc = crate::rows::RowLocation {
                path: r.path.clone(),
                line_start: r.line_start,
                line_end: r.line_end,
            };
            let mut pairs = project_row(
                shape,
                vec![
                    opt_field("name", Some(r.name.clone())),
                    opt_field("kind", r.kind.clone()),
                    opt_field("id", ids[i].clone()),
                    opt_field("path", r.path.clone()),
                    opt_field("lines", line_span(&loc)),
                    opt_field(
                        "site",
                        r.site.as_ref().map(|s| ref_site_label(s, r.path.as_deref(), shape)),
                    ),
                    opt_field(
                        "also",
                        r.site
                            .as_ref()
                            .and_then(|s| s.also.as_ref())
                            .map(|a| a.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")),
                    ),
                    opt_field("snippet", r.site.as_ref().and_then(|s| s.snippet.clone())),
                ],
            );
            pairs.extend(tag);
            lines.push(llm_line(Some("ref"), &pairs));
        } else {
            let mut pairs = project_row(
                shape,
                vec![
                    opt_field("kind", r.kind.clone()),
                    opt_field("id", llm_short_id(r.id.as_deref())),
                    field("resolved", false),
                ],
            );
            pairs.extend(tag);
            lines.push(llm_line(Some("ref"), &pairs));
        }
    }
    lines
}

// ── text results (render/text.ts) ──────────────────────────────────────

/// One lexical search hit (upstream `TextResult`).
#[derive(Debug, Clone, PartialEq)]
pub struct TextResult {
    pub path: String,
    pub line_start: i64,
    pub line_end: i64,
    pub snippet: String,
    pub engine: String,
    pub score: f64,
    pub language: Option<String>,
    pub symbol_hint: Option<String>,
}

/// How `ix text` paged (upstream `TextPaging`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextPaging {
    pub window_full: bool,
}

fn is_text_past_end(slice: &Slice<TextResult>, paging: &TextPaging) -> bool {
    !paging.window_full && is_past_end(slice)
}

fn text_truncation_message(slice: &Slice<TextResult>, paging: &TextPaging) -> Option<String> {
    if is_text_past_end(slice, paging) {
        return None;
    }
    let range = page_range(slice);
    if let Some(next_offset) = slice.next_offset {
        let next = slice
            .next
            .clone()
            .unwrap_or_else(|| format!("--offset {next_offset}"));
        return Some(format!(
            "{} matches scanned; showing {}. next: {}",
            slice.total, range, next
        ));
    }
    if paging.window_full && slice.shown > 0 {
        return Some(format!(
            "{} matches scanned; showing {}; the scan stops at {}. Narrow with --path or --language, or raise --limit.",
            slice.total, range, slice.total
        ));
    }
    if paging.window_full && slice.offset.unwrap_or(0) >= slice.total {
        return Some(format!(
            "{} matches scanned; --offset {} is past the scan window, which stops at {}. Narrow with --path or --language, or raise --limit.",
            slice.total,
            slice.offset.unwrap_or(0),
            slice.total
        ));
    }
    if slice.truncated {
        return Some(format!(
            "{} matches scanned; showing {}. Narrow with --path or --language, or raise --limit.",
            slice.total, range
        ));
    }
    None
}

/// Render lexical search hits as a `text` header plus `match` records
/// (upstream `renderTextResultsLlm`). `scanned` is the size of the ranked
/// scan window, not the number of matches in the repo.
pub fn render_text_results_llm(slice: &Slice<TextResult>, paging: &TextPaging) -> Vec<String> {
    let message = text_truncation_message(slice, paging);
    let mut lines = vec![llm_line(
        Some("text"),
        &[
            opt_field(
                "offset",
                slice.offset.filter(|o| *o != 0).map(|o| LlmValue::Int(o as i64)),
            ),
            field("shown", slice.shown),
            field("scanned", slice.total),
            opt_field(
                "truncated",
                if slice.truncated || message.is_some() {
                    Some(LlmValue::Bool(true))
                } else {
                    None
                },
            ),
        ],
    )];
    if let Some(msg) = &message {
        lines.push(llm_line(
            Some("diagnostic"),
            &[
                field("code", "results_truncated"),
                opt_field("next_offset", slice.next_offset.map(|o| LlmValue::Int(o as i64))),
                field("message", msg.clone()),
            ],
        ));
    }
    if slice.rows.is_empty() && is_text_past_end(slice, paging) {
        lines.push(llm_line(
            Some("diagnostic"),
            &[
                field("code", "offset_past_end"),
                field("message", past_end_message(slice, "matches scanned")),
            ],
        ));
    }
    for r in &slice.rows {
        lines.push(llm_line(
            Some("match"),
            &[
                opt_field("path", relative_path(Some(&r.path))),
                field("line", r.line_start),
                opt_field("symbol", r.symbol_hint.clone()),
                opt_field("snippet", Some(r.snippet.trim().to_string())),
            ],
        ));
    }
    lines
}

// ── diff (render/diff.ts) ──────────────────────────────────────────────

/// A node snapshot on one side of a change (upstream's untyped diff node).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffNode {
    pub name: Option<String>,
    pub attrs_name: Option<String>,
    pub kind: Option<String>,
}

/// One entity change in a revision diff.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffChange {
    pub change_type: String,
    pub entity_id: Option<String>,
    pub summary: Option<String>,
    pub at_to_rev: Option<DiffNode>,
    pub at_from_rev: Option<DiffNode>,
}

/// A revision diff (upstream `formatDiff`'s input).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffResult {
    pub from_rev: i64,
    pub to_rev: i64,
    pub changes: Vec<DiffChange>,
}

/// Render a revision diff as a `diff` header plus `change` rows
/// (upstream `renderDiffLlm`). The name fallback is the entity id's raw
/// first eight characters — a plain substring, not `llmShortId`.
pub fn render_diff_llm(result: &DiffResult) -> Vec<String> {
    let mut lines = vec![llm_line(
        Some("diff"),
        &[
            field("from", result.from_rev),
            field("to", result.to_rev),
            field("changes", result.changes.len()),
        ],
    )];
    for c in &result.changes {
        let node = if c.change_type == "removed" {
            c.at_from_rev.as_ref()
        } else {
            c.at_to_rev.as_ref()
        };
        let name = node
            .and_then(|n| n.name.clone().filter(|s| !s.is_empty()))
            .or_else(|| node.and_then(|n| n.attrs_name.clone()).filter(|s| !s.is_empty()))
            .or_else(|| {
                c.entity_id
                    .as_ref()
                    .map(|id| id.chars().take(8).collect::<String>())
            });
        lines.push(llm_line(
            Some("change"),
            &[
                opt_field("type", Some(c.change_type.clone())),
                opt_field("kind", node.and_then(|n| n.kind.clone())),
                opt_field("name", name),
                opt_field("summary", c.summary.clone().filter(|s| !s.is_empty())),
            ],
        ));
    }
    lines
}

// ── patches (render/patches.ts) ────────────────────────────────────────

/// One patch-history record (upstream `formatPatches`' input).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Patch {
    pub rev: i64,
    pub patch_id: Option<String>,
    pub intent: Option<String>,
    pub timestamp: Option<String>,
    pub source_uri: Option<String>,
}

/// Render patch records as llm `patch` lines (upstream
/// `renderPatchesLlm`). The patch id is cut to 12 characters — this
/// renderer's own width, not the 8 of `llmShortId`.
pub fn render_patches_llm(patches: &[Patch]) -> Vec<String> {
    patches
        .iter()
        .map(|p| {
            llm_line(
                Some("patch"),
                &[
                    field("rev", p.rev),
                    opt_field(
                        "id",
                        p.patch_id
                            .as_ref()
                            .map(|id| id.chars().take(12).collect::<String>()),
                    ),
                    opt_field("intent", p.intent.clone().filter(|s| !s.is_empty())),
                    opt_field("ts", p.timestamp.clone()),
                    opt_field("source", relative_path(p.source_uri.as_deref())),
                ],
            )
        })
        .collect()
}

// ── conflicts (render/conflicts.ts) ────────────────────────────────────

/// One detected conflict (upstream `formatConflicts`' input).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conflict {
    pub reason: Option<String>,
    pub recommendation: Option<String>,
    pub claim_a: Option<String>,
    pub claim_b: Option<String>,
}

/// Render detected conflicts as a `conflicts` header plus `conflict`
/// records (upstream `renderConflictsLlm`).
pub fn render_conflicts_llm(conflicts: &[Conflict]) -> Vec<String> {
    let mut lines = vec![llm_line(
        Some("conflicts"),
        &[field("count", conflicts.len())],
    )];
    for c in conflicts {
        lines.push(llm_line(
            Some("conflict"),
            &[
                opt_field("reason", c.reason.clone()),
                opt_field("recommendation", c.recommendation.clone()),
                opt_field("claim_a", llm_short_id(c.claim_a.as_deref())),
                opt_field("claim_b", llm_short_id(c.claim_b.as_deref())),
            ],
        ));
    }
    lines
}
