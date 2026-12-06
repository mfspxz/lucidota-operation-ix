//! `ixrs` — the Ix-RS CLI skeleton (plan §3.1).
//!
//! Parity rule: every upstream OSS command name is registered. The five
//! commands backed by the `ix-query` organelle in this prototype —
//! `context`, `search`, `neighbors`, `impact`, `read` — run for real
//! (in-process, through organelle-host, so the CLI exercises the same
//! dispatch path as surface-mcp). All other registered commands are
//! explicitly unimplemented: they print the honest `not_implemented`
//! error slug in the run's format and exit 1. Nothing fakes success.
//!
//! The shared query-flag block (`--format/--pretty/--quiet/--fields/
//! --limit/--path/--kind/--pick/--strict/--all/--as-of/--include-tests/
//! --tests-only`) is parsed once for the implemented commands.
//!
//! Graph source: the upstream-shaped small fixture by default; set
//! `IXRS_GRAPH=<path.json>` to load a snapshot in the ReadGraph shape
//! (`{nodes, edges, files, rev, receipt}`).
//!
//! Renderer boundary: `--format llm` and `json` are the spec formats.
//! The `text` renderer is a minimal prototype (it prints the record
//! stream, which is already line-oriented); upstream's human tables
//! are later work and are not claimed here.

use ix_query::{fixture, Graph};
use organelle_host::{CallContext, Host};
use serde_json::{json, Map, Value};
use std::process::ExitCode;

/// The upstream OSS command registry (plan §1.2): (name, implemented here).
const COMMANDS: &[(&str, bool)] = &[
    // Start-here composites
    ("overview", false),
    ("explain", false),
    ("impact", true),
    ("context", true),
    ("rank", false),
    ("inventory", false),
    ("around", false),
    // Find & read
    ("search", true),
    ("locate", false),
    ("text", false),
    ("read", true),
    ("entity", false),
    // Relationships (neighbors is the MCP-catalog op; also a CLI command here)
    ("neighbors", true),
    ("callers", false),
    ("callees", false),
    ("overrides", false),
    ("implementations", false),
    ("trace", false),
    ("contains", false),
    ("imports", false),
    ("imported-by", false),
    ("depends", false),
    // History & change
    ("history", false),
    ("diff", false),
    ("conflicts", false),
    ("patches", false),
    // Architecture
    ("smells", false),
    ("subsystems", false),
    ("stats", false),
    // Build the graph (ix-index: a separate later step)
    ("map", false),
    ("watch", false),
    ("ingest", false),
    // Setup & health
    ("status", false),
    ("doctor", false),
    ("verify", false),
    ("capabilities", false),
    ("docker", false),
    ("view", false),
    ("mcp", false),
    ("install", false),
    ("config", false),
    ("savings", false),
    ("help", true),
    ("upgrade", false),
    ("reset", false),
    ("hook", false),
    // OSS fallbacks + deprecated
    ("note", false),
    ("session", false),
    ("query", false),
    ("init", false),
];

fn is_implemented(name: &str) -> Option<bool> {
    COMMANDS.iter().find(|(n, _)| *n == name).map(|(_, i)| *i)
}

#[derive(Debug, Clone, PartialEq)]
enum Format {
    Text,
    Json,
    Llm,
}

#[derive(Debug, Default, Clone)]
struct QueryFlags {
    format: Option<Format>,
    pretty: bool,
    quiet: bool,
    fields: Option<Vec<String>>,
    limit: Option<usize>,
    path: Option<String>,
    kind: Option<String>,
    pick: Option<usize>,
    strict: bool,
    all: bool,
    as_of_rev: Option<u64>,
    include_tests: bool,
    tests_only: bool,
    // Per-command flags (context / neighbors / read / impact)
    max_tokens: Option<u32>,
    max_entities: Option<usize>,
    max_relationships: Option<usize>,
    max_evidence: Option<usize>,
    relation: Option<String>,
    depth: Option<u32>,
    offset: Option<usize>,
    range: Option<String>,
    semantic: bool,
    language: Option<String>,
    from_issue: Option<String>,
}

