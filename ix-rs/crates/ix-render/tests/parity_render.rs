//! Byte-parity harness against upstream's render-parity snapshots.
//!
//! Oracle: `ix-cli/src/cli/__tests__/__snapshots__/render-parity.test.ts.snap`
//! (pinned commit 80c278e1), `--format llm` entries, extracted mechanically
//! by `tools/extract_render_snapshots.py` into `tests/fixtures/render/`.
//! Inputs are transcribed 1:1 from `render-parity.test.ts`'s fixtures.
//! Every llm snapshot entry is accounted for: either byte-tested here or
//! listed in DEFERRED with its reason (the completeness test enforces
//! that the two sets partition the manifest).
//!
//! Output comparison is byte-for-byte: the renderer's lines joined with
//! "\n" (upstream's capture) against the fixture file's exact bytes.

use ix_render::llm::join_lines;
use ix_render::rows::{Diagnostic, EdgeSite, NodeRow};
use ix_render::shape::OutputShape;
use ix_render::slice::{slice_edge_results, slice_ranked};
use ix_render::{
    render_conflicts_llm, render_diff_llm, render_edge_results_llm, render_nodes_llm,
    render_patches_llm, render_text_results_llm, Conflict, DiffChange, DiffNode, DiffResult,
    EdgeCandidate, Patch, TextPaging, TextResult,
};

fn expected(case: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/render/{case}.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    String::from_utf8(std::fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}")))
        .unwrap()
}

fn check(case: &str, lines: &[String]) {
    let actual = join_lines(lines);
    let want = expected(case);
    assert_eq!(
        actual, want,
        "byte parity failed for {case}\n--- actual ---\n{actual}\n--- expected ---\n{want}"
    );
}

/// The upstream test's `node()` helper: attrs default to
/// {name, line_start: 10, line_end: 24}, provenance src/a.ts.
fn node(id: &str, kind: &str, name: &str) -> NodeRow {
    NodeRow {
        id: id.to_string(),
        kind: kind.to_string(),
        name: Some(name.to_string()),
        attrs_name: Some(name.to_string()),
        line_start: Some(10),
        line_end: Some(24),
        provenance_uri: Some("src/a.ts".to_string()),
        ..Default::default()
    }
}

fn fixture_nodes() -> Vec<NodeRow> {
    let decision = NodeRow {
        id: "3333333344444444".to_string(),
        kind: "decision".to_string(),
        name: Some("Use YAML".to_string()),
        // The TS fixture's extra replaces attrs wholesale: {title} only.
        attrs_title: Some("Use YAML".to_string()),
        provenance_uri: Some("src/a.ts".to_string()),
        ..Default::default()
    };
    let file = NodeRow {
        id: "5555555566666666".to_string(),
        kind: "file".to_string(),
        name: Some("b.ts".to_string()),
        attrs_path: Some("src/b.ts".to_string()),
        ..Default::default()
    };
    vec![node("1111111122222222", "function", "parseConfig"), decision, file]
}

fn fixture_edge_rows() -> Vec<NodeRow> {
    let mut caller = node("1111111122222222", "function", "caller");
    caller.site = Some(EdgeSite {
        path: "src/a.ts".to_string(),
        line: 12,
        snippet: Some("callee()".to_string()),
        also: Some(vec![14]),
    });
    let mut via_super = node("2222222233333333", "method", "viaSuper");
    via_super.dispatch_via = Some("Base.run".to_string());
    via_super.candidate = Some(1);
    let unresolved = NodeRow {
        id: "0a0a0a0a-1b1b-2c2c-3d3d-4e4e4e4e4e4e".to_string(),
        kind: "function".to_string(),
        ..Default::default()
    };
    vec![caller, via_super, unresolved]
}

