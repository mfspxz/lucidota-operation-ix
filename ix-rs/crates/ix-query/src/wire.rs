//! The upstream Ix `llm` wire format, implemented from the public spec
//! (`docs/llm-format.md` in the pinned upstream tree, §"Wire format"):
//!
//! - One record per line, no nesting, no decorative whitespace.
//! - A record is a leading record-kind token followed by space-separated
//!   `key=value` pairs.
//! - Null / empty / default fields are omitted (callers pass `Option`s;
//!   `None` and empty strings never reach the line).
//! - A value containing a space, `=`, `"`, `\` or a control character is
//!   double-quoted; inside quotes `"` and `\` are backslash-escaped and
//!   newline / CR / tab are encoded `\n` / `\r` / `\t`, so a record never
//!   spans lines.
//! - Opaque ids — hex-only (dashes stripped), at least 16 hex chars —
//!   are truncated to their first 8 characters (the short form
//!   `/v1/resolve-prefix` accepts upstream); slugs, prefixed ids and
//!   non-hex tokens stay whole.
//! - Errors are data: `error code=<slug> message="..."` in the same format.

/// Format one scalar value per the quoting rule.
pub fn fmt_value(v: &str) -> String {
    let needs_quote = v.is_empty()
        || v.chars()
            .any(|c| c == ' ' || c == '=' || c == '"' || c == '\\' || c.is_control());
    if !needs_quote {
        return v.to_string();
    }
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for c in v.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const SHORT_ID_LENGTH: usize = 8;
const MIN_OPAQUE_LENGTH: usize = 16;

/// Upstream `isOpaqueId` (mirrored from ix-render's `llm.rs`, which is
/// parity-verified against upstream's render snapshots and its
/// `llm-short-ids.test.ts` cases): an id is opaque only when it is
/// **hex-only** — dashes stripped, at least 16 hex characters. Slugs
/// (`root`), prefixed ids (`c-8f31a2`), short hex-looking words
/// (`cafe`) and long *alphanumeric-but-not-hex* tokens are not opaque
/// and stay whole.
///
/// Cross-crate correction (Agent 3, Phase 3): this module previously
/// also shortened long alphanumeric tokens — a divergence from
/// upstream that would have broken reference matching on any
/// non-hex id. Aligned 2026-11-27.
fn is_opaque_id(raw: &str) -> bool {
    let hex: String = raw.chars().filter(|c| *c != '-').collect();
    hex.len() >= MIN_OPAQUE_LENGTH && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// Upstream `llmShortId`: the first eight characters of an opaque id;
/// any other value whole.
pub fn short_id(id: &str) -> String {
    if is_opaque_id(id) {
        id.chars().take(SHORT_ID_LENGTH).collect()
    } else {
        id.to_string()
    }
}

/// One output record: a kind token plus ordered `key=value` fields.
/// Fields set to `None` (via the `opt*` builders) are omitted, per spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub kind: String,
    pub fields: Vec<(String, String)>,
}

impl Record {
    pub fn new(kind: impl Into<String>) -> Self {
        Record {
            kind: kind.into(),
            fields: Vec::new(),
        }
    }

    /// Append a field unconditionally.
    pub fn field(mut self, key: &str, value: impl Into<String>) -> Self {
        self.fields.push((key.to_string(), value.into()));
        self
    }

    /// Append a field only when `value` is `Some` and non-empty
    /// (the spec's omitted-fields rule).
    pub fn opt(mut self, key: &str, value: Option<impl Into<String>>) -> Self {
        if let Some(v) = value {
            let v = v.into();
            if !v.is_empty() {
                self.fields.push((key.to_string(), v));
            }
        }
        self
    }

    /// Append a numeric field only when `Some`.
    pub fn opt_num<T: std::fmt::Display>(self, key: &str, value: Option<T>) -> Self {
        self.opt(key, value.map(|v| v.to_string()))
    }

    /// Append a flag field (`key=true`) only when the flag holds —
    /// false/default flags are omitted per spec.
    pub fn flag(self, key: &str, on: bool) -> Self {
        if on {
            self.field(key, "true")
        } else {
            self
        }
    }

    /// Render the record as one wire line.
    pub fn render(&self) -> String {
        let mut out = self.kind.clone();
        for (k, v) in &self.fields {
            out.push(' ');
            out.push_str(k);
            out.push('=');
            out.push_str(&fmt_value(v));
        }
        out
    }
}

/// Render a record stream: one record per line, trailing newline.
pub fn render_all(records: &[Record]) -> String {
    let mut out = String::new();
    for r in records {
        out.push_str(&r.render());
        out.push('\n');
    }
    out
}

/// The uniform in-format error record.
pub fn error_record(slug: &str, message: &str) -> Record {
    Record::new("error")
        .field("code", slug)
        .field("message", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting_rules() {
        assert_eq!(fmt_value("plain"), "plain");
        assert_eq!(fmt_value("a b"), "\"a b\"");
        assert_eq!(fmt_value("a=b"), "\"a=b\"");
        assert_eq!(fmt_value("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(fmt_value("a\\b"), "\"a\\\\b\"");
        assert_eq!(fmt_value("a\nb"), "\"a\\nb\"");
        assert_eq!(fmt_value("a\tb"), "\"a\\tb\"");
    }

    #[test]
    fn short_ids() {
        // UUID → first 8 (the upstream fixture-id shape).
        assert_eq!(
            short_id("00000003-0000-4000-8000-000000000000"),
            "00000003"
        );
        // Slugs and prefixed ids stay whole.
        assert_eq!(short_id("root"), "root");
        assert_eq!(short_id("c-8f31a2"), "c-8f31a2");
        assert_eq!(short_id("entity-3"), "entity-3");
        // Cases transcribed from upstream llm-short-ids.test.ts (via
        // ix-render's parity-verified llm.rs).
        assert_eq!(
            short_id("d41d8cd98f00b204e9800998ecf8427e"),
            "d41d8cd9"
        );
        assert_eq!(short_id("cafe"), "cafe");
        // Idempotent: an already-short id is below the opaque floor.
        assert_eq!(short_id("8ebf63f9"), "8ebf63f9");
    }

    /// Regression test for the divergence Agent 3's Phase 3 parity work
    /// caught: a long alphanumeric token that is NOT hex must NOT be
    /// shortened. The previous rule (`len > 16 && all alphanumeric`)
    /// shortened these, which would have made a printed reference
    /// unresolvable and unmatched to any full id elsewhere in the
    /// output.
    #[test]
    fn long_non_hex_alphanumeric_ids_are_not_shortened() {
        // 18 chars, alphanumeric, contains non-hex letters.
        assert_eq!(short_id("ghijklmnopqrstuvwx"), "ghijklmnopqrstuvwx");
        // A session/token-shaped id with non-hex letters and digits.
        assert_eq!(
            short_id("usAA00002xyzXYZ123"),
            "usAA00002xyzXYZ123"
        );
        // Exactly-16 hex chars IS opaque (the floor is >=, not >).
        assert_eq!(short_id("0123456789abcdef"), "01234567");
        // 15 hex chars is below the floor and stays whole.
        assert_eq!(short_id("0123456789abcde"), "0123456789abcde");
    }

    #[test]
    fn omitted_fields_never_render() {
        let r = Record::new("node")
            .field("name", "f")
            .opt("container", None::<String>)
            .opt("path", Some(""))
            .flag("truncated", false);
        assert_eq!(r.render(), "node name=f");
    }
}
