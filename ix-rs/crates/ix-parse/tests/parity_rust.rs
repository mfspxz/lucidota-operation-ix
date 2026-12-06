//! Compatibility tests ported from upstream
//! `core-ingestion/src/__tests__/queries.rust.test.ts` (Apache-2.0,
//! Copyright 2026 Ix Infrastructure Inc.). Each test cites the upstream
//! case it ports and asserts the same entities/relationships, at the
//! parse level this crate implements. Upstream assertions about
//! resolution tiers are out of scope here (ix-symbols phase).

use ix_parse::{parse_file, Lang, Predicate};

fn rels(src: &str) -> Vec<(String, String, Predicate, bool, bool)> {
    let r = parse_file("/repo/test.rs", src, Lang::Rust).unwrap();
    r.relationships
        .iter()
        .map(|x| {
            (
                x.src.clone(),
                x.dst.clone(),
                x.predicate,
                x.bare_call,
                x.member_call,
            )
        })
        .collect()
}

fn has_rel(
    rels: &[(String, String, Predicate, bool, bool)],
    src: &str,
    dst: &str,
    pred: Predicate,
) -> bool {
    rels.iter()
        .any(|(s, d, p, _, _)| s == src && d == dst && *p == pred)
}

// Upstream: 'captures structs, enums, traits, functions, and imports'
#[test]
fn rust_definitions_and_imports() {
    let src = r#"
use std::collections::HashMap;

pub struct Config {
    name: String,
}

pub enum Status {
    Ok,
    Err,
}

pub trait Runner {
    fn run(&self);
}

pub fn create() -> Config {
    Config { name: String::new() }
}
"#;
    let r = parse_file("/repo/lib.rs", src, Lang::Rust).unwrap();
    let names: Vec<&str> = r.entities.iter().map(|e| e.name.as_str()).collect();
    for expected in ["Config", "Status", "Runner", "create"] {
        assert!(names.contains(&expected), "missing entity {expected}: {names:?}");
    }
    assert!(
        r.relationships.iter().any(|x| x.predicate == Predicate::Imports
            && x.dst.contains("HashMap")),
        "expected IMPORTS edge containing HashMap: {:?}",
        r.relationships
    );
}

// Upstream: 'captures REFERENCES for bare type fields (regression guard)'
#[test]
fn rust_references_bare_field() {
    let rels = rels("struct Foo {\n    count: Count,\n}\n");
    assert!(has_rel(&rels, "Foo", "Count", Predicate::References));
}

// Upstream: 'captures REFERENCES for &Type and &mut Type fields (Bug 1)'
#[test]
fn rust_references_reference_type_field() {
    let rels = rels("struct Searcher<'a> {\n    matcher: &'a Config,\n}\n");
    assert!(has_rel(&rels, "Searcher", "Config", Predicate::References));
}

// Upstream: 'captures REFERENCES for Box<Type> and other generic wrapper fields (Bug 1)'
#[test]
fn rust_references_generic_wrapper_field() {
    let rels = rels("struct Foo {\n    matcher: Box<Matcher>,\n}\n");
    assert!(has_rel(&rels, "Foo", "Matcher", Predicate::References));
}

// Upstream: 'captures REFERENCES for impl Trait parameters (Bug 1 — abstract_type)'
#[test]
fn rust_references_impl_trait_param() {
    let rels = rels("fn run(s: impl Sink) {\n}\n");
    assert!(has_rel(&rels, "run", "Sink", Predicate::References));
}

// Upstream: 'captures REFERENCES for dyn Trait fields (Bug 1 — dynamic_type)'
#[test]
fn rust_references_dyn_trait_field() {
    let rels = rels("struct Foo {\n    matcher: Box<dyn Matcher>,\n}\n");
    assert!(has_rel(&rels, "Foo", "Matcher", Predicate::References));
}

// Upstream: 'captures qualified CALLS for scoped constructor calls (Bug 2 — @_qualifier)'
#[test]
fn rust_calls_scoped_constructor() {
    let rels = rels("fn make() {\n    let s = SearcherBuilder::new();\n}\n");
    assert!(has_rel(&rels, "make", "SearcherBuilder.new", Predicate::Calls));
}

// Upstream: 'captures simple (unqualified) calls unaffected by Bug 2 fix'
#[test]
fn rust_calls_bare() {
    let rels = rels("fn make() {\n    foo();\n}\n");
    assert!(
        rels.iter().any(|(s, d, p, bare, _)| s == "make"
            && d == "foo"
            && *p == Predicate::Calls
            && *bare),
        "expected bare CALLS make->foo: {rels:?}"
    );
}

// Upstream: 'captures method calls unaffected by Bug 2 fix'
#[test]
fn rust_calls_method() {
    let rels = rels("fn make(b: Builder) {\n    b.build();\n}\n");
    assert!(
        rels.iter().any(|(s, d, p, _, member)| s == "make"
            && d == "build"
            && *p == Predicate::Calls
            && *member),
        "expected member CALLS make->build: {rels:?}"
    );
}

// Upstream: 'names a Self:: call by the impl type'
#[test]
fn rust_calls_self_named_by_impl_type() {
    let src = r#"
pub struct Counter;

impl Counter {
    pub fn build() -> Self {
        Self::fresh()
    }
    fn fresh() -> Self {
        Counter
    }
}

impl Default for Counter {
    fn default() -> Self {
        Self::build()
    }
}
"#;
    let rels = rels(src);
    assert!(has_rel(&rels, "Counter.build", "Counter.fresh", Predicate::Calls));
    assert!(has_rel(&rels, "default", "Counter.build", Predicate::Calls));
    assert!(
        !rels
            .iter()
            .any(|(_, d, p, _, _)| *p == Predicate::Calls && d.starts_with("Self.")),
        "no CALLS dst may start with Self.: {rels:?}"
    );
}
