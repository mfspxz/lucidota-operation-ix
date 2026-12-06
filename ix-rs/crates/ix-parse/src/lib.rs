//! ix-parse — OPERATION IX Phase 2: native Rust port of the extraction
//! half of Ix `core-ingestion` (upstream Apache-2.0, Copyright 2026 Ix
//! Infrastructure Inc.; see workspace LICENSE/NOTICE).
//!
//! What this crate is:
//! * Tree-sitter parsing driven by upstream's own per-language query
//!   definitions, ported mechanically (`queries/*.scm`, extracted from
//!   upstream `queries.ts` by `tools/extract_queries.py` — data, never
//!   hand-edited), for the three languages upstream tests most deeply:
//!   Rust, Python, TypeScript.
//! * Parse-level output mirroring upstream `parseFile`: entities
//!   (kind folded through upstream's `DEFINITION_KIND_MAP`), containers,
//!   and the relationships the query captures directly support
//!   (CONTAINS / CALLS / IMPORTS / EXTENDS / REFERENCES), plus Python
//!   import bindings/aliases.
//! * A deterministic compact text rendering of a parse result
//!   (`render_compact`) — this crate's own format, used by the parity
//!   harness. It is NOT upstream's `llm` query format.
//!
//! What this crate is NOT (deliberately, per the Phase 1 audit):
//! * No receiver/type inference, no qualifier substitution beyond the
//!   two naming rules upstream applies at parse level (`Self::` → the
//!   enclosing impl type; `super()` → the enclosing class's base).
//!   Typed-receiver substitution (e.g. `value.save()` → `User.save`)
//!   is the `ix-symbols` phase.
//! * No graph storage, no patch building, no resolution. Those are
//!   later crates / estate `ref-graph-store`.
//! * No syn-based Rust parsing: the estate's `ref-code-graph-parse`
//!   organelle already does Rust → graph-store assertions under a
//!   different contract (Proven/Claimed `Assertion`s, `thing_id`s).
//!   It does not satisfy this crate's contract (upstream query-capture
//!   extraction, polyglot), and this crate does not duplicate it
//!   (no syn, no assertion graph, no storage).

use std::collections::BTreeMap;
use streaming_iterator::StreamingIterator;
use tree_sitter::{Language, Node, Parser, Query, QueryCursor};

const RUST_QUERIES: &str = include_str!("../queries/rust.scm");
const PYTHON_QUERIES: &str = include_str!("../queries/python.scm");
const TYPESCRIPT_QUERIES: &str = include_str!("../queries/typescript.scm");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Rust,
    Python,
    TypeScript,
}

impl Lang {
    pub fn name(self) -> &'static str {
        match self {
            Lang::Rust => "rust",
            Lang::Python => "python",
            Lang::TypeScript => "typescript",
        }
    }
    fn language(self) -> Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        }
    }
    fn query_source(self) -> &'static str {
        match self {
            Lang::Rust => RUST_QUERIES,
            Lang::Python => PYTHON_QUERIES,
            Lang::TypeScript => TYPESCRIPT_QUERIES,
        }
    }
}

