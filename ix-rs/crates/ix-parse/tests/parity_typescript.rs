//! Render-parity harness against upstream's compact-output snapshot.
//!
//! Oracle: `core-ingestion/src/__tests__/__snapshots__/parseFile.test.ts.snap`,
//! snapshot "a TypeScript command module" — upstream's own recorded
//! parse of the frozen fixture `test-fixtures/typescript/sample-command.ts`.
//! The snapshot's entity array was extracted mechanically into
//! `fixtures/sample-command.entities.tsv` by
//! `tools/extract_ts_snapshot.py` (kind, name, lineStart, lineEnd,
//! container). This test parses the same fixture with ix-parse and
//! requires the entity sets to be identical.
//!
//! The file entity row is excluded from the comparison (it is the one
//! row with no definition semantics to verify). All 12 remaining
//! entities (10 definitions + 2 import modules) must match exactly:
//! kind, name, lineStart, lineEnd, container.

use ix_parse::{parse_file, render_compact, Lang};

#[test]
fn typescript_snapshot_entity_parity() {
    let source = include_str!("fixtures/sample-command.ts");
    let tsv = include_str!("fixtures/sample-command.entities.tsv");

    let mut expected: Vec<(String, String, usize, usize, String)> = Vec::new();
    for line in tsv.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        assert_eq!(f.len(), 5, "malformed oracle row: {line}");
        if f[0] == "file" {
            continue;
        }
        expected.push((
            f[0].to_string(),
            f[1].to_string(),
            f[2].parse().unwrap(),
            f[3].parse().unwrap(),
            f[4].to_string(),
        ));
    }

    let result = parse_file(
        "core-ingestion/test-fixtures/typescript/sample-command.ts",
        source,
        Lang::TypeScript,
    )
    .unwrap();

    let mut actual: Vec<(String, String, usize, usize, String)> = result
        .entities
        .iter()
        .filter(|e| e.kind != "file")
        .map(|e| {
            (
                e.kind.clone(),
                e.name.clone(),
                e.line_start,
                e.line_end,
                e.container.clone().unwrap_or_else(|| "-".to_string()),
            )
        })
        .collect();

    expected.sort();
    actual.sort();
    assert_eq!(
        actual, expected,
        "entity set differs from upstream snapshot\nrender:\n{}",
        render_compact(&result)
    );
}

#[test]
fn typescript_render_is_deterministic() {
    let source = include_str!("fixtures/sample-command.ts");
    let a = parse_file("sample-command.ts", source, Lang::TypeScript).unwrap();
    let b = parse_file("sample-command.ts", source, Lang::TypeScript).unwrap();
    assert_eq!(render_compact(&a), render_compact(&b));
    assert!(render_compact(&a).contains("entity kind=class name=CheckRunner"));
}
