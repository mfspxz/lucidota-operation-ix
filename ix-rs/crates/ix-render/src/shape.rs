//! Port of upstream `ix-cli/src/cli/output-shape.ts`'s `--fields`
//! projection (pinned commit 80c278e1). Upstream keeps the shape in a
//! module global set once per run; here it is an explicit value the
//! renderers take, which is the same behaviour with the state visible.
//!
//! The projection applies to rows, never to a header: `shown=`, `total=`
//! and `truncated=` are the answer's own bookkeeping.

use crate::llm::LlmField;

/// The caller's `--fields` request, if any.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputShape {
    pub fields: Option<Vec<String>>,
}

impl OutputShape {
    /// No projection: every field renders.
    pub fn all() -> Self {
        OutputShape { fields: None }
    }

    /// Parse a `--fields path,name` value (upstream `parseFields`):
    /// comma-split, trimmed, empties dropped; nothing left means all.
    pub fn from_fields_arg(raw: Option<&str>) -> Self {
        let names: Vec<String> = raw
            .unwrap_or("")
            .split(',')
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty())
            .collect();
        OutputShape {
            fields: if names.is_empty() { None } else { Some(names) },
        }
    }

    /// The fields the caller asked for, or `None` for all of them
    /// (upstream `requestedFields`).
    pub fn requested_fields(&self) -> Option<&[String]> {
        self.fields.as_deref()
    }

    pub fn wants(&self, key: &str) -> bool {
        match &self.fields {
            None => true,
            Some(f) => f.iter().any(|k| k == key),
        }
    }
}

/// Keep only the requested fields of one row, in the order the caller
/// named them (upstream `projectRow`). A name no row carries is dropped
/// rather than emitted empty. With no projection, pairs pass through.
pub fn project_row(shape: &OutputShape, pairs: Vec<LlmField>) -> Vec<LlmField> {
    let Some(wanted) = &shape.fields else {
        return pairs;
    };
    let mut out = Vec::new();
    for key in wanted {
        if let Some(p) = pairs.iter().find(|(k, _)| k == key) {
            out.push(p.clone());
        }
    }
    out
}
