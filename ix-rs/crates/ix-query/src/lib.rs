//! OPERATION IX — Agent 4 surface prototype: the `ix-query` organelle
//! (codon `iq`, plan §3.2).
//!
//! Read-only structural query ops mirroring the upstream MCP default
//! catalog — `context`, `search`, `neighbors`, `impact`, `read` — as
//! typed organelle ops with a manifest + JSON-Schema contracts. Every
//! answer's payload carries both forms the plan specifies: `records`
//! (the upstream `llm` wire format, adopted verbatim, plus the additive
//! ◆ `rev=`/`receipt=` header fields) and `json` (the same answer as
//! one JSON document).
//!
//! Capability posture: `MutationClass::ReadOnly`, no required
//! capability, no write ops in this crate — indexing (`ix-index`) is a
//! separate, later, capability-gated step.
//!
//! PROTOTYPE BOUNDARY: the engine answers from a [`Graph`] snapshot.
//! Until ix-parse + graph storage land, the snapshot is fixture data
//! shaped like the upstream FakeBackend's ReadGraph (see
//! [`fixture`]). Declared valence is therefore Candidate, not Proven.

pub mod engine;
pub mod fixture;
pub mod graph;
pub mod wire;

pub use engine::{
    Answer, ContextReq, Engine, ImpactReq, NeighborsReq, Outcome, ReadReq, SearchReq,
};
pub use graph::Graph;

use organelle_host::{CallContext, HostRef, Organelle, OrganelleError};
use organelle_manifest::{
    Authority, Contract, MutationClass, OrganelleManifest, ReceiptPolicy, Transport, Valence,
    MANIFEST_SCHEMA_VERSION, RECEIPT_ALGORITHM,
};
use serde_json::Value;
use std::sync::Arc;

pub const CODON: &str = "iq";
pub const VERSION: &str = "0.1.0";
pub const NAME: &str = "ix-query";

fn contract(op: &str, description: &str, input_schema: Value) -> Contract {
    Contract {
        op: op.to_string(),
        description: description.to_string(),
        input_schema,
        mutation_class: Some(MutationClass::ReadOnly),
        required_capability: None,
    }
}

pub fn manifest() -> OrganelleManifest {
    let query_flags = serde_json::json!({
        "kind": {"type": "string"},
        "path": {"type": "string"},
        "pick": {"type": "integer", "minimum": 1},
        "all": {"type": "boolean"},
        "strict": {"type": "boolean"},
        "as_of_rev": {"type": "integer", "minimum": 0}
    });
    let props = |base: Value| -> Value {
        let mut m = base.as_object().cloned().unwrap_or_default();
        for (k, v) in query_flags.as_object().unwrap() {
            m.entry(k.clone()).or_insert_with(|| v.clone());
        }
        Value::Object(m)
    };
    OrganelleManifest {
        schema_version: MANIFEST_SCHEMA_VERSION.to_string(),
        name: NAME.to_string(),
        codon: CODON.to_string(),
        version: VERSION.to_string(),
        description:
            "Ix-RS structural code queries (read-only prototype): context, search, neighbors, impact, read in the upstream llm wire format"
                .to_string(),
        contracts: vec![
            contract(
                "context",
                "bounded context bundle for a target or issue (parity ix_context)",
                serde_json::json!({
                    "type": "object",
                    "properties": props(serde_json::json!({
                        "target": {"type": "string"},
                        "issue": {"type": "string"},
                        "max_tokens": {"type": "integer", "minimum": 1},
                        "max_entities": {"type": "integer", "minimum": 1},
                        "max_relationships": {"type": "integer", "minimum": 0},
                        "max_evidence": {"type": "integer", "minimum": 0}
                    }))
                }),
            ),
            contract(
                "search",
                "ranked definitions for a name (parity ix_search)",
                serde_json::json!({
                    "type": "object", "required": ["term"],
                    "properties": props(serde_json::json!({
                        "term": {"type": "string"},
                        "language": {"type": "string"},
                        "limit": {"type": "integer", "minimum": 0},
                        "semantic": {"type": "boolean"}
                    }))
                }),
            ),
            contract(
                "neighbors",
                "one-hop edges of a symbol by relation (parity ix_neighbors)",
                serde_json::json!({
                    "type": "object", "required": ["symbol", "relation"],
                    "properties": props(serde_json::json!({
                        "symbol": {"type": "string"},
                        "relation": {"type": "string", "enum": ["callers", "callees", "imports", "imported_by", "overrides", "contains"]},
                        "limit": {"type": "integer", "minimum": 0},
                        "offset": {"type": "integer", "minimum": 0}
                    }))
                }),
            ),
            contract(
                "impact",
                "bounded transitive reach of a change to a target (parity ix_impact)",
                serde_json::json!({
                    "type": "object", "required": ["target"],
                    "properties": props(serde_json::json!({
                        "target": {"type": "string"},
                        "depth": {"type": "integer", "minimum": 0},
                        "limit": {"type": "integer", "minimum": 0}
                    }))
                }),
            ),
            contract(
                "read",
                "source of a symbol by name, a file, or a path:lines range; 400-line cap + next (parity ix_read)",
                serde_json::json!({
                    "type": "object", "required": ["target"],
                    "properties": props(serde_json::json!({
                        "target": {"type": "string"},
                        "range": {"type": "string"}
                    }))
                }),
            ),
        ],
        authority: Authority {
            mutation_class: MutationClass::ReadOnly,
            // Prototype over fixture data: Candidate, honestly. Proven is
            // for the integrated system over a real index.
            declared_valence: Valence::Candidate,
            required_capability: None,
            granted_capabilities: vec![],
        },
        transports: Transport::all().to_vec(),
        receipt_policy: ReceiptPolicy {
            // Plan §3.2: no per-call receipt policy for iq (high volume);
            // aggregate counters feed ix-savings. The host still emits
            // its own invocation receipts; the organelle declares no
            // content-addressed chain of its own.
            content_addressed: false,
            algorithm: RECEIPT_ALGORITHM.to_string(),
            chain: false,
        },
    }
}

