//! The five read ops of the plan's `ix-query` organelle (§3.2), answered
//! over a [`Graph`] snapshot in the upstream `llm` wire format (§3.3).
//!
//! Every answer carries both payloads the plan specifies: `records`
//! (the llm-format lines) and `json` (the same answer as one JSON
//! document), plus the additive ◆ header fields `rev=` / `receipt=`.
//!
//! Ranking: upstream's documented candidate ordering (exact >
//! qualified-segment > snake/camel-normalized > prefix/suffix >
//! edit-distance ≤2, ties in (path, line, id) order, equal-score runs
//! dealt round-robin by file) is implemented as specified. Anything
//! beyond that ordering (impact risk levels, context evidence order)
//! is independently designed and labelled as such — the upstream
//! backend is undistributed, so its internals are not parity-claimable.

use crate::graph::{Graph, Node};
use crate::wire::{error_record, short_id, Record};
use serde::Deserialize;
use serde_json::{json, Value};

pub const EXIT_OK: i32 = 0;
pub const EXIT_AMBIGUOUS: i32 = 2;
pub const EXIT_UNRESOLVED: i32 = 3;
pub const EXIT_NOT_MAPPED: i32 = 4;
pub const EXIT_OTHER: i32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    /// Answered, but a resolution notice was required (or, for `read`,
    /// an ambiguity record — which upstream answers at exit 0).
    Ambiguous,
    Error,
}

#[derive(Debug, Clone)]
pub struct Answer {
    pub records: Vec<Record>,
    pub json: Value,
    pub outcome: Outcome,
    pub exit_code: i32,
}

impl Answer {
    /// The organelle payload: dual `records` + `json`, per plan §3.2.
    pub fn to_payload(&self) -> Value {
        json!({
            "records": crate::wire::render_all(&self.records),
            "json": self.json,
            "outcome": match self.outcome {
                Outcome::Ok => "ok",
                Outcome::Ambiguous => "ambiguous",
                Outcome::Error => "error",
            },
            "exit_code": self.exit_code,
        })
    }

    fn error(slug: &str, message: &str, exit_code: i32, extra_json: Value) -> Answer {
        let mut j = json!({"error": slug, "message": message});
        if let (Some(o), Some(x)) = (j.as_object_mut(), extra_json.as_object()) {
            for (k, v) in x {
                o.insert(k.clone(), v.clone());
            }
        }
        Answer {
            records: vec![error_record(slug, message)],
            json: j,
            outcome: Outcome::Error,
            exit_code,
        }
    }

    fn unresolved(target: &str, suggestions: &[&Node]) -> Answer {
        let message = format!("No entity named '{target}' found");
        let mut ans = Answer::error(
            "unresolved_target",
            &message,
            EXIT_UNRESOLVED,
            json!({"didYouMean": suggestions.iter().map(|n| json!({
                "name": n.name, "kind": n.kind, "path": n.uri, "line": n.line_start,
            })).collect::<Vec<_>>() }),
        );
        for n in suggestions {
            ans.records.push(
                Record::new("suggestion")
                    .field("name", &n.name)
                    .field("kind", &n.kind)
                    .field("path", &n.uri)
                    .opt_num("line", n.line_start)
                    .field("id", short_id(&n.id)),
            );
        }
        ans
    }
}

// ---------------------------------------------------------------------------
// Typed op inputs (plan §3.2 schemas, read subset)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize, Default)]
pub struct ContextReq {
    pub target: Option<String>,
    pub issue: Option<String>,
    pub max_tokens: Option<u32>,
    pub max_entities: Option<usize>,
    pub max_relationships: Option<usize>,
    pub max_evidence: Option<usize>,
    pub as_of_rev: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct SearchReq {
    pub term: String,
    pub kind: Option<String>,
    pub language: Option<String>,
    pub path: Option<String>,
    pub limit: Option<usize>,
    pub semantic: Option<bool>,
    pub as_of_rev: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct NeighborsReq {
    pub symbol: String,
    pub relation: String,
    pub path: Option<String>,
    pub kind: Option<String>,
    pub pick: Option<usize>,
    pub all: Option<bool>,
    pub strict: Option<bool>,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub as_of_rev: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ImpactReq {
    pub target: String,
    pub depth: Option<u32>,
    pub limit: Option<usize>,
    pub pick: Option<usize>,
    pub all: Option<bool>,
    pub strict: Option<bool>,
    pub as_of_rev: Option<u64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ReadReq {
    pub target: String,
    pub range: Option<String>,
    pub pick: Option<usize>,
    pub path: Option<String>,
    pub as_of_rev: Option<u64>,
}

// ---------------------------------------------------------------------------
// Name matching / resolution
// ---------------------------------------------------------------------------

fn normalize(s: &str) -> String {
    s.chars()
        .filter(|c| *c != '_')
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn edit_distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0; b.len() + 1];
    for i in 1..=a.len() {
        cur[0] = i;
        for j in 1..=b.len() {
            let cost = if a[i - 1] == b[j - 1] { 0 } else { 1 };
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

/// Match tier + display score for `name` against a target segment.
/// Tiers follow upstream's documented ordering; lower is better.
fn match_tier(name: &str, segment: &str) -> Option<(u8, f64)> {
    if name == segment {
        Some((0, 1.00))
    } else if name.eq_ignore_ascii_case(segment) {
        Some((1, 0.95))
    } else if normalize(name) == normalize(segment) {
        Some((2, 0.90))
    } else if name.to_lowercase().starts_with(&segment.to_lowercase()) {
        Some((3, 0.75))
    } else if name.to_lowercase().ends_with(&segment.to_lowercase()) {
        Some((4, 0.65))
    } else if edit_distance(&name.to_lowercase(), &segment.to_lowercase()) <= 2 {
        Some((5, 0.60))
    } else {
        None
    }
}

/// Split a possibly-qualified target (`Canvas.draw`, `pkg::name`,
/// `Class#method`) into (container, last segment).
fn split_target(target: &str) -> (Option<String>, String) {
    let parts: Vec<&str> = target
        .split(|c| c == '.' || c == '#')
        .flat_map(|p| p.split("::"))
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() >= 2 {
        (
            Some(parts[parts.len() - 2].to_string()),
            parts[parts.len() - 1].to_string(),
        )
    } else {
        (None, target.to_string())
    }
}

/// Deal a (tier, path, line, id)-sorted candidate list round-robin by
/// file within each equal-tier run, per the spec's ambiguity protocol.
fn round_robin_by_file<'a>(mut cands: Vec<(u8, &'a Node)>) -> Vec<(u8, &'a Node)> {
    cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.uri.cmp(&b.1.uri))
            .then(a.1.line_start.unwrap_or(0).cmp(&b.1.line_start.unwrap_or(0)))
            .then(a.1.id.cmp(&b.1.id))
    });
    let mut out = Vec::with_capacity(cands.len());
    let mut i = 0;
    while i < cands.len() {
        let tier = cands[i].0;
        let mut j = i;
        while j < cands.len() && cands[j].0 == tier {
            j += 1;
        }
        // Bucket this tier's run by uri, preserving sorted order.
        let mut buckets: Vec<Vec<(u8, &Node)>> = Vec::new();
        for c in &cands[i..j] {
            match buckets.iter_mut().find(|b| b[0].1.uri == c.1.uri) {
                Some(b) => b.push(*c),
                None => buckets.push(vec![*c]),
            }
        }
        loop {
            let mut took = false;
            for b in buckets.iter_mut() {
                if !b.is_empty() {
                    out.push(b.remove(0));
                    took = true;
                }
            }
            if !took {
                break;
            }
        }
        i = j;
    }
    out
}

pub struct Engine<'g> {
    pub graph: &'g Graph,
}

