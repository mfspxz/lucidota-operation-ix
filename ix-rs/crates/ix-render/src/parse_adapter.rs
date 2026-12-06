//! Adapter from ix-parse output to render rows: this is where
//! "entities/relations from ix-parse" meet the llm renderers.
//!
//! ix-parse entities carry no graph id yet (ids are minted by the
//! storage layer, a later phase), so node rows have an empty id and the
//! renderers omit `id=` — the honest rendering of a parse-level entity,
//! not a placeholder. Relationship rows are keyed by the qualified
//! names ix-parse emits; a row's display name/kind/span are read off
//! the entity with that qualified name when the parse produced one.

use crate::rows::NodeRow;
use ix_parse::{ParseResult, Predicate};

/// Every entity in a parse result as a `node` row, in parse order.
pub fn entities_to_node_rows(result: &ParseResult) -> Vec<NodeRow> {
    result
        .entities
        .iter()
        .map(|e| NodeRow {
            id: String::new(),
            kind: e.kind.clone(),
            name: Some(e.name.clone()),
            attrs_name: None,
            attrs_title: None,
            attrs_path: None,
            line_start: Some(e.line_start as i64),
            line_end: Some(e.line_end as i64),
            provenance_uri: Some(result.file_name.clone()),
            site: None,
            candidate: None,
            dispatch_via: None,
        })
        .collect()
}

/// The rows of one relationship answer: for `predicate` edges touching
/// `target` (a container-qualified name, e.g. `Counter.build`).
///
/// - `Predicate::Calls` / `References` / `Extends`: rows are the sources
///   of edges whose dst is the target (the `callers` direction).
/// - `Predicate::Imports`: rows are the destinations of edges whose src
///   is the target (what the target imports), matching upstream's
///   `imports` direction.
/// - `Predicate::Contains`: rows are the destinations contained by the
///   target.
pub fn relationship_rows(
    result: &ParseResult,
    predicate: Predicate,
    target: &str,
) -> Vec<NodeRow> {
    let mut rows = Vec::new();
    for rel in &result.relationships {
        if rel.predicate != predicate {
            continue;
        }
        let other = match predicate {
            Predicate::Calls | Predicate::References | Predicate::Extends => {
                if rel.dst != target {
                    continue;
                }
                &rel.src
            }
            Predicate::Imports | Predicate::Contains => {
                if rel.src != target {
                    continue;
                }
                &rel.dst
            }
        };
        rows.push(row_for_qualified(result, other));
    }
    rows
}

fn row_for_qualified(result: &ParseResult, qualified: &str) -> NodeRow {
    if let Some(e) = result
        .entities
        .iter()
        .find(|e| e.qualified_name == qualified)
    {
        return NodeRow {
            id: String::new(),
            kind: e.kind.clone(),
            name: Some(e.name.clone()),
            attrs_name: None,
            attrs_title: None,
            attrs_path: None,
            line_start: Some(e.line_start as i64),
            line_end: Some(e.line_end as i64),
            provenance_uri: Some(result.file_name.clone()),
            site: None,
            candidate: None,
            dispatch_via: None,
        };
    }
    // No entity carries this name (a call to an external or unresolved
    // target): the row is the qualified name itself, with no location.
    let plain = qualified
        .rsplit(['.', ':', '/'])
        .next()
        .unwrap_or(qualified)
        .to_string();
    NodeRow {
        name: Some(plain),
        ..Default::default()
    }
}
