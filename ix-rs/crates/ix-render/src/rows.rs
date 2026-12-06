//! Row types and location helpers: ports of upstream
//! `ix-cli/src/cli/output/rows.ts` and the row shapes in
//! `ix-cli/src/cli/output/types.ts` (pinned commit 80c278e1), reduced to
//! the fields the llm renderers read.

use crate::llm::llm_short_id;
use crate::shape::OutputShape;
use std::path::PathBuf;

/// A call/import site attached to an edge row (upstream `EdgeSite`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeSite {
    pub path: String,
    pub line: i64,
    pub snippet: Option<String>,
    pub also: Option<Vec<i64>>,
}

/// One graph row as the renderers receive it (upstream `NodeRow` /
/// `EdgeRow`): identity, display name, attrs the renderers read, and
/// provenance. Attribute labels are stored already stringified —
/// upstream's `attrLabel` stringifies number/boolean attr values, and
/// construction is where that happens here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NodeRow {
    pub id: String,
    pub kind: String,
    pub name: Option<String>,
    pub attrs_name: Option<String>,
    pub attrs_title: Option<String>,
    pub attrs_path: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
    pub provenance_uri: Option<String>,
    pub site: Option<EdgeSite>,
    pub candidate: Option<i64>,
    pub dispatch_via: Option<String>,
}

impl NodeRow {
    pub fn new(id: &str, kind: &str, name: &str) -> Self {
        NodeRow {
            id: id.to_string(),
            kind: kind.to_string(),
            name: Some(name.to_string()),
            ..Default::default()
        }
    }

    /// The name an edge row resolves by: `name`, else `attrs.name`
    /// (upstream edge renderers' `n.name || attrLabel(n.attrs?.name)`).
    pub fn edge_name(&self) -> String {
        match &self.name {
            Some(n) if !n.is_empty() => n.clone(),
            _ => self.attrs_name.clone().unwrap_or_default(),
        }
    }
}

/// A diagnostic record carried beside an answer (upstream `Diagnostic`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: String,
    pub message: String,
}

/// Where a row's entity is (upstream `rowLocation`'s result).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RowLocation {
    pub path: Option<String>,
    pub line_start: Option<i64>,
    pub line_end: Option<i64>,
}

/// Upstream `relativePath` with cwd/home passed explicitly: relative
/// paths pass through; an absolute path under cwd loses the prefix; one
/// under home becomes `~/...`; anything else stays whole.
pub fn relative_path_with(
    abs_path: Option<&str>,
    cwd: Option<&str>,
    home: Option<&str>,
) -> Option<String> {
    let p = abs_path?;
    if p.is_empty() {
        return None;
    }
    let windows_drive =
        p.len() >= 3 && p.as_bytes()[1] == b':' && (p.as_bytes()[2] == b'/' || p.as_bytes()[2] == b'\\');
    if !p.starts_with('/') && !windows_drive {
        return Some(p.to_string());
    }
    if let Some(cwd) = cwd {
        let prefix = format!("{cwd}/");
        if let Some(rest) = p.strip_prefix(&prefix) {
            return Some(rest.to_string());
        }
    }
    if let Some(home) = home {
        if !home.is_empty() && p.starts_with(home) {
            return Some(format!("~{}", &p[home.len()..]));
        }
    }
    Some(p.to_string())
}

/// `relativePath` against the process cwd and `$HOME`, as upstream does.
pub fn relative_path(abs_path: Option<&str>) -> Option<String> {
    let cwd: Option<PathBuf> = std::env::current_dir().ok();
    let cwd_s = cwd.as_ref().map(|c| c.to_string_lossy().into_owned());
    let home = std::env::var("HOME").ok();
    relative_path_with(abs_path, cwd_s.as_deref(), home.as_deref())
}

fn line_number(v: Option<i64>) -> Option<i64> {
    v.filter(|n| *n > 0)
}

/// Upstream `rowLocation`: path from provenance `source_uri`, else
/// `attrs.path`; a file row gets no span (its range is the whole file).
pub fn row_location(row: &NodeRow) -> RowLocation {
    let path = relative_path(
        row.provenance_uri
            .as_deref()
            .or(row.attrs_path.as_deref()),
    );
    if row.kind.to_lowercase() == "file" {
        return RowLocation {
            path,
            line_start: None,
            line_end: None,
        };
    }
    RowLocation {
        path,
        line_start: line_number(row.line_start),
        line_end: line_number(row.line_end),
    }
}

/// `17-145`, or `17` when the entity is one line, or nothing when unknown
/// (upstream `lineSpan`).
pub fn line_span(loc: &RowLocation) -> Option<String> {
    let start = loc.line_start?;
    match loc.line_end {
        Some(end) if end != start => Some(format!("{start}-{end}")),
        _ => Some(format!("{start}")),
    }
}

/// `path:line`, the form an editor and every agent tool cites
/// (upstream `siteLabel`).
pub fn site_label(site: &EdgeSite) -> String {
    format!("{}:{}", site.path, site.line)
}

/// Upstream `disambiguatingIds`: the ids a list of rows should print —
/// only where another row in the same answer shares the row's key
/// (name, kind, path), or on every row when `--fields id` was asked for.
pub fn disambiguating_ids<T>(
    rows: &[T],
    key: impl Fn(&T) -> String,
    id: impl Fn(&T) -> Option<&str>,
    shape: &OutputShape,
) -> Vec<Option<String>> {
    let wanted = shape
        .requested_fields()
        .map(|f| f.iter().any(|k| k == "id"))
        .unwrap_or(false);
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for row in rows {
        *counts.entry(key(row)).or_insert(0) += 1;
    }
    rows.iter()
        .map(|row| {
            if wanted || counts.get(&key(row)).copied().unwrap_or(0) > 1 {
                llm_short_id(id(row))
            } else {
                None
            }
        })
        .collect()
}