impl<'g> Engine<'g> {
    pub fn new(graph: &'g Graph) -> Self {
        Engine { graph }
    }

    fn rev_check(&self, as_of_rev: Option<u64>) -> Option<Answer> {
        match as_of_rev {
            Some(r) if r != self.graph.rev => Some(Answer::error(
                "revision_unavailable",
                &format!(
                    "this snapshot holds rev={} only; as-of rev={} cannot be answered",
                    self.graph.rev, r
                ),
                EXIT_OTHER,
                json!({}),
            )),
            _ => None,
        }
    }

    fn passes_filters(
        &self,
        n: &Node,
        kind: Option<&str>,
        path: Option<&str>,
        language: Option<&str>,
    ) -> bool {
        if let Some(k) = kind {
            if n.kind != k {
                return false;
            }
        }
        if let Some(p) = path {
            let needle = p.replace('\\', "/").to_lowercase();
            if !n.uri.to_lowercase().contains(&needle) {
                return false;
            }
        }
        if let Some(l) = language {
            if n.language.as_deref() != Some(l) {
                return false;
            }
        }
        true
    }

    /// Ranked candidates for a target, restricted to the best match tier
    /// present (the spec's ambiguity set). Empty when nothing matches.
    fn candidates(
        &self,
        target: &str,
        kind: Option<&str>,
        path: Option<&str>,
    ) -> Vec<(u8, &'g Node)> {
        // A target that is itself a full node name (e.g. a file name
        // like `geometry.ts`) must not be split into container+segment.
        let full: Vec<(u8, &Node)> = self
            .graph
            .nodes
            .iter()
            .filter(|n| self.passes_filters(n, kind, path, None))
            .filter_map(|n| match_tier(&n.name, target).map(|t| (t.0, n)))
            .collect();
        if full.iter().any(|(t, _)| *t <= 1) {
            let ranked = round_robin_by_file(full);
            let best = ranked.first().map(|(t, _)| *t).unwrap_or(0);
            return ranked.into_iter().filter(|(t, _)| *t == best).collect();
        }
        let (container, segment) = split_target(target);
        // Qualified resolution (spec): a `Class.member` target means a
        // CONTAINS child of the class, or — when the graph has none —
        // a symbol in the class's own source file.
        let container_nodes: Vec<&Node> = match &container {
            Some(c) => self
                .graph
                .nodes
                .iter()
                .filter(|n| n.name == *c)
                .collect(),
            None => Vec::new(),
        };
        let mut scored: Vec<(u8, &Node)> = Vec::new();
        for n in self.graph.nodes.iter() {
            if !self.passes_filters(n, kind, path, None) {
                continue;
            }
            if container.is_some() {
                let contained = self
                    .graph
                    .container_of(&n.id)
                    .map(|cont| container_nodes.iter().any(|c| c.id == cont.id))
                    .unwrap_or(false);
                let same_file = container_nodes.iter().any(|c| c.uri == n.uri);
                if !contained && !same_file {
                    continue;
                }
            }
            if let Some(t) = match_tier(&n.name, &segment) {
                scored.push((t.0, n));
            }
        }
        let ranked = round_robin_by_file(scored);
        match ranked.first() {
            None => Vec::new(),
            Some((best, _)) => {
                let best = *best;
                ranked.into_iter().filter(|(t, _)| *t == best).collect()
            }
        }
    }