fn fixture_texts() -> Vec<TextResult> {
    vec![
        TextResult {
            path: "src/a.ts".to_string(),
            line_start: 3,
            line_end: 3,
            snippet: "  const x = 1;  ".to_string(),
            engine: "ripgrep".to_string(),
            score: 1.0,
            language: Some("typescript".to_string()),
            symbol_hint: Some("main".to_string()),
        },
        TextResult {
            path: "src/b.ts".to_string(),
            line_start: 9,
            line_end: 9,
            snippet: "x()".to_string(),
            engine: "ripgrep".to_string(),
            score: 0.5,
            language: None,
            symbol_hint: None,
        },
        TextResult {
            path: "src/c.ts".to_string(),
            line_start: 1,
            line_end: 1,
            snippet: "x".to_string(),
            engine: "ripgrep".to_string(),
            score: 0.1,
            language: None,
            symbol_hint: None,
        },
    ]
}

// ── formatNodes ────────────────────────────────────────────────────────

#[test]
fn format_nodes_1() {
    check(
        "formatNodes_1",
        &render_nodes_llm(&fixture_nodes(), &OutputShape::all()),
    );
}

#[test]
fn format_nodes_2_empty() {
    check("formatNodes_2", &render_nodes_llm(&[], &OutputShape::all()));
}

// ── formatConflicts ────────────────────────────────────────────────────

#[test]
fn format_conflicts_1() {
    let conflicts = vec![Conflict {
        reason: Some("contradiction".to_string()),
        recommendation: Some("pick one".to_string()),
        claim_a: Some("claimaaaaaaaaa".to_string()),
        claim_b: Some("claimbbbbbbbbb".to_string()),
    }];
    check("formatConflicts_1", &render_conflicts_llm(&conflicts));
}

#[test]
fn format_conflicts_2_empty() {
    check("formatConflicts_2", &render_conflicts_llm(&[]));
}

// ── formatDiff ─────────────────────────────────────────────────────────

