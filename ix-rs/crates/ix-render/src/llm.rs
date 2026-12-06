//! Port of upstream `ix-cli/src/cli/llm.ts` (pinned commit 80c278e1):
//! the `--format llm` wire primitives. One record per line, `key=value`
//! pairs, omitted nullish/empty fields, double-quoting with backslash
//! escapes, and opaque ids shortened to their first eight characters.
//!
//! Deviations from the TS source: none intended. JS `String(number)`
//! formatting is approximated for floats (integral floats print as
//! integers, as in JS; other floats use Rust's shortest-round-trip
//! `Display`, which agrees with JS for the values these renderers emit).

/// A field value before rendering. `None` (at the field level) and empty
/// strings are omitted, mirroring upstream's nullish/empty rule.
#[derive(Debug, Clone, PartialEq)]
pub enum LlmValue {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

impl LlmValue {
    fn as_js_string(&self) -> String {
        match self {
            LlmValue::Str(s) => s.clone(),
            LlmValue::Int(n) => n.to_string(),
            LlmValue::Bool(b) => b.to_string(),
            LlmValue::Float(f) => {
                if f.is_finite() && f.fract() == 0.0 && f.abs() < 9_007_199_254_740_992.0 {
                    format!("{}", *f as i64)
                } else {
                    format!("{f}")
                }
            }
        }
    }
}

impl From<&str> for LlmValue {
    fn from(v: &str) -> Self {
        LlmValue::Str(v.to_string())
    }
}
impl From<String> for LlmValue {
    fn from(v: String) -> Self {
        LlmValue::Str(v)
    }
}
impl From<i64> for LlmValue {
    fn from(v: i64) -> Self {
        LlmValue::Int(v)
    }
}
impl From<usize> for LlmValue {
    fn from(v: usize) -> Self {
        LlmValue::Int(v as i64)
    }
}
impl From<bool> for LlmValue {
    fn from(v: bool) -> Self {
        LlmValue::Bool(v)
    }
}
impl From<f64> for LlmValue {
    fn from(v: f64) -> Self {
        LlmValue::Float(v)
    }
}

/// One ordered field: `(key, value)`; a `None` value is omitted.
pub type LlmField = (String, Option<LlmValue>);

pub fn field(key: &str, value: impl Into<LlmValue>) -> LlmField {
    (key.to_string(), Some(value.into()))
}

pub fn opt_field(key: &str, value: Option<impl Into<LlmValue>>) -> LlmField {
    (key.to_string(), value.map(Into::into))
}

/// Quote and escape a value for the llm wire format (upstream `llmQuote`).
/// Quoting triggers on whitespace, `=`, `"`, `\`, or a C0 control char;
/// inside quotes only `\`, `"`, newline, CR and tab are escaped — exactly
/// as upstream, other control characters pass through raw.
pub fn llm_quote(raw: &str) -> String {
    if raw.is_empty() {
        return "\"\"".to_string();
    }
    let needs = raw.chars().any(|c| {
        c.is_whitespace() || c == '=' || c == '"' || c == '\\' || (c as u32) < 0x20
    });
    if !needs {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for c in raw.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

const SHORT_ID_LENGTH: usize = 8;
const MIN_OPAQUE_LENGTH: usize = 16;

/// Upstream `isOpaqueId`: hex-only (dashes stripped) and at least 16 hex
/// characters. Slugs (`root`), prefixed ids (`c-8f31a2`) and short
/// hex-looking words (`cafe`) are not opaque and stay whole.
fn is_opaque_id(raw: &str) -> bool {
    let hex: String = raw.chars().filter(|c| *c != '-').collect();
    hex.len() >= MIN_OPAQUE_LENGTH && hex.chars().all(|c| c.is_ascii_hexdigit())
}

/// Upstream `llmShortId`: the first eight characters of an opaque id;
/// any other value whole; `None`/empty dropped (returns `None`).
pub fn llm_short_id(value: Option<&str>) -> Option<String> {
    let raw = value?;
    if raw.is_empty() {
        return None;
    }
    if is_opaque_id(raw) {
        Some(raw.chars().take(SHORT_ID_LENGTH).collect())
    } else {
        Some(raw.to_string())
    }
}

/// Render one `key=value` token, or `None` if the value is omitted
/// (upstream `llmField`).
pub fn llm_field(f: &LlmField) -> Option<String> {
    let value = f.1.as_ref()?;
    let s = value.as_js_string();
    if s.is_empty() {
        return None;
    }
    Some(format!("{}={}", f.0, llm_quote(&s)))
}

/// Render one record line: an optional leading record-kind token followed
/// by `key=value` pairs (upstream `llmLine`). No trailing newline.
pub fn llm_line(record_kind: Option<&str>, fields: &[LlmField]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(kind) = record_kind {
        parts.push(kind.to_string());
    }
    for f in fields {
        if let Some(tok) = llm_field(f) {
            parts.push(tok);
        }
    }
    parts.join(" ")
}

/// The uniform error record (upstream `llmError`):
/// `error code=<slug> message="..." [extra...]`.
pub fn llm_error(code: &str, message: &str, extra: &[LlmField]) -> String {
    let mut fields = vec![field("code", code), field("message", message)];
    fields.extend(extra.iter().cloned());
    llm_line(Some("error"), &fields)
}

/// Join rendered lines the way upstream's test harness captures them:
/// newline-joined, no trailing newline.
pub fn join_lines(lines: &[String]) -> String {
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    // Cases transcribed from upstream llm-short-ids.test.ts (pinned 80c278e1).
    #[test]
    fn short_id_cases() {
        let uuid = "8ebf63f9-a75b-ccd0-d899-b02950ecb240";
        assert_eq!(llm_short_id(Some(uuid)).as_deref(), Some("8ebf63f9"));
        assert_eq!(
            llm_short_id(Some("d41d8cd98f00b204e9800998ecf8427e")).as_deref(),
            Some("d41d8cd9")
        );
        assert_eq!(llm_short_id(Some("c-8f31a2")).as_deref(), Some("c-8f31a2"));
        assert_eq!(llm_short_id(Some("root")).as_deref(), Some("root"));
        assert_eq!(
            llm_short_id(Some("ix-cli/src/cli/format.ts")).as_deref(),
            Some("ix-cli/src/cli/format.ts")
        );
        assert_eq!(llm_short_id(None), None);
        assert_eq!(llm_short_id(Some("")), None);
        // A shortened reference still resolves inside the same output:
        // case does not change the prefix.
        let uuid2 = "21309739-2f48-31d9-bfcc-be8652fd95e6";
        assert_eq!(llm_short_id(Some(uuid2)).as_deref(), Some("21309739"));
        assert_eq!(
            llm_short_id(Some(&uuid2.to_lowercase())),
            llm_short_id(Some(uuid2))
        );
        // Idempotent: an already-short id is below the opaque floor.
        assert_eq!(llm_short_id(Some("8ebf63f9")).as_deref(), Some("8ebf63f9"));
        // Short hex-looking words are labels, not ids.
        assert_eq!(llm_short_id(Some("cafe")).as_deref(), Some("cafe"));
    }

    #[test]
    fn quoting_cases() {
        assert_eq!(llm_quote("plain"), "plain");
        assert_eq!(llm_quote(""), "\"\"");
        assert_eq!(llm_quote("a b"), "\"a b\"");
        assert_eq!(llm_quote("a=b"), "\"a=b\"");
        assert_eq!(llm_quote("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(llm_quote("a\\b"), "\"a\\\\b\"");
        assert_eq!(llm_quote("a\nb"), "\"a\\nb\"");
        assert_eq!(llm_quote("a\rb"), "\"a\\rb\"");
        assert_eq!(llm_quote("a\tb"), "\"a\\tb\"");
    }

    #[test]
    fn error_record_shape() {
        // Shape pinned by upstream llm-errors.test.ts expectations.
        assert_eq!(
            llm_error("workspace_not_found", "No such workspace", &[field("hint", "Run ix map")]),
            "error code=workspace_not_found message=\"No such workspace\" hint=\"Run ix map\""
        );
    }

    #[test]
    fn omitted_fields_never_render() {
        let line = llm_line(
            Some("node"),
            &[
                field("name", "f"),
                opt_field("container", None::<String>),
                opt_field("path", Some(String::new())),
            ],
        );
        assert_eq!(line, "node name=f");
    }
}
