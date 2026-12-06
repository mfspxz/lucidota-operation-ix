//! Fixture corpora.
//!
//! `small_read_graph` is the upstream FakeBackend's `SMALL_READ_GRAPH`
//! transcribed field-for-field (same ids, kinds, spans, edges and file
//! contents) from `ix-cli/src/cli/__tests__/helpers/fake-backend.ts` in
//! the pinned upstream tree (`ix-infrastructure/Ix @ 80c278e1`,
//! Apache-2.0; see the workspace LICENSE/NOTICE). It is deliberately
//! adversarial in the ways the upstream authors chose: `draw` is
//! ambiguous (one definition per file), `paint` resolves uniquely, and
//! nothing is named `vanish`.
//!
//! `generated_graph` is a deterministic synthetic corpus (no randomness)
//! used only to measure payload sizing at a larger scale.

use crate::graph::{Edge, Graph, Node};
use std::collections::HashMap;

/// Upstream's fixed UUID shape: the first 8 chars differ per entity.
fn gid(n: u32) -> String {
    format!("{n:08}-0000-4000-8000-000000000000")
}

fn node(id: u32, kind: &str, name: &str, uri: &str, ls: u32, le: u32) -> Node {
    Node {
        id: gid(id),
        kind: kind.to_string(),
        name: name.to_string(),
        uri: uri.to_string(),
        language: Some("typescript".to_string()),
        line_start: Some(ls),
        line_end: Some(le),
    }
}

/// The upstream SMALL_READ_GRAPH, verbatim in shape and content.
/// Fixture provenance constants: `rev=7`, `receipt=fixture-run-0007` —
/// in production these come from an `ix-index` run; here they are
/// fixture labels, not ledger ids.
pub fn small_read_graph() -> Graph {
    let geometry_ts = [
        "export class Canvas {",
        "  width = 0;",
        "}",
        "",
        "export function draw(canvas: Canvas): void {",
        "  canvas.width += 1;",
        "}",
        "",
    ]
    .join("\n");
    let app_ts = [
        "import { Canvas, draw as drawShape } from \"./geometry\";",
        "",
        "export function draw(canvas: Canvas): void {",
        "  paint(canvas);",
        "}",
        "",
        "export function paint(canvas: Canvas): void {",
        "  drawShape(canvas);",
        "}",
        "",
    ]
    .join("\n");

    let nodes = vec![
        node(1, "file", "geometry.ts", "src/geometry.ts", 1, 7),
        node(2, "file", "app.ts", "src/app.ts", 1, 9),
        node(3, "class", "Canvas", "src/geometry.ts", 1, 3),
        node(4, "function", "draw", "src/geometry.ts", 5, 7),
        node(5, "function", "draw", "src/app.ts", 3, 5),
        node(6, "function", "paint", "src/app.ts", 7, 9),
    ];
    let edge = |id: u32, src: u32, dst: u32, pred: &str| Edge {
        id: gid(id),
        src: gid(src),
        dst: gid(dst),
        predicate: pred.to_string(),
    };
    let edges = vec![
        edge(101, 1, 3, "CONTAINS"),
        edge(102, 1, 4, "CONTAINS"),
        edge(103, 2, 5, "CONTAINS"),
        edge(104, 2, 6, "CONTAINS"),
        edge(105, 2, 1, "IMPORTS"),
        edge(106, 5, 6, "CALLS"),
        edge(107, 6, 4, "CALLS"),
    ];
    let mut files = HashMap::new();
    files.insert("src/geometry.ts".to_string(), geometry_ts);
    files.insert("src/app.ts".to_string(), app_ts);
    Graph {
        nodes,
        edges,
        files,
        rev: 7,
        receipt: "fixture-run-0007".to_string(),
    }
}

/// Deterministic synthetic corpus for payload sizing: `n_files` modules,
/// each with one class and six functions in a call chain, files importing
/// the next module in a ring. Node/edge counts are exact functions of
/// `n_files` (asserted in the sizing test).
pub fn generated_graph(n_files: u32) -> Graph {
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut files = HashMap::new();
    let mut nid = 0u32;
    let mut eid = 100_000u32;
    let mut next_id = || {
        nid += 1;
        nid
    };
    let mut next_eid = || {
        eid += 1;
        eid
    };

    // First pass: allocate ids per file so cross-file edges can point.
    struct FileIds {
        file: u32,
        class: u32,
        fns: Vec<u32>,
    }
    let mut alloc: Vec<FileIds> = Vec::new();
    for _ in 0..n_files {
        let file = next_id();
        let class = next_id();
        let mut fns = Vec::new();
        for _ in 0..6 {
            fns.push(next_id());
        }
        alloc.push(FileIds { file, class, fns });
    }

    for (i, a) in alloc.iter().enumerate() {
        let uri = format!("src/gen/mod_{i:02}.ts");
        let mut lines: Vec<String> = Vec::new();
        nodes.push(node(a.file, "file", &format!("mod_{i:02}.ts"), &uri, 1, 21));
        lines.push(format!("// module {i}"));
        nodes.push(node(a.class, "class", &format!("Svc{i}"), &uri, 2, 20));
        lines.push(format!("export class Svc{i} {{"));
        for (j, f) in a.fns.iter().enumerate() {
            let ls = 3 + (j as u32) * 3;
            nodes.push(node(*f, "function", &format!("run{i}_{j}"), &uri, ls, ls + 2));
            lines.push(format!("export function run{i}_{j}(x: number): number {{"));
            lines.push(format!("  return step(x, {j});"));
            lines.push("}".to_string());
            let e1 = next_eid();
            edges.push(Edge {
                id: gid(e1),
                src: gid(a.file),
                dst: gid(*f),
                predicate: "CONTAINS".to_string(),
            });
            if j + 1 < a.fns.len() {
                let e2 = next_eid();
                edges.push(Edge {
                    id: gid(e2),
                    src: gid(*f),
                    dst: gid(a.fns[j + 1]),
                    predicate: "CALLS".to_string(),
                });
            }
        }
        lines.push("}".to_string());
        // Class contains its methods too (container-qualified resolution).
        for f in &a.fns {
            let e = next_eid();
            edges.push(Edge {
                id: gid(e),
                src: gid(a.class),
                dst: gid(*f),
                predicate: "CONTAINS".to_string(),
            });
        }
        let e = next_eid();
        edges.push(Edge {
            id: gid(e),
            src: gid(a.file),
            dst: gid(a.class),
            predicate: "CONTAINS".to_string(),
        });
        // Ring imports + cross-file call from the chain tail.
        let nxt = &alloc[(i + 1) % alloc.len()];
        let e = next_eid();
        edges.push(Edge {
            id: gid(e),
            src: gid(a.file),
            dst: gid(nxt.file),
            predicate: "IMPORTS".to_string(),
        });
        let e = next_eid();
        edges.push(Edge {
            id: gid(e),
            src: gid(*a.fns.last().unwrap()),
            dst: gid(nxt.fns[0]),
            predicate: "CALLS".to_string(),
        });
        files.insert(uri, lines.join("\n"));
    }

    Graph {
        nodes,
        edges,
        files,
        rev: 42,
        receipt: "fixture-run-0042".to_string(),
    }
}
