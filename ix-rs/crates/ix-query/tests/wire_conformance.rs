//! Wire-format conformance tests against the upstream spec's examples
//! (`docs/llm-format.md` in the pinned upstream tree). Where a spec
//! example is reproducible exactly on a constructed graph, the expected
//! string is asserted verbatim; where the spec example carries upstream
//! corpus numbers, the record shape/field order is asserted instead and
//! the test says so.

use ix_query::engine::*;
use ix_query::fixture::small_read_graph;
use ix_query::graph::{Edge, Graph, Node};
use ix_query::wire::render_all;
use ix_query::Engine;
use std::collections::HashMap;

fn search(g: &Graph, v: serde_json::Value) -> ix_query::Answer {
    let r: SearchReq = serde_json::from_value(v).unwrap();
    Engine::new(g).search(&r)
}
fn neighbors(g: &Graph, v: serde_json::Value) -> ix_query::Answer {
    let r: NeighborsReq = serde_json::from_value(v).unwrap();
    Engine::new(g).neighbors(&r)
}
fn impact(g: &Graph, v: serde_json::Value) -> ix_query::Answer {
    let r: ImpactReq = serde_json::from_value(v).unwrap();
    Engine::new(g).impact(&r)
}
fn context(g: &Graph, v: serde_json::Value) -> ix_query::Answer {
    let r: ContextReq = serde_json::from_value(v).unwrap();
    Engine::new(g).context(&r)
}
fn read(g: &Graph, v: serde_json::Value) -> ix_query::Answer {
    let r: ReadReq = serde_json::from_value(v).unwrap();
    Engine::new(g).read(&r)
}

fn lines(ans: &ix_query::Answer) -> Vec<String> {
    render_all(&ans.records).lines().map(|s| s.to_string()).collect()
}

/// The spec's multi-word search hint, verbatim (llm-format.md "Rows an
/// agent acts on"): header + hint, exactly as upstream prints them
/// (plus our ◆ rev=/receipt= header fields).
#[test]
fn multiword_search_hint_verbatim() {
    let g = small_read_graph();
    let ans = search(&g, serde_json::json!({"term": "workspace root"}));
    let ls = lines(&ans);
    assert_eq!(ls[0], "search count=0 candidates=0 rev=7 receipt=fixture-run-0007");
    assert_eq!(
        ls[1],
        "hint text=\"search matches one identifier by name, not a phrase. Search one word (e.g. workspace), or use ix text for a phrase.\""
    );
}

/// The spec's search row shape (llm-format.md): `search count=1
/// candidates=30` / `node name=resolveWorkspaceRoot kind=function
/// path=ix-cli/src/cli/config.ts lines=320-340 score=0.83`. Our corpus
/// has one candidate, not thirty, and our deterministic score for an
/// exact match is 1.00 — shape and field order are what's asserted.
#[test]
fn search_row_shape_matches_spec_example() {
    let mut files = HashMap::new();
    files.insert(
        "ix-cli/src/cli/config.ts".to_string(),
        "\n".repeat(319) + "export function resolveWorkspaceRoot() {}\n",
    );
    let g = Graph {
        nodes: vec![Node {
            id: "12345678-0000-4000-8000-000000000000".to_string(),
            kind: "function".to_string(),
            name: "resolveWorkspaceRoot".to_string(),
            uri: "ix-cli/src/cli/config.ts".to_string(),
            language: Some("typescript".to_string()),
            line_start: Some(320),
            line_end: Some(340),
        }],
        edges: vec![],
        files,
        rev: 1,
        receipt: "fixture-run-0001".to_string(),
    };
    let ans = search(&g, serde_json::json!({"term": "resolveWorkspaceRoot"}));
    let ls = lines(&ans);
    assert_eq!(ls[0], "search count=1 candidates=1 rev=1 receipt=fixture-run-0001");
    assert_eq!(
        ls[1],
        "node name=resolveWorkspaceRoot kind=function path=ix-cli/src/cli/config.ts lines=320-340 score=1.00"
    );
}

/// The spec's `callers` example shape (header `shown=/total=/resolved=`,
/// `ref` rows with `site=`/`snippet=` re-anchored in the file), on the
/// upstream SMALL graph: app.ts `draw` calls `paint` at line 4.
#[test]
fn callers_header_and_ref_row() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "paint", "relation": "callers"}),
    );
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "callers target=paint shown=1 total=1 resolved=1 rev=7 receipt=fixture-run-0007"
    );
    assert_eq!(
        ls[1],
        "ref name=draw kind=function path=src/app.ts lines=3-5 site=4 snippet=paint(canvas);"
    );
}