/// Upstream `DEFINITION_KIND_MAP` (core-ingestion/src/index.ts).
fn definition_kind(capture: &str) -> Option<&'static str> {
    Some(match capture {
        "definition.class" => "class",
        "definition.interface" => "interface",
        "definition.function" => "function",
        "definition.method" => "method",
        "definition.struct" => "class",
        "definition.enum" => "class",
        "definition.trait" => "trait",
        "definition.module" => "module",
        "definition.namespace" => "module",
        "definition.impl" => "class",
        "definition.type" => "class",
        "definition.property" => "function",
        "definition.const" => "constant",
        "definition.static" => "function",
        "definition.macro" => "macro",
        "definition.union" => "class",
        "definition.typedef" => "class",
        "definition.template" => "class",
        "definition.record" => "class",
        "definition.delegate" => "class",
        "definition.annotation" => "class",
        "definition.constructor" => "method",
        _ => return None,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entity {
    pub kind: String,
    pub name: String,
    /// Name of the nearest enclosing definition, if any.
    pub container: Option<String>,
    /// Container-qualified name, e.g. `Service.run`.
    pub qualified_name: String,
    pub line_start: usize,
    pub line_end: usize,
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Predicate {
    Contains,
    Calls,
    Imports,
    Extends,
    References,
}

impl Predicate {
    pub fn name(self) -> &'static str {
        match self {
            Predicate::Contains => "CONTAINS",
            Predicate::Calls => "CALLS",
            Predicate::Imports => "IMPORTS",
            Predicate::Extends => "EXTENDS",
            Predicate::References => "REFERENCES",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relationship {
    pub src: String,
    pub dst: String,
    pub predicate: Predicate,
    pub bare_call: bool,
    pub member_call: bool,
    pub import_raw: Option<String>,
    pub import_aliased: bool,
}

impl Relationship {
    fn plain(src: String, dst: String, predicate: Predicate) -> Self {
        Relationship {
            src,
            dst,
            predicate,
            bare_call: false,
            member_call: false,
            import_raw: None,
            import_aliased: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportBinding {
    pub pkg: String,
    pub local: String,
    pub imported: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseResult {
    pub file_name: String,
    pub language: Lang,
    pub entities: Vec<Entity>,
    pub relationships: Vec<Relationship>,
    pub import_bindings: Vec<ImportBinding>,
    /// Module alias -> module path (Python `import a.b as m`).
    pub import_aliases: BTreeMap<String, String>,
}

#[derive(Debug)]
pub enum ParseError {
    Language(String),
    Query(String),
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::Language(m) => write!(f, "language error: {m}"),
            ParseError::Query(m) => write!(f, "query error: {m}"),
        }
    }
}
impl std::error::Error for ParseError {}

/// One query capture, flattened to plain data:
/// (capture name, node id, start byte, end byte, node text, node kind).
type Cap = (String, usize, usize, usize, String, String);

#[derive(Debug, Clone)]
struct RawDef {
    kind: &'static str,
    name: String,
    start: usize,
    end: usize,
    line_start: usize,
    line_end: usize,
    container: Option<usize>,
}

impl RawDef {
    fn span(&self) -> usize {
        self.end - self.start
    }
}

/// Parse one source file with the ported upstream queries.
pub fn parse_file(path: &str, source: &str, lang: Lang) -> Result<ParseResult, ParseError> {
    let language = lang.language();
    let mut parser = Parser::new();
    parser
        .set_language(&language)
        .map_err(|e| ParseError::Language(e.to_string()))?;
    let tree = parser
        .parse(source, None)
        .ok_or_else(|| ParseError::Language("parser returned no tree".into()))?;
    let query = Query::new(&language, lang.query_source())
        .map_err(|e| ParseError::Query(e.to_string()))?;
    let eq_predicates = eq_predicates_by_pattern(lang.query_source());
    let capture_names: Vec<String> = query.capture_names().iter().map(|s| s.to_string()).collect();

    let bytes = source.as_bytes();
    let text = |node: Node<'_>| node.utf8_text(bytes).unwrap_or("").to_string();
    let file_name = path
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_string();

    // Collect matches first (plain data; the tree stays alive in this
    // scope for pass 5); processing is multi-pass (defs, heritage,
    // imports, references, calls).
    let mut matches: Vec<Vec<Cap>> = Vec::new();
    {
        let mut cursor = QueryCursor::new();
        let mut iter = cursor.matches(&query, tree.root_node(), bytes);
        while let Some(m) = iter.next() {
            // Evaluate (#eq? @cap "value") predicates ourselves: the Rust
            // bindings expose matches unfiltered. Only #eq? occurs in the
            // three ported query sets (Python's `super` pattern).
            let preds = eq_predicates.get(m.pattern_index);
            let mut ok = true;
            if let Some(preds) = preds {
                for (cap_name, expected) in preds {
                    let found = m.captures.iter().any(|c| {
                        capture_names[c.index as usize] == *cap_name
                            && c.node.utf8_text(bytes).unwrap_or("") == expected
                    });
                    if !found {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                continue;
            }
            let caps = m
                .captures
                .iter()
                .map(|c| {
                    (
                        capture_names[c.index as usize].clone(),
                        c.node.id(),
                        c.node.start_byte(),
                        c.node.end_byte(),
                        text(c.node),
                        c.node.kind().to_string(),
                    )
                })
                .collect::<Vec<_>>();
            matches.push(caps);
        }
    }
    fn cap<'a>(caps: &'a [Cap], name: &str) -> Option<&'a Cap> {
        caps.iter().find(|c| c.0 == name)
    }
    fn caps_named<'a>(caps: &'a [Cap], name: &str) -> Vec<&'a Cap> {
        caps.iter().filter(|c| c.0 == name).collect()
    }

    // ---- Pass 1: definitions -------------------------------------------
    let mut defs: Vec<RawDef> = Vec::new();
    for caps in &matches {
        let def_cap = caps.iter().find(|c| c.0.starts_with("definition."));
        let (Some(def_cap), Some(name_cap)) = (def_cap, cap(caps, "name")) else {
            continue;
        };
        let Some(kind) = definition_kind(&def_cap.0) else {
            continue;
        };
        let start = def_cap.2;
        let end = def_cap.3;
        if defs
            .iter()
            .any(|d: &RawDef| d.start == start && d.end == end && d.name == name_cap.4)
        {
            continue;
        }
        // Line numbers are recomputed from byte offsets below; store
        // placeholders via the name/def node rows captured from the tree
        // is not available post-hoc, so compute from source now.
        let (line_start, _) = byte_to_line(source, start);
        let (_, line_end) = byte_to_line(source, end.saturating_sub(1).max(start));
        defs.push(RawDef {
            kind,
            name: name_cap.4.clone(),
            start,
            end,
            line_start,
            line_end,
            container: None,
        });
    }
    // Containers: smallest strictly-containing def.
    for i in 0..defs.len() {
        let mut best: Option<usize> = None;
        for j in 0..defs.len() {
            if i == j {
                continue;
            }
            let (d, c) = (&defs[i], &defs[j]);
            if c.start <= d.start && d.end <= c.end && c.span() > d.span() {
                if best.map_or(true, |b| defs[b].span() > c.span()) {
                    best = Some(j);
                }
            }
        }
        defs[i].container = best;
    }
    fn qualified(defs: &[RawDef], idx: usize) -> String {
        match defs[idx].container {
            Some(c) => format!("{}.{}", qualified(defs, c), defs[idx].name),
            None => defs[idx].name.clone(),
        }
    }
    let enclosing_def = |defs: &[RawDef], pos: usize| -> Option<usize> {
        let mut best: Option<usize> = None;
        for (i, d) in defs.iter().enumerate() {
            if d.start <= pos && pos < d.end {
                if best.map_or(true, |b| defs[b].span() > d.span()) {
                    best = Some(i);
                }
            }
        }
        best
    };

    let mut entities: Vec<Entity> = Vec::new();
    // File entity (upstream emits one per parse).
    entities.push(Entity {
        kind: "file".into(),
        name: file_name.clone(),
        container: None,
        qualified_name: file_name.clone(),
        line_start: 1,
        line_end: source.matches('\n').count() + 1,
        start_byte: 0,
        end_byte: source.len(),
    });
    for (i, d) in defs.iter().enumerate() {
        entities.push(Entity {
            kind: d.kind.to_string(),
            name: d.name.clone(),
            container: d.container.map(|c| defs[c].name.clone()),
            qualified_name: qualified(&defs, i),
            line_start: d.line_start,
            line_end: d.line_end,
            start_byte: d.start,
            end_byte: d.end,
        });
    }

    let mut relationships: Vec<Relationship> = Vec::new();
    let push_rel = |r: Relationship, rels: &mut Vec<Relationship>| {
        if !rels.contains(&r) {
            rels.push(r);
        }
    };

    // CONTAINS: container (or file) -> definition.
    for d in &defs {
        let src = match d.container {
            Some(c) => defs[c].name.clone(),
            None => file_name.clone(),
        };
        push_rel(
            Relationship::plain(src, d.name.clone(), Predicate::Contains),
            &mut relationships,
        );
    }

    // ---- Pass 2: heritage (EXTENDS) ------------------------------------
    let mut extends: Vec<(String, String)> = Vec::new();
    for caps in &matches {
        if let (Some(cls), Some(ext)) = (cap(caps, "heritage.class"), cap(caps, "heritage.extends")) {
            extends.push((cls.4.clone(), ext.4.clone()));
        }
        if let (Some(cls), Some(imp)) = (
            cap(caps, "heritage.class"),
            cap(caps, "heritage.implements"),
        ) {
            extends.push((cls.4.clone(), imp.4.clone()));
        }
        if cap(caps, "heritage").is_some() {
            if let (Some(cls), Some(trt)) = (
                cap(caps, "heritage.class"),
                cap(caps, "heritage.trait"),
            ) {
                extends.push((cls.4.clone(), trt.4.clone()));
            }
        }
    }
    for (src, dst) in &extends {
        push_rel(
            Relationship::plain(src.clone(), dst.clone(), Predicate::Extends),
            &mut relationships,
        );
    }
    let base_of = |class: &str| -> Option<String> {
        extends
            .iter()
            .find(|(s, _)| s == class)
            .map(|(_, d)| d.clone())
    };

    // ---- Pass 3: imports ------------------------------------------------
    let mut import_bindings: Vec<ImportBinding> = Vec::new();
    let mut import_aliases: BTreeMap<String, String> = BTreeMap::new();
    let mut module_entities: Vec<Entity> = Vec::new();
    let normalize_module = |raw: &str| -> String {
        let unquoted = raw.trim().trim_matches('"').trim_matches('\'');
        if unquoted.starts_with('.') {
            // Relative import: upstream dstName is the final segment.
            unquoted
                .trim_start_matches('.')
                .rsplit('.')
                .next()
                .unwrap_or(unquoted)
                .to_string()
        } else {
            unquoted.to_string()
        }
    };
    for caps in &matches {
        let import_node = cap(caps, "import");
        if let Some(src_cap) = cap(caps, "import.source") {
            let raw_text = src_cap.4.clone();
            let node_kind = import_node.map(|n| n.5.clone()).unwrap_or_default();
            let _ = node_kind;
            let is_from_import = caps.iter().any(|c| c.0 == "import.names")
                || (lang == Lang::Python && raw_text.starts_with('.'));
            if lang == Lang::Python && raw_text.chars().all(|c| c == '.') {
                // `from . import x`: the names pass emits the real edges.
                continue;
            }
            let dst = normalize_module(&raw_text);
            if dst.is_empty() {
                continue;
            }
            let aliased = cap(caps, "import.alias").is_some();
            let mut rel = Relationship::plain(
                file_name.clone(),
                dst.clone(),
                Predicate::Imports,
            );
            rel.import_raw = Some(match lang {
                Lang::TypeScript => raw_text.trim_matches('"').trim_matches('\'').to_string(),
                _ => raw_text.clone(),
            });
            rel.import_aliased = aliased;
            push_rel(rel, &mut relationships);
            if let Some(alias) = cap(caps, "import.alias") {
                import_aliases.insert(alias.4.clone(), raw_text.clone());
            }
            if let Some(node) = import_node {
                let (line_start, _) = byte_to_line(source, node.2);
                let (_, line_end) = byte_to_line(source, node.3.saturating_sub(1).max(node.2));
                let ent = Entity {
                    kind: "module".into(),
                    name: dst,
                    container: None,
                    qualified_name: String::new(),
                    line_start,
                    line_end,
                    start_byte: node.2,
                    end_byte: node.3,
                };
                if !module_entities
                    .iter()
                    .any(|e: &Entity| e.name == ent.name && e.start_byte == ent.start_byte)
                {
                    module_entities.push(ent);
                }
            }
            let _ = is_from_import;
        }
        if cap(caps, "import.names").is_some() {
            if let (Some(module), Some(name)) = (
                cap(caps, "import.module"),
                cap(caps, "import.name"),
            ) {
                let module_text = module.4.clone();
                let pkg = if module_text.chars().all(|c| c == '.') {
                    format!("{}{}", module_text, name.4)
                } else {
                    module_text.clone()
                };
                let local = cap(caps, "import.local")
                    .map(|c| c.4.clone())
                    .unwrap_or_else(|| name.4.clone());
                let binding = ImportBinding {
                    pkg: pkg.clone(),
                    local,
                    imported: name.4.clone(),
                };
                if !import_bindings.contains(&binding) {
                    import_bindings.push(binding);
                }
                let mut name_rel = Relationship::plain(
                    file_name.clone(),
                    name.4.clone(),
                    Predicate::Imports,
                );
                // Upstream records the full module path as importRaw on
                // the imported-name edge (e.g. `.utils` for
                // `from . import utils`).
                name_rel.import_raw = Some(pkg.clone());
                push_rel(name_rel, &mut relationships);
                if let Some(node) = import_node {
                    let (line_start, _) = byte_to_line(source, node.2);
                    let (_, line_end) =
                        byte_to_line(source, node.3.saturating_sub(1).max(node.2));
                    let ent = Entity {
                        kind: "module".into(),
                        name: normalize_module(&pkg),
                        container: None,
                        qualified_name: String::new(),
                        line_start,
                        line_end,
                        start_byte: node.2,
                        end_byte: node.3,
                    };
                    if !ent.name.is_empty()
                        && !module_entities
                            .iter()
                            .any(|e: &Entity| e.name == ent.name && e.start_byte == ent.start_byte)
                    {
                        module_entities.push(ent);
                    }
                }
            }
        }
    }
    entities.extend(module_entities);

    // ---- Pass 4: references ---------------------------------------------
    for caps in &matches {
        if cap(caps, "definition.class").is_some() && cap(caps, "heritage.class").is_some() {
            continue;
        }
        for ty in caps_named(caps, "reference.type") {
            let src = match enclosing_def(&defs, ty.2) {
                Some(i) => qualified(&defs, i),
                None => file_name.clone(),
            };
            push_rel(
                Relationship::plain(src, ty.4.clone(), Predicate::References),
                &mut relationships,
            );
        }
    }

    // ---- Pass 5: calls ----------------------------------------------------
    // Needs real nodes (function-child shape), so re-walk the tree using
    // the captured byte ranges: find nodes by range from the root.
    let root = tree.root_node();
    // Find the deepest node with exactly this byte range. Wrapper nodes
    // (e.g. Python's `expression_statement` around a bare `call`) share
    // their child's range exactly, and the inner node is the real one.
    fn node_by_range<'a>(cur: Node<'a>, start: usize, end: usize) -> Option<Node<'a>> {
        if cur.start_byte() == start && cur.end_byte() == end {
            let mut walk = cur.walk();
            for child in cur.children(&mut walk) {
                if child.start_byte() == start && child.end_byte() == end {
                    return node_by_range(child, start, end);
                }
            }
            return Some(cur);
        }
        let mut walk = cur.walk();
        for child in cur.children(&mut walk) {
            if child.start_byte() <= start && end <= child.end_byte() {
                return node_by_range(child, start, end);
            }
        }
        None
    }
    let node_by_range = |start: usize, end: usize| node_by_range(root, start, end);
    for caps in &matches {
        let Some(name_cap) = cap(caps, "call.name") else {
            continue;
        };
        let call_node = match cap(caps, "call") {
            Some(c) => node_by_range(c.2, c.3),
            None => {
                // e.g. Python keyword-argument class references: walk up
                // from the name node to the enclosing call node.
                let name_node = node_by_range(name_cap.2, name_cap.3);
                name_node.and_then(|mut n| loop {
                    if n.kind() == "call" || n.kind() == "call_expression" {
                        break Some(n);
                    }
                    match n.parent() {
                        Some(p) => n = p,
                        None => break None,
                    }
                })
            }
        };
        let src = match enclosing_def(&defs, name_cap.2) {
            Some(i) => qualified(&defs, i),
            None => file_name.clone(),
        };
        let mut rel = Relationship::plain(src, name_cap.4.clone(), Predicate::Calls);
        if let Some(q) = cap(caps, "_qualifier") {
            let mut qualifier = q.4.clone();
            if qualifier == "Self" {
                // Upstream: a Self:: call is named by the impl type.
                // Read it from the enclosing impl_item in the syntax
                // tree — a trait impl is not a definition, so the
                // def-container rule alone cannot name it (upstream's
                // Counter case: `impl Default for Counter` methods are
                // bare-named, yet Self:: still resolves to Counter).
                if let Some(call_node) = call_node {
                    let mut n = call_node;
                    loop {
                        if n.kind() == "impl_item" {
                            if let Some(t) = n.child_by_field_name("type") {
                                qualifier = if t.kind() == "generic_type" {
                                    t.child_by_field_name("type")
                                        .map(|inner| text(inner))
                                        .unwrap_or_else(|| text(t))
                                } else {
                                    text(t)
                                };
                            }
                            break;
                        }
                        match n.parent() {
                            Some(p) => n = p,
                            None => break,
                        }
                    }
                }
            } else if qualifier == "super" {
                // Substitute the enclosing class's base, when known.
                if let Some(i) = enclosing_def(&defs, name_cap.2) {
                    if let Some(c) = defs[i].container {
                        if let Some(base) = base_of(&defs[c].name) {
                            qualifier = base;
                        }
                    }
                }
            }
            rel.dst = format!("{qualifier}.{}", name_cap.4);
        } else if let Some(call_node) = call_node {
            if let Some(func) = call_node.child_by_field_name("function") {
                if func.id() == node_by_range(name_cap.2, name_cap.3).map(|n| n.id()).unwrap_or(0) {
                    rel.bare_call = true;
                } else if func.kind() == "attribute" || func.kind() == "field_expression" {
                    rel.member_call = true;
                }
            }
        }
        push_rel(rel, &mut relationships);
    }

    entities.sort_by(|a, b| {
        a.start_byte
            .cmp(&b.start_byte)
            .then(a.name.cmp(&b.name))
            .then(a.kind.cmp(&b.kind))
    });
    for e in &mut entities {
        if e.kind == "module" {
            e.qualified_name = e.name.clone();
        }
    }
    relationships.sort_by(|a, b| {
        a.predicate
            .name()
            .cmp(b.predicate.name())
            .then(a.src.cmp(&b.src))
            .then(a.dst.cmp(&b.dst))
    });

    Ok(ParseResult {
        file_name,
        language: lang,
        entities,
        relationships,
        import_bindings,
        import_aliases,
    })
}

/// 1-based line number of a byte offset, and the line's own number again
/// (helper kept trivial: both call sites need (start_line, end_line)).
fn byte_to_line(source: &str, byte: usize) -> (usize, usize) {
    let line = source[..byte.min(source.len())].matches('\n').count() + 1;
    (line, line)
}

/// Extract `(#eq? @cap "value")` predicates per top-level query pattern,
/// in pattern order. Only #eq? occurs in the ported query sets.
fn eq_predicates_by_pattern(query_src: &str) -> Vec<Vec<(String, String)>> {
    let mut patterns: Vec<Vec<(String, String)>> = Vec::new();
    let bytes = query_src.as_bytes();
    let mut i = 0;
    let mut depth = 0usize;
    let mut cur = String::new();
    let mut in_str = false;
    let mut in_comment = false;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if in_comment {
            if c == '\n' {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if in_str {
            if depth > 0 {
                cur.push(c);
            }
            if c == '\\' {
                if i + 1 < bytes.len() && depth > 0 {
                    cur.push(bytes[i + 1] as char);
                    i += 2;
                    continue;
                }
            } else if c == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match c {
            ';' => in_comment = true,
            '"' => {
                in_str = true;
                if depth > 0 {
                    cur.push(c);
                }
            }
            '(' => {
                depth += 1;
                if depth > 0 {
                    cur.push(c);
                }
            }
            ')' => {
                if depth > 0 {
                    cur.push(c);
                }
                depth = depth.saturating_sub(1);
                if depth == 0 && !cur.is_empty() {
                    patterns.push(extract_eq(&cur));
                    cur = String::new();
                }
            }
            _ => {
                if depth > 0 {
                    cur.push(c);
                }
            }
        }
        i += 1;
    }
    patterns
}

fn extract_eq(pattern: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = pattern;
    while let Some(pos) = rest.find("#eq?") {
        rest = &rest[pos + 4..];
        let rest_trim = rest.trim_start();
        if let Some(after_at) = rest_trim.strip_prefix('@') {
            let cap_end = after_at
                .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-'))
                .unwrap_or(after_at.len());
            let cap_name = &after_at[..cap_end];
            let after_cap = after_at[cap_end..].trim_start();
            if let Some(after_quote) = after_cap.strip_prefix('"') {
                if let Some(end) = after_quote.find('"') {
                    out.push((cap_name.to_string(), after_quote[..end].to_string()));
                }
            }
        }
    }
    out
}

/// Deterministic compact rendering of a parse result (this crate's own
/// format for the parity harness; NOT upstream's `llm` format).
pub fn render_compact(result: &ParseResult) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "file={} lang={}\n",
        result.file_name,
        result.language.name()
    ));
    for e in &result.entities {
        out.push_str(&format!(
            "entity kind={} name={} container={} lines={}-{} bytes={}-{}\n",
            e.kind,
            e.name,
            e.container.as_deref().unwrap_or("-"),
            e.line_start,
            e.line_end,
            e.start_byte,
            e.end_byte
        ));
    }
    for r in &result.relationships {
        let mut line = format!(
            "rel pred={} src={} dst={}",
            r.predicate.name(),
            r.src,
            r.dst
        );
        if r.bare_call {
            line.push_str(" bare");
        }
        if r.member_call {
            line.push_str(" member");
        }
        if let Some(raw) = &r.import_raw {
            line.push_str(&format!(" raw={raw}"));
        }
        if r.import_aliased {
            line.push_str(" aliased");
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}