#[test]
fn format_diff_1() {
    let diff = DiffResult {
        from_rev: 3,
        to_rev: 9,
        changes: vec![
            DiffChange {
                change_type: "added".to_string(),
                entity_id: Some("e1e1e1e1e1".to_string()),
                summary: Some("new".to_string()),
                at_to_rev: Some(DiffNode {
                    name: Some("Foo".to_string()),
                    kind: Some("class".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            DiffChange {
                change_type: "modified".to_string(),
                entity_id: Some("e2e2e2e2e2".to_string()),
                at_to_rev: Some(DiffNode {
                    attrs_name: Some("bar".to_string()),
                    kind: Some("method".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            DiffChange {
                change_type: "removed".to_string(),
                entity_id: Some("e3e3e3e3e3".to_string()),
                at_from_rev: Some(DiffNode {
                    name: Some("Baz".to_string()),
                    kind: Some("function".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            DiffChange {
                change_type: "added_or_modified".to_string(),
                entity_id: Some("e4e4e4e4e4".to_string()),
                at_to_rev: Some(DiffNode {
                    name: Some("Qux".to_string()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ],
    };
    check("formatDiff_1", &render_diff_llm(&diff));
}

#[test]
fn format_diff_2_empty() {
    let diff = DiffResult {
        from_rev: 1,
        to_rev: 2,
        changes: vec![],
    };
    check("formatDiff_2", &render_diff_llm(&diff));
}

// ── formatPatches ──────────────────────────────────────────────────────

#[test]
fn format_patches_1() {
    let patches = vec![
        Patch {
            rev: 7,
            patch_id: Some("0123456789abcdef0123".to_string()),
            intent: Some("map".to_string()),
            timestamp: Some("2026-01-01T00:00:00Z".to_string()),
            source_uri: Some("src/a.ts".to_string()),
        },
        Patch {
            rev: 8,
            patch_id: Some("fedcba9876543210".to_string()),
            timestamp: Some("2026-01-02T00:00:00Z".to_string()),
            ..Default::default()
        },
    ];
    check("formatPatches_1", &render_patches_llm(&patches));
}

#[test]
fn format_patches_2_empty() {
    check("formatPatches_2", &render_patches_llm(&[]));
}

// ── formatTextResults ──────────────────────────────────────────────────

#[test]
fn format_text_results_1() {
    let texts = fixture_texts();
    let slice = slice_ranked(&texts, Some(2), None, 0);
    check(
        "formatTextResults_1",
        &render_text_results_llm(&slice, &TextPaging::default()),
    );
}

#[test]
fn format_text_results_2_window_full() {
    let texts = fixture_texts();
    let slice = slice_ranked(&texts, Some(2), None, 2);
    check(
        "formatTextResults_2",
        &render_text_results_llm(&slice, &TextPaging { window_full: true }),
    );
}

#[test]
fn format_text_results_3_past_end() {
    let texts = fixture_texts();
    let slice = slice_ranked(&texts, Some(5), None, 9);
    check(
        "formatTextResults_3",
        &render_text_results_llm(&slice, &TextPaging::default()),
    );
}

#[test]
fn format_text_results_4_empty() {
    let slice = slice_ranked::<TextResult>(&[], Some(5), None, 0);
    check(
        "formatTextResults_4",
        &render_text_results_llm(&slice, &TextPaging::default()),
    );
}

// ── formatEdgeResults ──────────────────────────────────────────────────

#[test]
fn format_edge_results_1() {
    let rows = fixture_edge_rows();
    let mut slice = slice_edge_results(&rows, Some(2), 0, false);
    slice.next = Some("ix callers callee --offset 2".to_string());
    let diagnostics = vec![Diagnostic {
        code: "text_fallback_used".to_string(),
        message: "Some rows came from text search.".to_string(),
    }];
    let candidates = vec![EdgeCandidate {
        n: 1,
        id: "9999999988888888".to_string(),
        name: "callee".to_string(),
        kind: "function".to_string(),
        path: Some("src/z.ts".to_string()),
    }];
    check(
        "formatEdgeResults_1",
        &render_edge_results_llm(
            &slice,
            "callers",
            "callee",
            Some("graph+text"),
            Some(&diagnostics),
            Some(&candidates),
            &OutputShape::all(),
        ),
    );
}

#[test]
fn format_edge_results_2_empty() {
    let slice = slice_edge_results(&[], Some(10), 0, false);
    check(
        "formatEdgeResults_2",
        &render_edge_results_llm(&slice, "callees", "lonely", None, None, None, &OutputShape::all()),
    );
}

#[test]
fn format_edge_results_3_past_end() {
    let rows = fixture_edge_rows();
    let slice = slice_edge_results(&rows, Some(5), 7, false);
    check(
        "formatEdgeResults_3",
        &render_edge_results_llm(&slice, "callers", "x", None, None, None, &OutputShape::all()),
    );
}

#[test]
fn format_edge_results_4_capped() {
    let rows = fixture_edge_rows();
    let slice = slice_edge_results(&rows, Some(5), 0, true);
    check(
        "formatEdgeResults_4",
        &render_edge_results_llm(&slice, "imports", "y", None, None, None, &OutputShape::all()),
    );
}

// ── --fields projection ────────────────────────────────────────────────

#[test]
fn fields_1_nodes() {
    let shape = OutputShape::from_fields_arg(Some("path,name"));
    check("fields_1", &render_nodes_llm(&fixture_nodes(), &shape));
}

#[test]
fn fields_2_edges() {
    let rows = fixture_edge_rows();
    let slice = slice_edge_results(&rows, Some(5), 0, false);
    let shape = OutputShape::from_fields_arg(Some("path,name"));
    check(
        "fields_2",
        &render_edge_results_llm(&slice, "callers", "callee", None, None, None, &shape),
    );
}

// ── completeness: every llm snapshot is tested or explicitly deferred ─

/// Snapshot cases whose `--format llm` output is NOT the llm wire format:
/// upstream registers no llm renderer for these commands, so `emit`
/// falls back to the chalk text renderer and the snapshot bytes are
/// ANSI-coloured text layout (the llm spec's first rule is "no
/// decorative whitespace"). Byte-porting them means porting the text
/// renderers + chalk's colour model — a text-format parity phase, not
/// this one. Their inputs (bugs, decisions, intents, explain bundles,
/// context bundles) are also memory-layer types ix-parse never emits.
const DEFERRED: &[(&str, &str)] = &[
    ("formatBugs_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatBugs_2", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatContext_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatDecisions_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatDecisions_2", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatExplain_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatExplain_2", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatIntents_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatIntents_2", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatLocateResults_1", "no upstream llm renderer; llm falls back to chalk text renderer"),
    ("formatLocateResults_2", "no upstream llm renderer; llm falls back to chalk text renderer"),
];

const TESTED: &[&str] = &[
    "formatNodes_1",
    "formatNodes_2",
    "formatConflicts_1",
    "formatConflicts_2",
    "formatDiff_1",
    "formatDiff_2",
    "formatPatches_1",
    "formatPatches_2",
    "formatTextResults_1",
    "formatTextResults_2",
    "formatTextResults_3",
    "formatTextResults_4",
    "formatEdgeResults_1",
    "formatEdgeResults_2",
    "formatEdgeResults_3",
    "formatEdgeResults_4",
    "fields_1",
    "fields_2",
];

#[test]
fn every_llm_snapshot_is_tested_or_deferred() {
    let manifest = format!(
        "{}/tests/fixtures/render/manifest.tsv",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&manifest).unwrap();
    let mut accounted = 0;
    for line in text.lines() {
        let case = line.split('\t').next().unwrap();
        let tested = TESTED.contains(&case);
        let deferred = DEFERRED.iter().any(|(c, _)| *c == case);
        assert!(
            tested ^ deferred,
            "snapshot case {case} must be exactly one of tested/deferred \
             (tested={tested}, deferred={deferred})"
        );
        accounted += 1;
    }
    assert_eq!(accounted, TESTED.len() + DEFERRED.len());
    assert_eq!(accounted, 29, "expected all 29 llm snapshot entries");
}

// ── ix-parse adapter: entities/relations rendered end-to-end ───────────

#[test]
fn parse_entities_render_as_node_records() {
    let source = include_str!("../../ix-parse/tests/fixtures/sample-command.ts");
    let result = ix_parse::parse_file(
        "core-ingestion/test-fixtures/typescript/sample-command.ts",
        source,
        ix_parse::Lang::TypeScript,
    )
    .unwrap();
    let rows = ix_render::parse_adapter::entities_to_node_rows(&result);
    let lines = render_nodes_llm(&rows, &OutputShape::all());
    let out = join_lines(&lines);
    // The snapshot-verified entities from Phase 2, rendered: no id=
    // (ix-parse mints none), path + span present, one record per line.
    // ix-parse's ParseResult.file_name is the basename by design
    // (ix-parse/src/lib.rs:235), so path= carries the basename.
    assert!(out.contains(
        "node kind=class name=CheckRunner path=sample-command.ts lines=48-62"
    ));
    assert!(out.contains("node kind=interface name=CheckResult"));
    assert!(!out.contains(" id="), "parse-level rows must not invent ids:\n{out}");
    // Deterministic: rendering twice is byte-identical.
    let again = join_lines(&render_nodes_llm(&rows, &OutputShape::all()));
    assert_eq!(out, again);
}

#[test]
fn parse_relationships_render_as_edge_records() {
    // A tiny Rust fixture with a known call graph: main -> helper.
    let source = "fn helper() {}\nfn main() { helper(); }\n";
    let result = ix_parse::parse_file("src/main.rs", source, ix_parse::Lang::Rust).unwrap();
    let rows = ix_render::parse_adapter::relationship_rows(
        &result,
        ix_parse::Predicate::Calls,
        "main",
    );
    // Callers of `main`: none in this fixture; callees direction is
    // expressed via rows for the target's outgoing edges below.
    assert!(rows.is_empty());
    let contains = ix_render::parse_adapter::relationship_rows(
        &result,
        ix_parse::Predicate::Contains,
        "src/main.rs",
    );
    let _ = contains;
    // Render the CALLS rows sourced at `helper` as an edge answer and
    // require the header's self-reporting counts to be consistent.
    let call_rows = ix_render::parse_adapter::relationship_rows(
        &result,
        ix_parse::Predicate::Calls,
        "helper",
    );
    let slice = slice_edge_results(&call_rows, Some(50), 0, false);
    let lines = render_edge_results_llm(
        &slice,
        "callers",
        "helper",
        None,
        None,
        None,
        &OutputShape::all(),
    );
    let out = join_lines(&lines);
    assert!(
        out.starts_with("callers target=helper shown=1 total=1 resolved=1"),
        "unexpected edge rendering:\n{out}"
    );
    assert!(out.contains("ref name=main kind=function path=main.rs"), "{out}");
}