/// Callees: the site lives in the target's file, so it prints as
/// `site=path:line` (spec's site rule).
#[test]
fn callees_site_in_other_file_form() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "draw", "relation": "callees", "pick": 1}),
    );
    let ls = lines(&ans);
    // pick=1 → app.ts draw (round-robin by file puts src/app.ts first).
    assert!(ls[0].starts_with("callees target=draw shown=1 total=1"), "{}", ls[0]);
    assert_eq!(
        ls[1],
        "ref name=paint kind=function path=src/app.ts lines=7-9 site=src/app.ts:4 snippet=paint(canvas);"
    );
}

/// The spec's answered-ambiguity protocol (exit 0): diagnostic record,
/// numbered candidates with 8-char ids, hint — before the answer.
#[test]
fn answered_ambiguity_block() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "draw", "relation": "callers"}),
    );
    assert_eq!(ans.exit_code, 0);
    assert_eq!(ans.outcome, ix_query::Outcome::Ambiguous);
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "diagnostic code=ambiguous_target target=draw chosen=draw shown=2 total=2 message=\"\\\"draw\\\" matches 2 candidates; using draw (src/app.ts).\""
    );
    assert_eq!(
        ls[1],
        "candidate n=1 name=draw kind=function path=src/app.ts id=00000005"
    );
    assert_eq!(
        ls[2],
        "candidate n=2 name=draw kind=function path=src/geometry.ts id=00000004"
    );
    assert_eq!(ls[3], "hint text=\"Use --pick <n> or --path to choose another.\"");
    assert!(ls[4].starts_with("callers target=draw"), "{}", ls[4]);
    // json carries the notice beside the answer, per spec.
    assert_eq!(ans.json["resolutionNotices"][0]["code"], "ambiguous_target");
}

/// Under --strict the same ambiguity is the error record, exit 2.
#[test]
fn strict_ambiguity_is_error_exit_2() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "draw", "relation": "callers", "strict": true}),
    );
    assert_eq!(ans.exit_code, 2);
    let ls = lines(&ans);
    assert!(ls[0].starts_with("error code=ambiguous_target"), "{}", ls[0]);
    assert_eq!(ans.json["error"], "ambiguous_target");
}

/// The spec's error line, verbatim shape: `error code=unresolved_target
/// message="No entity named '...' found"`, exit 3. `vanish` is the
/// upstream fixture's canonical missing name.
#[test]
fn unresolved_target_error_line() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "vanish", "relation": "callers"}),
    );
    assert_eq!(ans.exit_code, 3);
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "error code=unresolved_target message=\"No entity named 'vanish' found\""
    );
}

/// The spec's read-cap example, verbatim (llm-format.md, `ix read`
/// section): a 1318-line symbol span starting at line 10 caps at 400
/// lines with total_lines=/span_end=/next= exactly as specified.
#[test]
fn read_cap_record_verbatim() {
    let mut content = String::new();
    for i in 1..=1400 {
        content.push_str(&format!("line {i}\n"));
    }
    let mut files = HashMap::new();
    files.insert("src/big.ts".to_string(), content);
    let g = Graph {
        nodes: vec![Node {
            id: "00000009-0000-4000-8000-000000000000".to_string(),
            kind: "function".to_string(),
            name: "bigFn".to_string(),
            uri: "src/big.ts".to_string(),
            language: Some("typescript".to_string()),
            line_start: Some(10),
            line_end: Some(1327),
        }],
        edges: vec![] as Vec<Edge>,
        files,
        rev: 3,
        receipt: "fixture-run-0003".to_string(),
    };
    let ans = read(&g, serde_json::json!({"target": "bigFn"}));
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "file path=src/big.ts line_start=10 line_end=409 target=symbol symbol=bigFn kind=function truncated=true total_lines=1318 span_end=1327 next=src/big.ts:10-1327@410 rev=3 receipt=fixture-run-0003"
    );
    // 400 content lines follow.
    assert_eq!(ls.len(), 401);
    assert_eq!(ls[1], "line n=10 text=\"line 10\"");
}

/// Following the cursor caps again with the same totals (spec).
#[test]
fn read_cursor_recaps() {
    let mut content = String::new();
    for i in 1..=1400 {
        content.push_str(&format!("line {i}\n"));
    }
    let mut files = HashMap::new();
    files.insert("src/big.ts".to_string(), content);
    let g = Graph {
        nodes: vec![Node {
            id: "00000009-0000-4000-8000-000000000000".to_string(),
            kind: "function".to_string(),
            name: "bigFn".to_string(),
            uri: "src/big.ts".to_string(),
            language: Some("typescript".to_string()),
            line_start: Some(10),
            line_end: Some(1327),
        }],
        edges: vec![],
        files,
        rev: 3,
        receipt: "fixture-run-0003".to_string(),
    };
    let ans = read(&g,
        serde_json::json!({"target": "src/big.ts:10-1327@410"}),
    );
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "file path=src/big.ts line_start=410 line_end=809 target=file-range truncated=true total_lines=1318 span_end=1327 next=src/big.ts:10-1327@810 rev=3 receipt=fixture-run-0003"
    );
}