struct Parsed {
    flags: QueryFlags,
    positionals: Vec<String>,
}

fn parse_flags(args: &[String]) -> Result<Parsed, String> {
    let mut f = QueryFlags::default();
    let mut pos = Vec::new();
    let mut i = 0;
    let take = |i: &mut usize, name: &str| -> Result<String, String> {
        *i += 1;
        args.get(*i)
            .cloned()
            .ok_or_else(|| format!("flag {name} requires a value"))
    };
    while i < args.len() {
        let a = &args[i];
        // Support --flag=value as well as --flag value.
        let (flag, inline_val) = match a.split_once('=') {
            Some((k, v)) if k.starts_with("--") => (k.to_string(), Some(v.to_string())),
            _ => (a.clone(), None),
        };
        let val = |i: &mut usize, name: &str| -> Result<String, String> {
            match &inline_val {
                Some(v) => Ok(v.clone()),
                None => take(i, name),
            }
        };
        match flag.as_str() {
            "--format" => {
                f.format = Some(match val(&mut i, "--format")?.as_str() {
                    "text" => Format::Text,
                    "json" => Format::Json,
                    "llm" => Format::Llm,
                    other => return Err(format!("unknown --format {other}")),
                })
            }
            "--pretty" => f.pretty = true,
            "--quiet" => f.quiet = true,
            "--fields" => {
                f.fields = Some(
                    val(&mut i, "--fields")?
                        .split(',')
                        .map(|s| s.trim().to_string())
                        .collect(),
                )
            }
            "--limit" => f.limit = Some(val(&mut i, "--limit")?.parse().map_err(|_| "bad --limit")?),
            "--path" => f.path = Some(val(&mut i, "--path")?),
            "--kind" => f.kind = Some(val(&mut i, "--kind")?),
            "--pick" => f.pick = Some(val(&mut i, "--pick")?.parse().map_err(|_| "bad --pick")?),
            "--strict" => f.strict = true,
            "--all" => f.all = true,
            "--as-of" | "--as-of-rev" => {
                f.as_of_rev = Some(val(&mut i, "--as-of")?.parse().map_err(|_| "bad --as-of")?)
            }
            "--include-tests" => f.include_tests = true,
            "--tests-only" => f.tests_only = true,
            "--max-tokens" => {
                f.max_tokens = Some(val(&mut i, "--max-tokens")?.parse().map_err(|_| "bad --max-tokens")?)
            }
            "--max-entities" => {
                f.max_entities = Some(val(&mut i, "--max-entities")?.parse().map_err(|_| "bad --max-entities")?)
            }
            "--max-relationships" => {
                f.max_relationships =
                    Some(val(&mut i, "--max-relationships")?.parse().map_err(|_| "bad --max-relationships")?)
            }
            "--max-evidence" => {
                f.max_evidence =
                    Some(val(&mut i, "--max-evidence")?.parse().map_err(|_| "bad --max-evidence")?)
            }
            "--relation" => f.relation = Some(val(&mut i, "--relation")?),
            "--depth" => f.depth = Some(val(&mut i, "--depth")?.parse().map_err(|_| "bad --depth")?),
            "--offset" => f.offset = Some(val(&mut i, "--offset")?.parse().map_err(|_| "bad --offset")?),
            "--range" => f.range = Some(val(&mut i, "--range")?),
            "--semantic" => f.semantic = true,
            "--language" => f.language = Some(val(&mut i, "--language")?),
            "--from-issue" => f.from_issue = Some(val(&mut i, "--from-issue")?),
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            _ => pos.push(a.clone()),
        }
        i += 1;
    }
    Ok(Parsed {
        flags: f,
        positionals: pos,
    })
}

fn resolve_format(f: &QueryFlags) -> Format {
    if let Some(fmt) = &f.format {
        return fmt.clone();
    }
    if let Ok(v) = std::env::var("IXRS_FORMAT") {
        return match v.as_str() {
            "json" => Format::Json,
            "llm" => Format::Llm,
            _ => Format::Text,
        };
    }
    Format::Text
}

