//! The plan's flagged prototype (§6 risk 2, §3.2): run the ix-query
//! payloads through the estate surface-mcp projection and MEASURE
//! payload sizing.
//!
//! Method: register the ix-query organelle (fixture graph) in an
//! organelle-host `Host`, generate the MCP tool list with
//! `surface_mcp::generate_tools`, then dispatch real JSON-RPC
//! `tools/list` / `tools/call` messages through `surface_mcp::dispatch`
//! with a host-issued grant — the exact code path the stdio MCP server
//! serves. Sizes are byte lengths of: the op's `records` payload, the
//! op's `json` payload, the full serialized JSON-RPC response, and the
//! serialized `tools/list` response. Corpora: the upstream-shaped
//! SMALL fixture (6 nodes / 7 edges) and a deterministic generated
//! graph (40 files, 320 nodes / 800 edges). Run with `--nocapture` to
//! see the table; the numbers are recorded in the phase report.

use ix_query::fixture::{generated_graph, small_read_graph};
use ix_query::Graph;
use organelle_host::Host;
use serde_json::{json, Value};

struct Sizes {
    op: &'static str,
    corpus: &'static str,
    records: usize,
    json: usize,
    rpc_response: usize,
}

fn call(host: &Host, tools: &[surface_mcp::McpTool], id: u64, tool: &str, args: Value) -> Value {
    let msg = json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": tool, "arguments": args},
    });
    surface_mcp::dispatch(host, tools, &msg).expect("dispatch responds")
}

fn measure(host: &Host, tools: &[surface_mcp::McpTool], corpus: &'static str, cases: Vec<(&'static str, Value)>) -> Vec<Sizes> {
    let grant = host.issue_grant("sizing-harness", vec![], 600);
    let mut out = Vec::new();
    for (i, (op, mut args)) in cases.into_iter().enumerate() {
        args["grant"] = json!(grant);
        args["caller"] = json!("sizing-harness");
        let resp = call(host, tools, (i + 1) as u64, &format!("ix-query.{op}"), args);
        let result = &resp["result"];
        assert_eq!(result["isError"], json!(false), "op {op} errored: {resp}");
        let text = result["content"][0]["text"].as_str().unwrap();
        let payload: Value = serde_json::from_str(text).unwrap();
        out.push(Sizes {
            op,
            corpus,
            records: payload["records"].as_str().unwrap().len(),
            json: serde_json::to_string(&payload["json"]).unwrap().len(),
            rpc_response: serde_json::to_string(&resp).unwrap().len(),
        });
    }
    out
}

fn host_for(graph: Graph) -> (Host, Vec<surface_mcp::McpTool>, usize) {
    let host = Host::new();
    host.register(ix_query::organelle(graph)).unwrap();
    let tools = surface_mcp::generate_tools(&host);
    let list_msg = json!({"jsonrpc": "2.0", "id": 0, "method": "tools/list", "params": {}});
    let list_resp = surface_mcp::dispatch(&host, &tools, &list_msg).unwrap();
    let list_bytes = serde_json::to_string(&list_resp).unwrap().len();
    (host, tools, list_bytes)
}

#[test]
fn surface_projection_payload_sizing() {
    // --- SMALL fixture corpus (upstream FakeBackend shape) ---
    let small = small_read_graph();
    assert_eq!(small.nodes.len(), 6);
    assert_eq!(small.edges.len(), 7);
    let (host, tools, list_bytes) = host_for(small);
    assert_eq!(tools.len(), 5, "five ops project to five MCP tools");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "ix-query.context",
            "ix-query.impact",
            "ix-query.neighbors",
            "ix-query.read",
            "ix-query.search"
        ]
    );
    let mut all = measure(
        &host,
        &tools,
        "small(6n/7e)",
        vec![
            ("context", json!({"target": "Canvas"})),
            ("search", json!({"term": "draw"})),
            ("neighbors", json!({"symbol": "paint", "relation": "callers"})),
            ("impact", json!({"target": "paint"})),
            ("read", json!({"target": "paint"})),
        ],
    );

    // --- Generated corpus: 40 files, 320 nodes, 800 edges ---
    let gen = generated_graph(40);
    assert_eq!(gen.nodes.len(), 320);
    assert_eq!(gen.edges.len(), 800);
    let (host2, tools2, list_bytes2) = host_for(gen);
    assert_eq!(list_bytes, list_bytes2, "tool list is corpus-independent");
    all.extend(measure(
        &host2,
        &tools2,
        "generated(320n/800e)",
        vec![
            ("context", json!({"target": "Svc7"})),
            ("search", json!({"term": "run7"})),
            ("neighbors", json!({"symbol": "run7_2", "relation": "callers"})),
            ("impact", json!({"target": "run7_0"})),
            ("read", json!({"target": "run7_2"})),
        ],
    ));

    println!("\nsurface-mcp projection sizing (bytes)");
    println!("tools/list response: {list_bytes} bytes for 5 tools");
    println!("{:<10} {:<22} {:>9} {:>9} {:>13}", "op", "corpus", "records", "json", "rpc_response");
    for s in &all {
        println!(
            "{:<10} {:<22} {:>9} {:>9} {:>13}",
            s.op, s.corpus, s.records, s.json, s.rpc_response
        );
        assert!(s.records > 0, "{} records empty on {}", s.op, s.corpus);
        assert!(s.json > 0);
        // The MCP envelope (canonical-JSON text content + receipt id)
        // always exceeds the bare payloads it carries.
        assert!(s.rpc_response > s.records);
    }
    // The llm records payload is the compact form: on the generated
    // corpus it must beat the json payload for the list-shaped ops.
    let gen_search = all
        .iter()
        .find(|s| s.op == "search" && s.corpus.starts_with("generated"))
        .unwrap();
    assert!(
        gen_search.records < gen_search.json,
        "records {} !< json {}",
        gen_search.records,
        gen_search.json
    );
}
