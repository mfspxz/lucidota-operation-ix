//! Port of upstream `ix-cli/src/cli/output/slice.ts` (pinned commit
//! 80c278e1): cutting a ranked list to `--limit`/`--offset` and saying
//! what was left out. `shown`/`total` self-reporting lives here: `total`
//! is always the count before the cut, never the slice's length.

use crate::rows::NodeRow;

/// A list that was cut to `--limit`, and what it left behind
/// (upstream `Slice`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice<T> {
    pub rows: Vec<T>,
    pub shown: usize,
    pub total: usize,
    pub truncated: bool,
    /// Rows skipped before `rows`; `None` means 0 (upstream omits 0).
    pub offset: Option<usize>,
    pub next_offset: Option<usize>,
    /// The command that prints the next page, when the caller built one.
    pub next: Option<String>,
    /// The server cut the list before this layer saw it, so `total` is
    /// a lower bound and no `--offset` can reach past it.
    pub capped: bool,
}

/// Rank (stable), then cut, then report both numbers (upstream
/// `sliceRanked`). `limit: None` is upstream's non-finite limit.
pub fn slice_ranked<T: Clone>(
    all: &[T],
    limit: Option<usize>,
    priority: Option<fn(&T) -> i32>,
    offset: usize,
) -> Slice<T> {
    let mut ranked: Vec<T> = all.to_vec();
    if let Some(p) = priority {
        ranked.sort_by_key(|item| p(item));
    }
    let rows: Vec<T> = match limit {
        Some(l) => ranked.iter().skip(offset).take(l).cloned().collect(),
        None => ranked.iter().skip(offset).cloned().collect(),
    };
    let truncated = offset + rows.len() < all.len();
    let mut slice = Slice {
        shown: rows.len(),
        total: all.len(),
        truncated,
        rows,
        offset: None,
        next_offset: None,
        next: None,
        capped: false,
    };
    if offset > 0 {
        slice.offset = Some(offset);
    }
    // A page that printed nothing has no next page to point at.
    if truncated && !slice.rows.is_empty() {
        slice.next_offset = Some(offset + slice.rows.len());
    }
    slice
}

/// A name the extractor could not resolve to an entity — a raw id
/// standing in for a call target that was never ingested (upstream
/// `isRawIdName`).
pub fn is_raw_id_name(value: &str) -> bool {
    let b = value.as_bytes();
    let hex = |c: u8| c.is_ascii_hexdigit();
    let uuid_prefix = b.len() >= 14
        && b[..8].iter().all(|c| hex(*c))
        && b[8] == b'-'
        && b[9..13].iter().all(|c| hex(*c))
        && b[13] == b'-';
    let long_hex = b.len() >= 32 && b.iter().all(|c| hex(*c));
    uuid_prefix || long_hex
}

fn edge_row_priority(node: &NodeRow) -> i32 {
    // A dispatch row (`ix callers` through a supertype) follows direct ones.
    let dispatch = if node.dispatch_via.is_some() { 3 } else { 0 };
    let name = node.edge_name();
    let resolved = !name.is_empty() && !is_raw_id_name(&name);
    if !resolved {
        return dispatch + 2;
    }
    let path = node
        .provenance_uri
        .as_deref()
        .or(node.attrs_path.as_deref());
    dispatch + if path.is_some() { 0 } else { 1 }
}

/// Cut an edge expansion to `--limit`, keeping the rows a caller can
/// follow first (upstream `sliceEdgeResults`).
pub fn slice_edge_results(
    nodes: &[NodeRow],
    limit: Option<usize>,
    offset: usize,
    capped: bool,
) -> Slice<NodeRow> {
    let mut slice = slice_ranked(nodes, limit, Some(edge_row_priority), offset);
    if capped {
        slice.capped = true;
        slice.truncated = true;
    }
    slice
}

/// The most edges one /v1/expand call returns (upstream
/// `EXPAND_MAX_EDGES`).
pub const EXPAND_MAX_EDGES: usize = 1000;

/// Which rows a page printed: `51-100` past the first page, the bare
/// count on it (upstream `pageRange`).
pub fn page_range<T>(slice: &Slice<T>) -> String {
    let offset = slice.offset.unwrap_or(0);
    if offset > 0 && slice.shown > 0 {
        format!("{}-{}", offset + 1, offset + slice.shown)
    } else {
        format!("{}", slice.shown)
    }
}

/// What was left out, and the one flag that gets it (upstream
/// `truncationHint`). `next:` is printed only when the caller set
/// `slice.next` — how a command says it takes `--offset`.
pub fn truncation_hint<T>(slice: &Slice<T>, relation: &str) -> String {
    if slice.capped {
        return capped_hint(slice, relation);
    }
    let range = page_range(slice);
    match (&slice.next_offset, &slice.next) {
        (_, Some(next)) if slice.next_offset.is_some() => {
            format!("{} {}; showing {}. next: {}", slice.total, relation, range, next)
        }
        _ => format!(
            "{} {}; showing {}. Raise --limit to see them.",
            slice.total, relation, range
        ),
    }
}

fn capped_hint<T>(slice: &Slice<T>, relation: &str) -> String {
    let offset = slice.offset.unwrap_or(0);
    let head = format!(
        "At least {} {} (the server returns at most {} edges)",
        slice.total, relation, EXPAND_MAX_EDGES
    );
    if slice.next_offset.is_some() {
        if let Some(next) = &slice.next {
            return format!("{}; showing {}. next: {}", head, page_range(slice), next);
        }
        return format!(
            "{}; showing {}. Raise --limit, or narrow the target with --kind or --path, to see the rest.",
            head,
            page_range(slice)
        );
    }
    let page = page_range(slice);
    let where_ = if slice.shown > 0 {
        format!("showing {page}, the end of what it returned")
    } else if offset > 0 {
        format!("--offset {offset} is beyond the rows it returned")
    } else {
        "showing 0".to_string()
    };
    format!("{head}; {where_}. Narrow the target with --kind or --path to see the rest.")
}

/// The message for a page that starts at or past the end of the list
/// (upstream `pastEndMessage`).
pub fn past_end_message<T>(slice: &Slice<T>, relation: &str) -> String {
    format!(
        "{} {}; --offset {} is past the end.",
        slice.total,
        relation,
        slice.offset.unwrap_or(0)
    )
}

/// Upstream `isPastEnd`: a capped list has no known end.
pub fn is_past_end<T>(slice: &Slice<T>) -> bool {
    !slice.capped && slice.total > 0 && slice.offset.unwrap_or(0) >= slice.total
}