fn load_graph() -> Result<Graph, String> {
    match std::env::var("IXRS_GRAPH") {
        Ok(path) => {
            let text = std::fs::read_to_string(&path)
                .map_err(|e| format!("cannot read IXRS_GRAPH {path}: {e}"))?;
            serde_json::from_str(&text).map_err(|e| format!("IXRS_GRAPH {path} is not a graph snapshot: {e}"))
        }
        Err(_) => Ok(fixture::small_read_graph()),
    }
}

/// Split one rendered record line into (kind, [(key, value)...]) with the
/// wire quoting rules reversed — enough for --quiet / --fields projection.
fn split_record(line: &str) -> (String, Vec<(String, String)>) {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if in_q {
            if c == '\\' {
                if let Some(n) = chars.next() {
                    cur.push(match n {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                }
            } else if c == '"' {
                in_q = false;
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            in_q = true;
        } else if c == ' ' {
            if !cur.is_empty() {
                parts.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    let kind = parts.first().cloned().unwrap_or_default();
    let fields = parts
        .iter()
        .skip(1)
        .filter_map(|p| p.split_once('=').map(|(k, v)| (k.to_string(), v.to_string())))
        .collect();
    (kind, fields)
}

/// Apply --quiet (drop hint/candidate detail, keep the ambiguity notice
/// line itself) and --fields (project data-row fields; self-reporting
/// fields shown=/total=/truncated= always survive) to a record stream.
fn project_records(records: &str, flags: &QueryFlags) -> String {
    let mut out = String::new();
    for line in records.lines() {
        let (kind, fields) = split_record(line);
        if flags.quiet && kind == "hint" {
            continue;
        }
        if flags.quiet && kind == "candidate" {
            continue;
        }
        if let Some(want) = &flags.fields {
            let keep: Vec<&(String, String)> = fields
                .iter()
                .filter(|(k, _)| {
                    want.iter().any(|w| w == k)
                        || matches!(k.as_str(), "shown" | "total" | "truncated" | "count" | "candidates")
                })
                .collect();
            out.push_str(&kind);
            for (k, v) in keep {
                out.push(' ');
                out.push_str(k);
                out.push('=');
                out.push_str(&ix_query::wire::fmt_value(v));
            }
            out.push('\n');
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

fn print_error(format: &Format, slug: &str, message: &str) {
    match format {
        Format::Json => {
            println!(
                "{}",
                serde_json::to_string(&json!({"error": slug, "message": message})).unwrap()
            );
        }
        _ => {
            println!(
                "{}",
                ix_query::wire::error_record(slug, message).render()
            );
        }
    }
}

fn print_help(topic: Option<&str>) {
    match topic {
        Some(t) => match is_implemented(t) {
            Some(true) => println!("{t}: implemented in this prototype (backed by the ix-query organelle)"),
            Some(false) => {
                println!("{t}: registered for parity; NOT implemented in this prototype (honest not_implemented slug at run time)")
            }
            None => println!("{t}: not a registered ixrs command"),
        },
        None => {
            println!("ixrs — Ix-RS CLI (surface prototype)");
            println!("implemented: context search neighbors impact read help");
            println!("registered, not implemented:");
            let names: Vec<&str> = COMMANDS
                .iter()
                .filter(|(_, i)| !i)
                .map(|(n, _)| *n)
                .collect();
            println!("  {}", names.join(" "));
        }
    }
}

fn build_input(cmd: &str, parsed: &Parsed) -> Result<Value, String> {
    let f = &parsed.flags;
    let mut m = Map::new();
    let mut put = |k: &str, v: Value| {
        if !v.is_null() {
            m.insert(k.to_string(), v);
        }
    };
    let pos = |i: usize| parsed.positionals.get(i).cloned();
    match cmd {
        "context" => {
            if let Some(file) = &f.from_issue {
                let text = std::fs::read_to_string(file)
                    .map_err(|e| format!("cannot read --from-issue {file}: {e}"))?;
                put("issue", json!(text));
            } else if let Some(t) = pos(0) {
                put("target", json!(t));
            } else {
                return Err("context requires a target or --from-issue <file>".to_string());
            }
            put("max_tokens", json!(f.max_tokens));
            put("max_entities", json!(f.max_entities));
            put("max_relationships", json!(f.max_relationships));
            put("max_evidence", json!(f.max_evidence));
        }
        "search" => {
            let term = pos(0).ok_or("search requires a term")?;
            put("term", json!(term));
            put("language", json!(f.language));
            put("semantic", if f.semantic { json!(true) } else { Value::Null });
        }
        "neighbors" => {
            let symbol = pos(0).ok_or("neighbors requires a symbol")?;
            let relation = f
                .relation
                .clone()
                .ok_or("neighbors requires --relation <callers|callees|imports|imported_by|overrides|contains>")?;
            put("symbol", json!(symbol));
            put("relation", json!(relation));
            put("offset", json!(f.offset));
        }
        "impact" => {
            let target = pos(0).ok_or("impact requires a target")?;
            put("target", json!(target));
            put("depth", json!(f.depth));
        }
        "read" => {
            let target = pos(0).ok_or("read requires a target")?;
            put("target", json!(target));
            put("range", json!(f.range));
        }
        _ => unreachable!(),
    }
    // Shared query-flag block.
    put("kind", json!(f.kind));
    put("path", json!(f.path));
    put("pick", json!(f.pick));
    put("limit", json!(f.limit));
    put("as_of_rev", json!(f.as_of_rev));
    if f.all {
        put("all", json!(true));
    }
    if f.strict {
        put("strict", json!(true));
    }
    Ok(Value::Object(m))
}

fn main() -> ExitCode {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let cmd = match argv.first() {
        Some(c) => c.clone(),
        None => {
            print_help(None);
            return ExitCode::from(0);
        }
    };
    let rest: Vec<String> = argv.iter().skip(1).cloned().collect();

    if cmd == "help" {
        print_help(rest.first().map(|s| s.as_str()));
        return ExitCode::from(0);
    }

    // Format is needed even for error paths; parse flags leniently first.
    let parsed = match parse_flags(&rest) {
        Ok(p) => p,
        Err(e) => {
            print_error(&Format::Llm, "usage_error", &e);
            return ExitCode::from(1);
        }
    };
    let format = resolve_format(&parsed.flags);

    match is_implemented(&cmd) {
        None => {
            print_error(&format, "usage_error", &format!("unknown command \"{cmd}\""));
            return ExitCode::from(1);
        }
        Some(false) => {
            print_error(
                &format,
                "not_implemented",
                &format!("ixrs: '{cmd}' is registered for parity but not implemented in this prototype"),
            );
            return ExitCode::from(1);
        }
        Some(true) => {}
    }

    let graph = match load_graph() {
        Ok(g) => g,
        Err(e) => {
            print_error(&format, "usage_error", &e);
            return ExitCode::from(1);
        }
    };
    let input = match build_input(&cmd, &parsed) {
        Ok(v) => v,
        Err(e) => {
            print_error(&format, "usage_error", &e);
            return ExitCode::from(1);
        }
    };

    // Dispatch through organelle-host, the same path surface-mcp uses.
    let host = Host::new();
    if let Err(e) = host.register(ix_query::organelle(graph)) {
        eprintln!("ixrs: ix-query failed to register: {e:?}");
        return ExitCode::from(1);
    }
    let ctx = CallContext::new("ixrs", vec![]);
    let ok = match host.call(&ctx, ix_query::CODON, &cmd, input) {
        Ok(ok) => ok,
        Err(e) => {
            print_error(&format, "backend_error", &format!("{:?}: {}", e.verdict, e.reason));
            return ExitCode::from(1);
        }
    };
    let payload = ok.output;
    let exit = payload["exit_code"].as_i64().unwrap_or(0) as u8;
    match format {
        Format::Json => {
            let j = &payload["json"];
            if parsed.flags.pretty {
                println!("{}", serde_json::to_string_pretty(j).unwrap());
            } else {
                println!("{}", serde_json::to_string(j).unwrap());
            }
        }
        Format::Llm | Format::Text => {
            let records = payload["records"].as_str().unwrap_or("");
            print!("{}", project_records(records, &parsed.flags));
        }
    }
    ExitCode::from(exit)
}