pub struct IxQuery {
    manifest: OrganelleManifest,
    graph: Graph,
}

impl IxQuery {
    pub fn new(graph: Graph) -> Self {
        IxQuery {
            manifest: manifest(),
            graph,
        }
    }

    /// The prototype's default: the upstream-shaped small fixture.
    pub fn fixture_default() -> Self {
        Self::new(fixture::small_read_graph())
    }

    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Run one op directly against the engine (the same code path the
    /// organelle handle uses; the CLI and tests share it).
    pub fn run(&self, op: &str, input: &Value) -> Result<Answer, OrganelleError> {
        let engine = Engine::new(&self.graph);
        let bad = |e: serde_json::Error| {
            OrganelleError::new("validation", format!("bad input for op {op}: {e}"))
        };
        let ans = match op {
            "context" => {
                let req: ContextReq = serde_json::from_value(input.clone()).map_err(bad)?;
                engine.context(&req)
            }
            "search" => {
                let req: SearchReq = serde_json::from_value(input.clone()).map_err(bad)?;
                engine.search(&req)
            }
            "neighbors" => {
                let req: NeighborsReq = serde_json::from_value(input.clone()).map_err(bad)?;
                engine.neighbors(&req)
            }
            "impact" => {
                let req: ImpactReq = serde_json::from_value(input.clone()).map_err(bad)?;
                engine.impact(&req)
            }
            "read" => {
                let req: ReadReq = serde_json::from_value(input.clone()).map_err(bad)?;
                engine.read(&req)
            }
            _ => return Err(OrganelleError::not_found(format!("unknown op {op}"))),
        };
        Ok(ans)
    }
}

pub fn organelle(graph: Graph) -> Arc<dyn Organelle> {
    Arc::new(IxQuery::new(graph))
}

impl Organelle for IxQuery {
    fn manifest(&self) -> OrganelleManifest {
        self.manifest.clone()
    }

    fn handle(
        &self,
        _ctx: &CallContext,
        _host: &dyn HostRef,
        op: &str,
        input: Value,
    ) -> Result<Value, OrganelleError> {
        Ok(self.run(op, &input)?.to_payload())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use organelle_host::Host;

    #[test]
    fn manifest_validates_and_is_read_only() {
        let m = serde_json::to_value(manifest()).unwrap();
        assert!(organelle_manifest::validate_manifest_json(&m).is_ok());
        let mf = manifest();
        assert_eq!(mf.authority.mutation_class, MutationClass::ReadOnly);
        assert_eq!(mf.contracts.len(), 5);
        assert!(mf
            .contracts
            .iter()
            .all(|c| c.mutation_class == Some(MutationClass::ReadOnly)));
        assert!(mf
            .contracts
            .iter()
            .all(|c| c.required_capability.is_none()));
    }

    #[test]
    fn host_dispatch_search() {
        let h = Host::new();
        h.register(organelle(fixture::small_read_graph())).unwrap();
        let ctx = CallContext::new("test", vec![]);
        let out = h
            .call(&ctx, CODON, "search", serde_json::json!({"term": "draw"}))
            .unwrap()
            .output;
        assert_eq!(out["outcome"], serde_json::json!("ok"));
        assert!(out["records"].as_str().unwrap().contains("count=2"));
    }

    #[test]
    fn unknown_op_rejected() {
        let q = IxQuery::fixture_default();
        let err = q.run("map", &serde_json::json!({})).unwrap_err();
        assert_eq!(err.code, "not_found");
    }
}
