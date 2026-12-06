//! The graph snapshot the query engine answers from.
//!
//! The shape mirrors the upstream FakeBackend's `ReadGraph`
//! (`ix-cli/src/cli/__tests__/helpers/fake-backend.ts` in the pinned
//! upstream tree): nodes `{id, kind, name, uri, attrs{language,
//! line_start, line_end}}`, edges `{id, src, dst, predicate}`, and a
//! `files` map of source text per uri — so fixtures shaped like the
//! upstream test backend drop in unchanged, and the ix-parse /
//! graph-storage output can adopt the same shape when it lands.
//!
//! `rev` / `receipt` are the ◆ estate additions of the surface plan
//! (§3.3): in production they are the graph revision and the Proof
//! Ledger receipt id of the `ix-index` run that produced the snapshot.
//! In fixtures they are fixture constants and are labelled as such.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Node {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub uri: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub line_start: Option<u32>,
    #[serde(default)]
    pub line_end: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Edge {
    pub id: String,
    pub src: String,
    pub dst: String,
    /// CALLS | IMPORTS | CONTAINS | EXTENDS | REFERENCES (upstream predicates).
    pub predicate: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    /// Source text per uri, for `read` and call-site anchoring.
    #[serde(default)]
    pub files: HashMap<String, String>,
    /// Graph revision stamped on answer headers (`rev=`).
    pub rev: u64,
    /// Receipt id of the index run that produced this snapshot (`receipt=`).
    pub receipt: String,
}

impl Graph {
    pub fn node(&self, id: &str) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }

    /// The node that CONTAINS `node_id` (its class/file), if any.
    pub fn container_of(&self, node_id: &str) -> Option<&Node> {
        self.edges
            .iter()
            .find(|e| e.predicate == "CONTAINS" && e.dst == node_id)
            .and_then(|e| self.node(&e.src))
    }

    /// Outgoing edges of a predicate from `src`.
    pub fn out_edges<'a>(&'a self, src: &'a str, predicate: &'a str) -> impl Iterator<Item = &'a Edge> {
        self.edges
            .iter()
            .filter(move |e| e.src == src && e.predicate == predicate)
    }

    /// Incoming edges of a predicate to `dst`.
    pub fn in_edges<'a>(&'a self, dst: &'a str, predicate: &'a str) -> impl Iterator<Item = &'a Edge> {
        self.edges
            .iter()
            .filter(move |e| e.dst == dst && e.predicate == predicate)
    }

    /// Deterministic node ordering used everywhere a list is emitted:
    /// (uri, line_start, id) — the spec's candidate tie-break order.
    pub fn sorted<'a>(mut nodes: Vec<&'a Node>) -> Vec<&'a Node> {
        nodes.sort_by(|a, b| {
            a.uri
                .cmp(&b.uri)
                .then(a.line_start.unwrap_or(0).cmp(&b.line_start.unwrap_or(0)))
                .then(a.id.cmp(&b.id))
        });
        nodes
    }
}