    fn suggestions(&self, target: &str) -> Vec<&'g Node> {
        let (_, segment) = split_target(target);
        let mut scored: Vec<(u8, &Node)> = self
            .graph
            .nodes
            .iter()
            .filter_map(|n| match_tier(&n.name, &segment).map(|t| (t.0, n)))
            .collect();
        let ranked = round_robin_by_file(scored.split_off(0));
        let mut seen = std::collections::HashSet::new();
        ranked
            .into_iter()
            .map(|(_, n)| n)
            .filter(|n| seen.insert(n.name.clone()))
            .take(5)
            .collect()
    }

    /// Resolve a target to one node, applying the spec's resolution
    /// protocol: ambiguity is answered for the top candidate with a
    /// notice (exit 0), `--strict` makes it the `ambiguous_target`
    /// error (exit 2), `--pick n` selects, an out-of-range pick errors.
    /// Returns (node, prefix records, json notices, outcome) or the
    /// failure Answer.
    fn choose(
        &self,
        target: &str,
        cands: &[(u8, &'g Node)],
        pick: Option<usize>,
        strict: bool,
    ) -> Result<(&'g Node, Vec<Record>, Vec<Value>, Outcome), Answer> {
        if cands.is_empty() {
            return Err(Answer::unresolved(target, &self.suggestions(target)));
        }
        let cand_records: Vec<Record> = cands
            .iter()
            .enumerate()
            .map(|(i, (_, n))| {
                Record::new("candidate")
                    .field("n", (i + 1).to_string())
                    .field("name", &n.name)
                    .field("kind", &n.kind)
                    .field("path", &n.uri)
                    .field("id", short_id(&n.id))
                    .opt(
                        "container",
                        self.graph
                            .container_of(&n.id)
                            .filter(|c| c.kind != "file")
                            .map(|c| c.name.clone()),
                    )
            })
            .collect();
        let cand_json: Vec<Value> = cands
            .iter()
            .map(|(_, n)| {
                json!({"name": n.name, "kind": n.kind, "path": n.uri,
                       "line": n.line_start, "id": short_id(&n.id)})
            })
            .collect();

        if let Some(p) = pick {
            if p == 0 || p > cands.len() {
                let mut ans = Answer::error(
                    "ambiguous_target",
                    &format!("--pick {p} is out of range: {target} has {} candidate(s)", cands.len()),
                    EXIT_AMBIGUOUS,
                    json!({"candidates": cand_json, "total": cands.len()}),
                );
                ans.records.extend(cand_records);
                return Err(ans);
            }
            return Ok((cands[p - 1].1, Vec::new(), Vec::new(), Outcome::Ok));
        }
        if cands.len() == 1 {
            let n = cands[0].1;
            let (_, segment) = split_target(target);
            if n.name != segment && n.name != target {
                // Fuzzy-only resolution is printed, never silent.
                let rec = Record::new("diagnostic")
                    .field("code", "fuzzy_match")
                    .field("resolution", "fuzzy")
                    .field("target", target)
                    .field("chosen", &n.name);
                return Ok((n, vec![rec], vec![json!({"code": "fuzzy_match", "target": target, "chosen": n.name})], Outcome::Ambiguous));
            }
            return Ok((n, Vec::new(), Vec::new(), Outcome::Ok));
        }
        if strict {
            let mut ans = Answer::error(
                "ambiguous_target",
                &format!("\"{target}\" matches {} candidates; retry with --pick <n>, --path or --all", cands.len()),
                EXIT_AMBIGUOUS,
                json!({"candidates": cand_json, "total": cands.len()}),
            );
            ans.records.extend(cand_records);
            return Err(ans);
        }
        // Answered ambiguity: top candidate + notice, exit 0.
        let chosen = cands[0].1;
        let mut pre = vec![Record::new("diagnostic")
            .field("code", "ambiguous_target")
            .field("target", target)
            .field("chosen", &chosen.name)
            .field("shown", cands.len().to_string())
            .field("total", cands.len().to_string())
            .field(
                "message",
                format!(
                    "\"{target}\" matches {} candidates; using {} ({}).",
                    cands.len(),
                    chosen.name,
                    chosen.uri
                ),
            )];
        pre.extend(cand_records);
        pre.push(
            Record::new("hint").field("text", "Use --pick <n> or --path to choose another."),
        );
        let notices = vec![json!({
            "code": "ambiguous_target", "target": target, "chosen": chosen.name,
            "candidates": cand_json, "total": cands.len(),
        })];
        Ok((chosen, pre, notices, Outcome::Ambiguous))
    }

    fn header_fields(&self, r: Record) -> Record {
        r.field("rev", self.graph.rev.to_string())
            .field("receipt", &self.graph.receipt)
    }

    // -----------------------------------------------------------------------
    // search
    // -----------------------------------------------------------------------

    pub fn search(&self, req: &SearchReq) -> Answer {
        if let Some(a) = self.rev_check(req.as_of_rev) {
            return a;
        }
        if req.semantic.unwrap_or(false) {
            return Answer::error(
                "semantic_unavailable",
                "semantic search is not configured in this prototype: no embedding backend is wired, and the flag never silently degrades",
                EXIT_OTHER,
                json!({}),
            );
        }
        if req.term.chars().any(|c| c.is_whitespace()) {
            // Verbatim upstream hint for the multi-word case.
            let records = vec![
                self.header_fields(
                    Record::new("search").field("count", "0").field("candidates", "0"),
                ),
                Record::new("hint").field("text", "search matches one identifier by name, not a phrase. Search one word (e.g. workspace), or use ix text for a phrase."),
            ];
            return Answer {
                records,
                json: json!({"count": 0, "candidates": 0, "results": []}),
                outcome: Outcome::Ok,
                exit_code: EXIT_OK,
            };
        }
        let mut scored: Vec<(u8, f64, &Node)> = Vec::new();
        for n in &self.graph.nodes {
            if !self.passes_filters(n, req.kind.as_deref(), req.path.as_deref(), req.language.as_deref()) {
                continue;
            }
            if let Some((tier, score)) = match_tier(&n.name, &req.term) {
                scored.push((tier, score, n));
            }
        }
        let total = scored.len();
        let ranked = round_robin_by_file(
            scored.iter().map(|(t, _, n)| (*t, *n)).collect::<Vec<_>>(),
        );
        let score_of: std::collections::HashMap<&str, f64> =
            scored.iter().map(|(_, s, n)| (n.id.as_str(), *s)).collect();
        let limit = req.limit.unwrap_or(20);
        let shown: Vec<&Node> = ranked.iter().take(limit).map(|(_, n)| *n).collect();

        let mut records = vec![self.header_fields(
            Record::new("search")
                .field("count", shown.len().to_string())
                .field("candidates", total.to_string()),
        )];
        // id= only when a row shares name+kind+path with another shown row.
        let mut key_count: std::collections::HashMap<(String, String, String), usize> =
            Default::default();
        for n in &shown {
            *key_count
                .entry((n.name.clone(), n.kind.clone(), n.uri.clone()))
                .or_default() += 1;
        }
        let mut results = Vec::new();
        for n in &shown {
            let dup = key_count[&(n.name.clone(), n.kind.clone(), n.uri.clone())] > 1;
            let mut r = Record::new("node")
                .field("name", &n.name)
                .field("kind", &n.kind)
                .field("path", &n.uri);
            if n.kind != "file" {
                if let (Some(a), Some(b)) = (n.line_start, n.line_end) {
                    r = r.field("lines", format!("{a}-{b}"));
                }
            }
            r = r.field("score", format!("{:.2}", score_of[n.id.as_str()]));
            if dup {
                r = r.field("id", short_id(&n.id));
            }
            records.push(r);
            results.push(json!({
                "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end,
                "score": score_of[n.id.as_str()],
                "id": if dup { json!(short_id(&n.id)) } else { Value::Null },
            }));
        }
        if shown.is_empty() {
            records.push(Record::new("hint").field(
                "text",
                format!("no definition named \"{}\"; try a shorter name or ixrs text.", req.term),
            ));
        }
        Answer {
            records,
            json: json!({"count": shown.len(), "candidates": total, "results": results}),
            outcome: Outcome::Ok,
            exit_code: EXIT_OK,
        }
    }

    // -----------------------------------------------------------------------
    // neighbors
    // -----------------------------------------------------------------------

    fn neighbor_rows(&self, target: &'g Node, relation: &str) -> Vec<(&'g Node, Option<String>)> {
        // (row node, via) — via only for override siblings.
        let mut rows: Vec<(&Node, Option<String>)> = Vec::new();
        match relation {
            "callers" => {
                for e in self.graph.in_edges(&target.id, "CALLS") {
                    if let Some(n) = self.graph.node(&e.src) {
                        rows.push((n, None));
                    }
                }
                for e in self.graph.in_edges(&target.id, "REFERENCES") {
                    if let Some(n) = self.graph.node(&e.src) {
                        rows.push((n, None));
                    }
                }
            }
            "callees" => {
                for e in self.graph.out_edges(&target.id, "CALLS") {
                    if let Some(n) = self.graph.node(&e.dst) {
                        rows.push((n, None));
                    }
                }
            }
            "imports" => {
                for e in self.graph.out_edges(&target.id, "IMPORTS") {
                    if let Some(n) = self.graph.node(&e.dst) {
                        rows.push((n, None));
                    }
                }
            }
            "imported_by" => {
                for e in self.graph.in_edges(&target.id, "IMPORTS") {
                    if let Some(n) = self.graph.node(&e.src) {
                        rows.push((n, None));
                    }
                }
            }
            "contains" => {
                for e in self.graph.out_edges(&target.id, "CONTAINS") {
                    if let Some(n) = self.graph.node(&e.dst) {
                        rows.push((n, None));
                    }
                }
            }
            "overrides" => {
                // Family = target's container + its EXTENDS supertypes and
                // subtypes; rows are same-named members of those containers.
                if let Some(owner) = self.graph.container_of(&target.id) {
                    if owner.kind != "file" {
                        let mut family: Vec<(&Node, &str)> = vec![(owner, "self")];
                        for e in self.graph.out_edges(&owner.id, "EXTENDS") {
                            if let Some(n) = self.graph.node(&e.dst) {
                                family.push((n, "super"));
                            }
                        }
                        for e in self.graph.in_edges(&owner.id, "EXTENDS") {
                            if let Some(n) = self.graph.node(&e.src) {
                                family.push((n, "sub"));
                            }
                        }
                        for (cont, rel) in &family {
                            for e in self.graph.out_edges(&cont.id, "CONTAINS") {
                                if let Some(n) = self.graph.node(&e.dst) {
                                    if n.id != target.id && n.name == target.name {
                                        let via = if *rel == "sub" {
                                            Some(format!("{}.{}", cont.name, target.name))
                                        } else {
                                            None
                                        };
                                        rows.push((n, via));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        let nodes: Vec<&Node> = rows.iter().map(|(n, _)| *n).collect();
        let sorted = Graph::sorted(nodes);
        // Reattach via by node id (ids are unique per node).
        let via_of: std::collections::HashMap<&str, Option<String>> =
            rows.iter().map(|(n, v)| (n.id.as_str(), v.clone())).collect();
        sorted
            .into_iter()
            .map(|n| (n, via_of[n.id.as_str()].clone()))
            .collect()
    }

    /// Find a call site of `callee_name` inside `owner`'s span in its file:
    /// prefer call syntax (`name(`, `name<`, `new Name`) over a bare use.
    fn call_site(&self, owner: &Node, callee_name: &str) -> Option<(u32, String)> {
        let content = self.graph.files.get(&owner.uri)?;
        let (lo, hi) = (owner.line_start?, owner.line_end?);
        let pats = [
            format!("{callee_name}("),
            format!("{callee_name}<"),
            format!("new {callee_name}"),
        ];
        for (i, line) in content.lines().enumerate() {
            let ln = (i + 1) as u32;
            if ln < lo || ln > hi {
                continue;
            }
            if pats.iter().any(|p| line.contains(p.as_str())) {
                return Some((ln, line.trim().to_string()));
            }
        }
        None
    }

    pub fn neighbors(&self, req: &NeighborsReq) -> Answer {
        if let Some(a) = self.rev_check(req.as_of_rev) {
            return a;
        }
        const RELATIONS: [&str; 6] = [
            "callers",
            "callees",
            "imports",
            "imported_by",
            "overrides",
            "contains",
        ];
        if !RELATIONS.contains(&req.relation.as_str()) {
            return Answer::error(
                "usage_error",
                &format!(
                    "unknown relation \"{}\"; expected one of {}",
                    req.relation,
                    RELATIONS.join(", ")
                ),
                EXIT_OTHER,
                json!({}),
            );
        }
        let cands = self.candidates(&req.symbol, req.kind.as_deref(), req.path.as_deref());
        if cands.is_empty() {
            return Answer::unresolved(&req.symbol, &self.suggestions(&req.symbol));
        }

        // Targets to answer: all candidates under --all, else the chosen one.
        let (targets, pre, notices, outcome): (
            Vec<&Node>,
            Vec<Record>,
            Vec<Value>,
            Outcome,
        ) = if req.all.unwrap_or(false) && req.pick.is_none() {
            (
                cands.iter().map(|(_, n)| *n).collect(),
                Vec::new(),
                Vec::new(),
                Outcome::Ok,
            )
        } else {
            match self.choose(&req.symbol, &cands, req.pick, req.strict.unwrap_or(false)) {
                Ok((n, pre, notices, oc)) => (vec![n], pre, notices, oc),
                Err(a) => return a,
            }
        };
        let multi = targets.len() > 1;

        // Collect the union of rows with candidate attribution.
        let mut all_rows: Vec<(&Node, Option<String>, Option<usize>)> = Vec::new();
        for (ci, t) in targets.iter().enumerate() {
            for (n, via) in self.neighbor_rows(t, &req.relation) {
                all_rows.push((n, via, if multi { Some(ci + 1) } else { None }));
            }
        }
        let total = all_rows.len();
        let offset = req.offset.unwrap_or(0);
        let limit = req.limit.unwrap_or(usize::MAX);
        let page: Vec<_> = all_rows.iter().skip(offset).take(limit).collect();
        let shown = page.len();

        let mut header = Record::new(&req.relation)
            .field("target", &req.symbol)
            .field("shown", shown.to_string())
            .field("total", total.to_string())
            .field("resolved", shown.to_string());
        if multi {
            header = header.field("candidates", targets.len().to_string());
        }
        if offset > 0 {
            header = header.field("offset", offset.to_string());
        }
        header = self.header_fields(header);

        let mut records = pre;
        records.push(header);
        if req.relation == "overrides" && total == 0 && !multi {
            let owner_is_file = targets
                .first()
                .and_then(|t| self.graph.container_of(&t.id))
                .map(|c| c.kind == "file")
                .unwrap_or(true);
            if owner_is_file {
                records.push(
                    Record::new("diagnostic")
                        .field("code", "no_owner_type")
                        .field("message", "the target is not a member of a class, interface or trait"),
                );
            }
        }
        // id= only on rows sharing name+kind+path with another shown row.
        let mut key_count: std::collections::HashMap<(String, String, String), usize> =
            Default::default();
        for (n, _, _) in &page {
            *key_count
                .entry((n.name.clone(), n.kind.clone(), n.uri.clone()))
                .or_default() += 1;
        }
        let mut json_rows = Vec::new();
        for (n, via, cand) in &page {
            let dup = key_count[&(n.name.clone(), n.kind.clone(), n.uri.clone())] > 1;
            let mut r = Record::new("ref")
                .field("name", &n.name)
                .field("kind", &n.kind)
                .field("path", &n.uri);
            if let (Some(a), Some(b)) = (n.line_start, n.line_end) {
                r = r.field("lines", format!("{a}-{b}"));
            }
            // Call-site anchoring (the graph records no site; the spec's
            // CLI re-anchors in the file on disk — our snapshot holds it).
            if req.relation == "callers" || req.relation == "imported_by" {
                let callee = targets.first().map(|t| t.name.clone()).unwrap_or_default();
                if let Some((ln, snip)) = self.call_site(n, &callee) {
                    r = r.field("site", ln.to_string()).field("snippet", snip);
                }
            }
            if req.relation == "callees" || req.relation == "imports" {
                if let Some(t) = targets.first() {
                    if let Some((ln, snip)) = self.call_site(t, &n.name) {
                        r = r
                            .field("site", format!("{}:{ln}", t.uri))
                            .field("snippet", snip);
                    }
                }
            }
            if req.relation == "overrides" {
                if let Some(owner) = self.graph.container_of(&n.id) {
                    r = r.field("owner", &owner.name);
                }
                if let Some(v) = via {
                    r = r.field("via", v);
                }
            }
            if dup {
                r = r.field("id", short_id(&n.id));
            }
            if let Some(c) = cand {
                r = r.field("candidate", c.to_string());
            }
            records.push(r);
            json_rows.push(json!({
                "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end,
                "candidate": cand, "via": via,
            }));
        }
        if shown < total {
            let mut d = Record::new("diagnostic")
                .field("code", "results_truncated")
                .field("message", format!("{total} rows; showing {shown}."));
            if offset + shown < total {
                d = d.field("next_offset", (offset + shown).to_string());
            }
            records.push(d);
        }
        let mut j = json!({
            "target": req.symbol, "relation": req.relation,
            "shown": shown, "total": total, "rows": json_rows,
        });
        if multi {
            j["resolutionMode"] = json!("all");
            j["candidates"] = json!(targets.iter().map(|t| json!({
                "name": t.name, "kind": t.kind, "path": t.uri, "id": short_id(&t.id),
            })).collect::<Vec<_>>());
        }
        if !notices.is_empty() {
            j["resolutionNotices"] = json!(notices);
        }
        Answer {
            records,
            json: j,
            outcome,
            exit_code: EXIT_OK,
        }
    }

    // -----------------------------------------------------------------------
    // impact
    // -----------------------------------------------------------------------

    fn impact_block(
        &self,
        target: &'g Node,
        depth_cap: u32,
        limit: usize,
        candidate: Option<usize>,
    ) -> (Vec<Record>, Value) {
        // Direct counts.
        let direct_callers: Vec<&Node> = Graph::sorted(
            self.graph
                .in_edges(&target.id, "CALLS")
                .chain(self.graph.in_edges(&target.id, "REFERENCES"))
                .filter_map(|e| self.graph.node(&e.src))
                .collect(),
        );
        let direct_callees: Vec<&Node> = Graph::sorted(
            self.graph
                .out_edges(&target.id, "CALLS")
                .filter_map(|e| self.graph.node(&e.dst))
                .collect(),
        );
        // Transitive dependents, BFS over incoming CALLS/REFERENCES.
        let mut depth_of: std::collections::HashMap<&str, u32> = Default::default();
        let mut frontier = vec![target.id.as_str()];
        depth_of.insert(target.id.as_str(), 0);
        let mut depth_limited = false;
        let mut truncated = false;
        for d in 1..=depth_cap {
            let mut next = Vec::new();
            for id in &frontier {
                for e in self
                    .graph
                    .in_edges(id, "CALLS")
                    .chain(self.graph.in_edges(id, "REFERENCES"))
                {
                    if !depth_of.contains_key(e.src.as_str()) {
                        if depth_of.len() >= 101 {
                            truncated = true;
                            continue;
                        }
                        depth_of.insert(e.src.as_str(), d);
                        next.push(e.src.as_str());
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            if d == depth_cap {
                // Frontier remains unexpanded at the cap: is there more?
                for id in &next {
                    let more = self
                        .graph
                        .in_edges(id, "CALLS")
                        .chain(self.graph.in_edges(id, "REFERENCES"))
                        .any(|e| !depth_of.contains_key(e.src.as_str()));
                    if more {
                        depth_limited = true;
                        break;
                    }
                }
            }
            frontier = next;
        }
        let mut dependents: Vec<(&Node, u32)> = depth_of
            .iter()
            .filter(|(id, _)| **id != target.id)
            .filter_map(|(id, d)| self.graph.node(id).map(|n| (n, *d)))
            .collect();
        dependents.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then(a.0.uri.cmp(&b.0.uri))
                .then(a.0.line_start.unwrap_or(0).cmp(&b.0.line_start.unwrap_or(0)))
                .then(a.0.id.cmp(&b.0.id))
        });
        let dependents_total = dependents.len();
        let shown_callers: Vec<&(&Node, u32)> = dependents.iter().take(limit).collect();
        let shown_callees: Vec<&&Node> = direct_callees.iter().take(limit).collect();

        // Risk/category: independently designed, deterministic (the
        // upstream backend's are not public). Labelled in the report.
        let risk = if dependents_total >= 10 {
            "high"
        } else if dependents_total >= 3 {
            "medium"
        } else {
            "low"
        };
        let cross_file = dependents.iter().any(|(n, _)| n.uri != target.uri);
        let category = if dependents_total == 0 {
            "unknown"
        } else if cross_file {
            "boundary"
        } else {
            "local"
        };

        let mut header = Record::new("impact")
            .field("target", &target.name)
            .field("kind", &target.kind)
            .opt("path", (target.kind == "file").then(|| target.uri.clone()))
            .field("risk", risk)
            .field("category", category)
            .field(
                "summary",
                format!("{dependents_total} dependent(s) at risk"),
            );
        if let Some(c) = candidate {
            header = header.field("candidate", c.to_string());
        }
        header = header.flag("depth_limited", depth_limited);
        header = self.header_fields(header);

        let mut records = vec![
            header,
            Record::new("counts")
                .field("callers", direct_callers.len().to_string())
                .field("callees", direct_callees.len().to_string())
                .field("shown_callers", shown_callers.len().to_string())
                .field("shown_callees", shown_callees.len().to_string())
                .field("dependents_total", dependents_total.to_string()),
        ];
        let mut caller_json = Vec::new();
        for (n, d) in &shown_callers {
            let mut r = Record::new("caller")
                .field("name", &n.name)
                .field("kind", &n.kind)
                .field("path", &n.uri);
            if let (Some(a), Some(b)) = (n.line_start, n.line_end) {
                r = r.field("lines", format!("{a}-{b}"));
            }
            records.push(r);
            caller_json.push(json!({
                "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end, "depth": d,
            }));
        }
        let mut callee_json = Vec::new();
        for n in &shown_callees {
            let mut r = Record::new("callee")
                .field("name", &n.name)
                .field("kind", &n.kind)
                .field("path", &n.uri);
            if let (Some(a), Some(b)) = (n.line_start, n.line_end) {
                r = r.field("lines", format!("{a}-{b}"));
            }
            records.push(r);
            callee_json.push(json!({
                "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end,
            }));
        }
        if dependents_total > shown_callers.len() {
            records.push(
                Record::new("diagnostic")
                    .field("code", "results_truncated")
                    .field(
                        "message",
                        format!(
                            "{dependents_total} dependents; showing {}. Raise --limit to see them, or page them with ix neighbors relation=callers",
                            shown_callers.len()
                        ),
                    ),
            );
        }
        if truncated {
            records.push(
                Record::new("diagnostic")
                    .field("code", "results_truncated")
                    .field("message", "dependent walk stopped at the 100-node cap"),
            );
        }
        // ◆ Deterministic explanations (plan §3.3): why each top item ranks.
        for (n, d) in shown_callers.iter().take(3) {
            records.push(
                Record::new("why")
                    .field("item", &n.name)
                    .field(
                        "reason",
                        format!("depends on {} at depth {d} via CALLS", target.name),
                    ),
            );
        }
        let j = json!({
            "target": target.name, "kind": target.kind, "risk": risk, "category": category,
            "counts": {
                "callers": direct_callers.len(), "callees": direct_callees.len(),
                "shown_callers": shown_callers.len(), "shown_callees": shown_callees.len(),
                "dependents_total": dependents_total,
            },
            "callerList": caller_json, "calleeList": callee_json,
            "depthLimited": depth_limited, "truncated": truncated,
        });
        (records, j)
    }

    pub fn impact(&self, req: &ImpactReq) -> Answer {
        if let Some(a) = self.rev_check(req.as_of_rev) {
            return a;
        }
        let cands = self.candidates(&req.target, None, None);
        if cands.is_empty() {
            return Answer::unresolved(&req.target, &self.suggestions(&req.target));
        }
        let depth = req.depth.unwrap_or(3);
        let limit = req.limit.unwrap_or(10);
        if req.all.unwrap_or(false) && req.pick.is_none() {
            let mut records = Vec::new();
            let mut results = Vec::new();
            for (i, (_, n)) in cands.iter().enumerate() {
                records.push(
                    Record::new("candidate")
                        .field("n", (i + 1).to_string())
                        .field("name", &n.name)
                        .field("kind", &n.kind)
                        .field("path", &n.uri)
                        .field("id", short_id(&n.id)),
                );
                let (recs, j) = self.impact_block(n, depth, limit, Some(i + 1));
                records.extend(recs);
                results.push(j);
            }
            return Answer {
                records,
                json: json!({"target": req.target, "resolutionMode": "all", "results": results}),
                outcome: Outcome::Ok,
                exit_code: EXIT_OK,
            };
        }
        match self.choose(&req.target, &cands, req.pick, req.strict.unwrap_or(false)) {
            Ok((n, mut pre, notices, oc)) => {
                let (recs, mut j) = self.impact_block(n, depth, limit, None);
                pre.extend(recs);
                if !notices.is_empty() {
                    j["resolutionNotices"] = json!(notices);
                }
                Answer {
                    records: pre,
                    json: j,
                    outcome: oc,
                    exit_code: EXIT_OK,
                }
            }
            Err(a) => a,
        }
    }

    // -----------------------------------------------------------------------
    // context
    // -----------------------------------------------------------------------

    pub fn context(&self, req: &ContextReq) -> Answer {
        if let Some(a) = self.rev_check(req.as_of_rev) {
            return a;
        }
        if let Some(issue) = &req.issue {
            return self.context_issue(issue);
        }
        let target_name = match &req.target {
            Some(t) => t.clone(),
            None => {
                return Answer::error(
                    "usage_error",
                    "context requires target or issue",
                    EXIT_OTHER,
                    json!({}),
                )
            }
        };
        let cands = self.candidates(&target_name, None, None);
        if cands.is_empty() {
            return Answer::unresolved(&target_name, &self.suggestions(&target_name));
        }
        let (target, pre, notices, outcome) = match self.choose(&target_name, &cands, None, false) {
            Ok(x) => x,
            Err(a) => return a,
        };

        let max_entities = req.max_entities.unwrap_or(50);
        let max_relationships = req.max_relationships.unwrap_or(100);
        let max_evidence = req.max_evidence.unwrap_or(25);
        let max_tokens = req.max_tokens.unwrap_or(3000);
        // Upstream's measured conversion: 2.14 chars/token for context.
        let char_budget = (max_tokens as f64 * 2.14) as usize;

        // Included entities in rank order: target, members, container,
        // callers, callees (deterministic; independently designed beyond
        // upstream's documented tiers — see module note).
        let mut included: Vec<&Node> = vec![target];
        let push = |n: &'g Node, inc: &mut Vec<&'g Node>| {
            if !inc.iter().any(|x| x.id == n.id) {
                inc.push(n);
            }
        };
        let members: Vec<&Node> = Graph::sorted(
            self.graph
                .out_edges(&target.id, "CONTAINS")
                .filter_map(|e| self.graph.node(&e.dst))
                .collect(),
        );
        for m in &members {
            push(m, &mut included);
        }
        if let Some(c) = self.graph.container_of(&target.id) {
            push(c, &mut included);
        }
        let callers: Vec<&Node> = Graph::sorted(
            self.graph
                .in_edges(&target.id, "CALLS")
                .filter_map(|e| self.graph.node(&e.src))
                .collect(),
        );
        for c in &callers {
            push(c, &mut included);
        }
        let callees: Vec<&Node> = Graph::sorted(
            self.graph
                .out_edges(&target.id, "CALLS")
                .filter_map(|e| self.graph.node(&e.dst))
                .collect(),
        );
        for c in &callees {
            push(c, &mut included);
        }
        let total_entities = included.len();
        let truncated_entities = total_entities.saturating_sub(max_entities);
        included.truncate(max_entities);
        let inc_ids: std::collections::HashSet<&str> =
            included.iter().map(|n| n.id.as_str()).collect();

        let mut rels: Vec<(&Node, &str, &Node)> = Vec::new();
        for e in &self.graph.edges {
            if inc_ids.contains(e.src.as_str()) && inc_ids.contains(e.dst.as_str()) {
                if let (Some(a), Some(b)) = (self.graph.node(&e.src), self.graph.node(&e.dst)) {
                    rels.push((a, e.predicate.as_str(), b));
                }
            }
        }
        rels.sort_by(|a, b| {
            a.0.uri
                .cmp(&b.0.uri)
                .then(a.2.uri.cmp(&b.2.uri))
                .then(a.1.cmp(b.1))
        });
        let total_rels = rels.len();
        let truncated_relationships = total_rels.saturating_sub(max_relationships);
        rels.truncate(max_relationships);

        // Evidence rows in tier order: target, structural (members),
        // relationships.
        let mut evidence: Vec<Record> = Vec::new();
        evidence.push(
            Record::new("evidence")
                .field("kind", "target")
                .field("title", format!("{} ({})", target.name, target.kind))
                .field("path", &target.uri)
                .opt_num("lines", target.line_start.map(|a| match target.line_end {
                    Some(b) => format!("{a}-{b}"),
                    None => format!("{a}"),
                })),
        );
        for m in &members {
            if !inc_ids.contains(m.id.as_str()) {
                continue;
            }
            evidence.push(
                Record::new("evidence")
                    .field("kind", "structural")
                    .field("title", format!("member {}", m.name))
                    .field("path", &m.uri)
                    .opt_num("lines", m.line_start.map(|a| match m.line_end {
                        Some(b) => format!("{a}-{b}"),
                        None => format!("{a}"),
                    })),
            );
        }
        for (a, pred, b) in &rels {
            evidence.push(
                Record::new("evidence")
                    .field("kind", "relationship")
                    .field(
                        "title",
                        format!("{} --{}--> {}", a.name, pred.to_lowercase(), b.name),
                    ),
            );
        }
        let total_evidence = evidence.len();
        let mut truncated_evidence = total_evidence.saturating_sub(max_evidence);
        evidence.truncate(max_evidence);

        let mut header = Record::new("context")
            .field("target", &target.name)
            .field("target_kind", &target.kind)
            .field("target_path", &target.uri)
            .field("stale", "false")
            .field("classification", "current")
            .field("entities", included.len().to_string())
            .field("relationships", rels.len().to_string())
            .field("evidence", evidence.len().to_string())
            .opt_num(
                "truncated_entities",
                (truncated_entities > 0).then_some(truncated_entities),
            )
            .opt_num(
                "truncated_relationships",
                (truncated_relationships > 0).then_some(truncated_relationships),
            )
            .opt_num(
                "truncated_evidence",
                (truncated_evidence > 0).then_some(truncated_evidence),
            )
            .field("terms", "ENTITY,EVIDENCE,RELATIONSHIP");
        header = self.header_fields(header);

        // Char budget: drop evidence rows from the end until the rendered
        // bundle fits; dropped rows count into truncated_evidence.
        let mut records = pre.clone();
        records.push(header);
        records.extend(evidence.iter().cloned());
        while crate::wire::render_all(&records).len() > char_budget && records.len() > pre.len() + 1
        {
            records.pop();
            truncated_evidence += 1;
        }
        let shown_evidence = records.len() - pre.len() - 1;
        // Rebuild the header with the final evidence/truncation counts.
        let mut header = Record::new("context")
            .field("target", &target.name)
            .field("target_kind", &target.kind)
            .field("target_path", &target.uri)
            .field("stale", "false")
            .field("classification", "current")
            .field("entities", included.len().to_string())
            .field("relationships", rels.len().to_string())
            .field("evidence", shown_evidence.to_string())
            .opt_num(
                "truncated_entities",
                (truncated_entities > 0).then_some(truncated_entities),
            )
            .opt_num(
                "truncated_relationships",
                (truncated_relationships > 0).then_some(truncated_relationships),
            )
            .opt_num(
                "truncated_evidence",
                (truncated_evidence > 0).then_some(truncated_evidence),
            )
            .field("terms", "ENTITY,EVIDENCE,RELATIONSHIP");
        header = self.header_fields(header);
        records[pre.len()] = header;

        // ◆ Deterministic explanations for the top items.
        records.push(
            Record::new("why")
                .field("item", &target.name)
                .field("reason", "the requested target (tier target)"),
        );
        if let Some(m) = members.first() {
            records.push(
                Record::new("why")
                    .field("item", &m.name)
                    .field("reason", format!("member of {} via CONTAINS (tier structural)", target.name)),
            );
        }

        let mut j = json!({
            "target": target.name, "targetKind": target.kind, "targetPath": target.uri,
            "stale": false, "classification": "current",
            "entities": included.iter().map(|n| json!({
                "id": short_id(&n.id), "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end,
            })).collect::<Vec<_>>(),
            "relationships": rels.iter().map(|(a, p, b)| json!({
                "src": short_id(&a.id), "pred": p, "dst": short_id(&b.id),
            })).collect::<Vec<_>>(),
            "evidence": shown_evidence,
            "truncated": {
                "entities": truncated_entities,
                "relationships": truncated_relationships,
                "evidence": truncated_evidence,
            },
        });
        if !notices.is_empty() {
            j["resolutionNotices"] = json!(notices);
        }
        Answer {
            records,
            json: j,
            outcome,
            exit_code: EXIT_OK,
        }
    }

    fn context_issue(&self, issue: &str) -> Answer {
        // Trusted starts: nodes whose name the issue text names (as a
        // backticked identifier or a whole token).
        let tokens: std::collections::HashSet<String> = issue
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        let mut starts: Vec<&Node> = self
            .graph
            .nodes
            .iter()
            .filter(|n| tokens.contains(&n.name))
            .collect();
        starts = Graph::sorted(starts);
        if starts.is_empty() {
            let header = self.header_fields(
                Record::new("issue")
                    .field("confidence", "low")
                    .field("reason", "no_trusted_start"),
            );
            return Answer {
                records: vec![header],
                json: json!({"kind": "issue", "confidence": "low", "starts": []}),
                outcome: Outcome::Ok,
                exit_code: EXIT_OK,
            };
        }
        let mut records = vec![self.header_fields(
            Record::new("issue").field("confidence", "high"),
        )];
        let mut starts_json = Vec::new();
        for (i, n) in starts.iter().enumerate() {
            records.push(
                Record::new("start")
                    .field("path", &n.uri)
                    .opt_num("lines", n.line_start.map(|a| match n.line_end {
                        Some(b) => format!("{a}-{b}"),
                        None => format!("{a}"),
                    }))
                    .field("name", &n.name)
                    .field("kind", &n.kind)
                    .field("why", format!("the issue names `{}`", n.name)),
            );
            let mut sj = json!({
                "name": n.name, "kind": n.kind, "path": n.uri,
                "lineStart": n.line_start, "lineEnd": n.line_end,
            });
            // used_in for the first two symbol starts.
            if i < 2 && n.kind != "file" {
                let mut files: Vec<String> = Vec::new();
                for e in self
                    .graph
                    .in_edges(&n.id, "CALLS")
                    .chain(self.graph.in_edges(&n.id, "IMPORTS"))
                    .chain(self.graph.in_edges(&n.id, "REFERENCES"))
                {
                    if let Some(src) = self.graph.node(&e.src) {
                        if src.uri != n.uri && !files.contains(&src.uri) {
                            files.push(src.uri.clone());
                        }
                    }
                }
                files.sort();
                let total = files.len();
                if total > 0 {
                    let mut r = Record::new("used_in").field("name", &n.name);
                    if total > 25 {
                        r = r.flag("widely", true);
                        sj["usedIn"] = json!({"files": [], "total": total, "widely": true});
                    } else {
                        let listed: Vec<String> = files.iter().take(5).cloned().collect();
                        r = r.field("files", listed.join(","));
                        if total > 5 {
                            r = r.field("more", (total - 5).to_string());
                        }
                        sj["usedIn"] = json!({"files": listed, "total": total});
                    }
                    r = r.field("total", total.to_string());
                    records.push(r);
                }
            }
            starts_json.push(sj);
        }
        Answer {
            records,
            json: json!({"kind": "issue", "confidence": "high", "starts": starts_json}),
            outcome: Outcome::Ok,
            exit_code: EXIT_OK,
        }
    }

    // -----------------------------------------------------------------------
    // read
    // -----------------------------------------------------------------------

    fn file_lines(&self, uri: &str) -> Option<Vec<String>> {
        self.graph
            .files
            .get(uri)
            .map(|c| c.lines().map(|s| s.to_string()).collect())
    }

    fn read_span(
        &self,
        uri: &str,
        start: u32,
        end: u32,
        target_kind: &str,
        symbol: Option<&Node>,
    ) -> Answer {
        let lines = match self.file_lines(uri) {
            Some(l) => l,
            None => {
                return Answer::error(
                    "unresolved_target",
                    &format!("file {uri} is not in the graph snapshot"),
                    EXIT_UNRESOLVED,
                    json!({"reason": "file_not_in_graph"}),
                )
            }
        };
        let file_total = lines.len() as u32;
        let span_total = end.saturating_sub(start) + 1;
        // 400-line cap (symbol/file targets); plain typed ranges are
        // handled by the caller and never reach here capped.
        let (show_end, truncated) = if span_total > 400 {
            (start + 399, true)
        } else {
            (end, false)
        };
        let mut rec = Record::new("file")
            .field("path", uri)
            .field("line_start", start.to_string())
            .field("line_end", show_end.to_string())
            .field("target", target_kind);
        if let Some(s) = symbol {
            rec = rec
                .field("symbol", &s.name)
                .field("kind", &s.kind)
                .flag("truncated", truncated)
                .opt_num("total_lines", truncated.then_some(span_total))
                .opt_num("span_end", truncated.then_some(end))
                .opt(
                    "next",
                    truncated.then(|| format!("{uri}:{start}-{end}@{}", start + 400)),
                );
        } else {
            rec = rec
                .flag("truncated", truncated)
                .opt_num("total_lines", truncated.then_some(file_total))
                .opt(
                    "next",
                    truncated.then(|| format!("{uri}:{}-{}", start + 400, end)),
                );
        }
        let mut records = vec![self.header_fields(rec)];
        let mut content = Vec::new();
        for ln in start..=show_end {
            if let Some(text) = lines.get((ln - 1) as usize) {
                records.push(
                    Record::new("line")
                        .field("n", ln.to_string())
                        .field("text", text),
                );
                content.push(text.clone());
            }
        }
        Answer {
            records,
            json: json!({
                "path": uri, "lineStart": start, "lineEnd": show_end,
                "targetType": target_kind,
                "symbol": symbol.map(|s| s.name.clone()),
                "kind": symbol.map(|s| s.kind.clone()),
                "content": content.join("\n"),
                "truncated": truncated,
                "totalLines": if truncated { json!(span_total) } else { Value::Null },
                "spanEnd": if truncated && symbol.is_some() { json!(end) } else { Value::Null },
            }),
            outcome: Outcome::Ok,
            exit_code: EXIT_OK,
        }
    }

    pub fn read(&self, req: &ReadReq) -> Answer {
        if let Some(a) = self.rev_check(req.as_of_rev) {
            return a;
        }
        let target = req.target.trim().to_string();

        // Explicit range argument against a path target.
        if let Some(range) = &req.range {
            if let Some((a, b)) = parse_range(range) {
                if let Some(uri) = self.find_file_uri(&target) {
                    return self.read_range(&uri, a, b);
                }
                return Answer::unresolved(&target, &[]);
            }
            return Answer::error(
                "usage_error",
                &format!("bad range \"{range}\"; expected <from>-<to>"),
                EXIT_OTHER,
                json!({}),
            );
        }

        // path:a-b[@from] cursor/target form.
        if let Some((uri_part, a, b, from)) = parse_path_range(&target) {
            if let Some(uri) = self.find_file_uri(&uri_part) {
                let start = from.unwrap_or(a);
                if from.is_some() {
                    // A cursor read is capped again (spec), span a..b.
                    return self.read_cursor(&uri, a, b, start);
                }
                return self.read_range(&uri, a, b);
            }
            return Answer::unresolved(&target, &[]);
        }

        // Whole-file target.
        if let Some(uri) = self.find_file_uri(&target) {
            let total = self.file_lines(&uri).map(|l| l.len() as u32).unwrap_or(0);
            if total == 0 {
                return Answer::unresolved(&target, &[]);
            }
            return self.read_span(&uri, 1, total, "file", None);
        }

        // Symbol target.
        let cands = self.candidates(&target, None, req.path.as_deref());
        if cands.is_empty() {
            let mut ans = Answer::unresolved(&target, &self.suggestions(&target));
            if target.contains('.') || target.contains('/') {
                ans.json["reason"] = json!("file_not_in_graph");
            }
            return ans;
        }
        if cands.len() > 1 && req.pick.is_none() {
            // read's own ambiguity record — answered, exit 0 (spec).
            let mut records = vec![Record::new("ambiguous")
                .field("kind", "symbol")
                .field("target", &target)
                .field("count", cands.len().to_string())];
            let mut cand_json = Vec::new();
            for (i, (_, n)) in cands.iter().enumerate() {
                records.push(
                    Record::new("candidate")
                        .field("n", (i + 1).to_string())
                        .field("name", &n.name)
                        .field("kind", &n.kind)
                        .field("path", &n.uri)
                        .field("id", short_id(&n.id)),
                );
                cand_json.push(json!({
                    "name": n.name, "kind": n.kind, "path": n.uri,
                    "line": n.line_start, "id": short_id(&n.id),
                }));
            }
            return Answer {
                records,
                json: json!({
                    "targetType": "ambiguous-symbol", "target": target,
                    "candidates": cand_json,
                }),
                outcome: Outcome::Ambiguous,
                exit_code: EXIT_OK, // spec exception: read ambiguity exits 0
            };
        }
        let pick = req.pick.unwrap_or(1);
        if pick == 0 || pick > cands.len() {
            return Answer::error(
                "ambiguous_target",
                &format!("--pick {pick} is out of range: {target} has {} candidate(s)", cands.len()),
                EXIT_AMBIGUOUS,
                json!({}),
            );
        }
        let n = cands[pick - 1].1;
        match (n.line_start, n.line_end) {
            (Some(a), Some(b)) => self.read_span(&n.uri.clone(), a, b, "symbol", Some(n)),
            _ => Answer::error(
                "unresolved_target",
                &format!("entity {} has no source span in the snapshot", n.name),
                EXIT_UNRESOLVED,
                json!({}),
            ),
        }
    }

    fn read_range(&self, uri: &str, a: u32, b: u32) -> Answer {
        let lines = match self.file_lines(uri) {
            Some(l) => l,
            None => return Answer::unresolved(uri, &[]),
        };
        let total = lines.len() as u32;
        let end = b.min(total);
        let mut records = vec![self.header_fields(
            Record::new("file")
                .field("path", uri)
                .field("line_start", a.to_string())
                .field("line_end", end.to_string())
                .field("target", "file-range"),
        )];
        let mut content = Vec::new();
        for ln in a..=end {
            if let Some(text) = lines.get((ln - 1) as usize) {
                records.push(
                    Record::new("line").field("n", ln.to_string()).field("text", text),
                );
                content.push(text.clone());
            }
        }
        Answer {
            records,
            json: json!({
                "path": uri, "lineStart": a, "lineEnd": end,
                "targetType": "file-range", "content": content.join("\n"),
                "truncated": false,
            }),
            outcome: Outcome::Ok,
            exit_code: EXIT_OK,
        }
    }

    fn read_cursor(&self, uri: &str, span_a: u32, span_b: u32, from: u32) -> Answer {
        let lines = match self.file_lines(uri) {
            Some(l) => l,
            None => return Answer::unresolved(uri, &[]),
        };
        let span_total = span_b.saturating_sub(span_a) + 1;
        let show_end = (from + 399).min(span_b);
        let truncated = show_end < span_b;
        // total_lines repeats the originating read's span total (spec:
        // the cursor record "repeats the same total_lines").
        let mut rec = Record::new("file")
            .field("path", uri)
            .field("line_start", from.to_string())
            .field("line_end", show_end.to_string())
            .field("target", "file-range")
            .flag("truncated", truncated)
            .opt_num("total_lines", Some(span_total));
        if truncated {
            rec = rec
                .opt_num("span_end", Some(span_b))
                .field("next", format!("{uri}:{span_a}-{span_b}@{}", from + 400));
        }
        let mut records = vec![self.header_fields(rec)];
        let mut content = Vec::new();
        for ln in from..=show_end {
            if let Some(text) = lines.get((ln - 1) as usize) {
                records.push(
                    Record::new("line").field("n", ln.to_string()).field("text", text),
                );
                content.push(text.clone());
            }
        }
        Answer {
            records,
            json: json!({
                "path": uri, "lineStart": from, "lineEnd": show_end,
                "targetType": "file-range", "content": content.join("\n"),
                "truncated": truncated, "totalLines": span_total, "spanEnd": span_b,
            }),
            outcome: Outcome::Ok,
            exit_code: EXIT_OK,
        }
    }

    fn find_file_uri(&self, target: &str) -> Option<String> {
        if self.graph.files.contains_key(target) {
            return Some(target.to_string());
        }
        self.graph
            .nodes
            .iter()
            .find(|n| n.kind == "file" && (n.uri == target || n.name == target))
            .map(|n| n.uri.clone())
    }
}

fn parse_range(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once('-')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// Parse `path:a-b` or `path:a-b@from`.
fn parse_path_range(target: &str) -> Option<(String, u32, u32, Option<u32>)> {
    let (path, rest) = target.rsplit_once(':')?;
    if path.is_empty() || !rest.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
        return None;
    }
    let (range, from) = match rest.split_once('@') {
        Some((r, f)) => (r, Some(f.parse().ok()?)),
        None => (rest, None),
    };
    let (a, b) = parse_range(range)?;
    Some((path.to_string(), a, b, from))
}