/// read's own ambiguity record, answered at exit 0 (spec exception).
#[test]
fn read_ambiguity_exits_0() {
    let g = small_read_graph();
    let ans = read(&g, serde_json::json!({"target": "draw"}));
    assert_eq!(ans.exit_code, 0);
    let ls = lines(&ans);
    assert_eq!(ls[0], "ambiguous kind=symbol target=draw count=2");
    assert_eq!(ans.json["targetType"], "ambiguous-symbol");
}

/// A plain typed range is never capped (spec).
#[test]
fn read_plain_range() {
    let g = small_read_graph();
    let ans = read(&g,
        serde_json::json!({"target": "src/app.ts", "range": "3-5"}),
    );
    let ls = lines(&ans);
    assert_eq!(
        ls[0],
        "file path=src/app.ts line_start=3 line_end=5 target=file-range rev=7 receipt=fixture-run-0007"
    );
    assert_eq!(ls.len(), 4);
    assert!(ls[1].contains("export function draw"));
}

/// Context header + evidence shape (spec example: `context
/// target=Widget target_kind=class ... entities= relationships=
/// evidence=` then `evidence` rows), on the SMALL graph's Canvas.
#[test]
fn context_header_and_evidence() {
    let g = small_read_graph();
    let ans = context(&g, serde_json::json!({"target": "Canvas"}));
    let ls = lines(&ans);
    assert!(ls[0].starts_with(
        "context target=Canvas target_kind=class target_path=src/geometry.ts stale=false classification=current entities="
    ), "{}", ls[0]);
    assert!(ls[0].contains("terms=ENTITY,EVIDENCE,RELATIONSHIP"), "{}", ls[0]);
    assert!(ls[0].contains("rev=7 receipt=fixture-run-0007"), "{}", ls[0]);
    assert_eq!(
        ls[1],
        "evidence kind=target title=\"Canvas (class)\" path=src/geometry.ts lines=1-3"
    );
    // Relationship evidence names its endpoints (file CONTAINS Canvas).
    assert!(ls.iter().any(|l| l.contains("title=\"geometry.ts --contains--> Canvas\"")), "{ls:?}");
}

/// Impact counts record: shown/total split per list, dependents_total
/// is the one count (spec).
#[test]
fn impact_counts() {
    let g = small_read_graph();
    let ans = impact(&g, serde_json::json!({"target": "paint"}));
    let ls = lines(&ans);
    assert!(ls[0].starts_with("impact target=paint kind=function risk=low"), "{}", ls[0]);
    assert_eq!(
        ls[1],
        "counts callers=1 callees=1 shown_callers=1 shown_callees=1 dependents_total=1"
    );
    assert_eq!(ans.json["counts"]["dependents_total"], 1);
}

/// Container-qualified resolution: `Canvas.draw` means the geometry.ts
/// draw (its CONTAINS member), not the app.ts one.
#[test]
fn qualified_target_resolution() {
    let g = small_read_graph();
    let ans = neighbors(&g,
        serde_json::json!({"symbol": "Canvas.draw", "relation": "callers"}),
    );
    let ls = lines(&ans);
    // paint (app.ts) calls geometry draw → one caller, no ambiguity.
    assert!(ls[0].starts_with("callers target=Canvas.draw shown=1 total=1"), "{}", ls[0]);
    assert!(ls[1].contains("name=paint"), "{}", ls[1]);
}

/// as-of a revision the snapshot does not hold is an honest error,
/// never a silent answer from the wrong revision.
#[test]
fn as_of_unavailable_rev_errors() {
    let g = small_read_graph();
    let ans = search(
        &g,
        serde_json::json!({"term": "draw", "as_of_rev": 99}),
    );
    assert_eq!(ans.outcome, ix_query::Outcome::Error);
    assert_eq!(ans.json["error"], "revision_unavailable");
}

/// The semantic flag errors honestly instead of degrading silently.
#[test]
fn semantic_flag_errors_honestly() {
    let g = small_read_graph();
    let ans = search(
        &g,
        serde_json::json!({"term": "draw", "semantic": true}),
    );
    assert_eq!(ans.json["error"], "semantic_unavailable");
}
