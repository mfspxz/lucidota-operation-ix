//! Shared v3 building blocks — a port of upstream `v3/base.ts`: the `typ`
//! registry, lifetimes, self-certifying ids, `jwsHash`, and the payload
//! field validators every v3 codec uses.

use p2p_crypto::encoding::{b32_encode, b64u_decode, b64u_encode};
use p2p_crypto::{fail, random_bytes, sha256, P2pError, Result};
use serde_json::{Map, Value};

// ---------------------------------------------------------------------------
// The typ registry (§1: a mandatory `typ`, checked before any key lookup)

pub const TYP_DEVICE: &str = "p2p-device+jws";
pub const TYP_IDENTITY: &str = "p2p-identity+jws";
pub const TYP_PROOF: &str = "p2p-proof+jws";
pub const TYP_ROTATE: &str = "p2p-rotate+jws";
pub const TYP_INVITE: &str = "p2p-invite+jws";
pub const TYP_ACCEPT: &str = "p2p-accept+jws";
pub const TYP_UNFRIEND: &str = "p2p-unfriend+jws";
pub const TYP_CIRCLE: &str = "p2p-circle+jws";
pub const TYP_CIRCLE_ACCEPT: &str = "p2p-circle-accept+jws";
pub const TYP_JOIN: &str = "p2p-join+jws";
pub const TYP_CIRCLE_OP: &str = "p2p-circle-op+jws";
pub const TYP_ROSTER: &str = "p2p-roster+jws";
pub const TYP_CAP: &str = "p2p-cap+jws";
pub const TYP_MSG: &str = "p2p-msg+jws";

/// The `kid` of objects signed by the identity key.
pub const IK_KID: &str = "ik";

pub const MINUTE: i64 = 60;
pub const HOUR: i64 = 3600;
pub const DAY: i64 = 86_400;

/// §2.3: a device certificate lives at most 90 days.
pub const DEVICE_CERT_MAX_TTL_SEC: i64 = 90 * DAY;
/// §2.5: an identity document version lives at most 30 days.
pub const IDENTITY_DOC_MAX_TTL_SEC: i64 = 30 * DAY;
/// §2.5: receivers fail closed this long after a document's `exp`.
pub const IDENTITY_FAIL_CLOSED_AFTER_SEC: i64 = 60 * DAY;
/// §3.1: invites live at most 14 days.
pub const INVITE_MAX_TTL_SEC: i64 = 14 * DAY;
/// §5.3: a capability lives at most 90 days.
pub const CAP_MAX_TTL_SEC: i64 = 90 * DAY;
/// An answer cap (§3.3): at most a day.
pub const ANSWER_CAP_MAX_TTL_SEC: i64 = DAY;
/// Tolerated clock skew for "issued in the future" checks.
pub const DEFAULT_SKEW_SEC: i64 = 300;

/// §2.5 document limits.
pub const MAX_RELAYS: usize = 5;
pub const MAX_DEVICES: usize = 10;

/// Seconds since the Unix epoch (upstream `nowSec`).
pub fn now_sec() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// `jwsHash(j) = b64u(H(utf8(j)))` over the compact JWS bytes (§1).
pub fn jws_hash(jws: &str) -> String {
    b64u_encode(&sha256(jws.as_bytes()))
}

// ---------------------------------------------------------------------------
// Self-certifying ids

fn is_b32_char(b: u8) -> bool {
    b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)
}

fn id_shape(s: &str, prefix: &str, b32_len: usize) -> bool {
    s.len() == prefix.len() + b32_len
        && s.starts_with(prefix)
        && s.as_bytes()[prefix.len()..].iter().all(|&b| is_b32_char(b))
}

/// §2.1: `"p2p:" + b32(H(ik_pub))`.
pub fn user_id_from_ik(ik_pub: &[u8]) -> Result<String> {
    if ik_pub.len() != 32 {
        return fail("malformed", "ik must be 32 bytes");
    }
    Ok(format!("p2p:{}", b32_encode(&sha256(ik_pub))))
}

/// §2.3: `"d_" + b32(H(spk))[:26]`.
pub fn did_from_spk(spk: &[u8]) -> Result<String> {
    if spk.len() != 32 {
        return fail("malformed", "spk must be 32 bytes");
    }
    Ok(format!("d_{}", &b32_encode(&sha256(spk))[..26]))
}

/// §3.3: `"c_" + b32(H(founder + "|" + nonce))[:26]`, nonce is the b64u string.
pub fn circle_id_for(founder: &str, nonce: &str) -> String {
    format!("c_{}", &b32_encode(&sha256(format!("{founder}|{nonce}").as_bytes()))[..26])
}

pub fn is_user_id(s: &str) -> bool {
    id_shape(s, "p2p:", 52)
}

pub fn is_did(s: &str) -> bool {
    id_shape(s, "d_", 26)
}

pub fn is_circle_id(s: &str) -> bool {
    id_shape(s, "c_", 26)
}

/// A fresh nonce: b64u of 16 random bytes (upstream `newNonce`).
pub fn new_nonce() -> String {
    b64u_encode(&random_bytes(16))
}

// ---------------------------------------------------------------------------
// Payload field validation (over serde_json objects, mirroring base.ts)

pub type Obj = Map<String, Value>;

pub fn as_obj(v: &Value) -> Result<&Obj> {
    v.as_object().ok_or_else(|| P2pError::malformed("value is not a JSON object"))
}

/// Upstream `str`: a non-empty string field.
pub fn str_field(o: &Obj, k: &str) -> Result<String> {
    match o.get(k) {
        Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
        _ => fail("malformed", format!("{k} must be a non-empty string")),
    }
}

/// Upstream `optStr`.
pub fn opt_str_field(o: &Obj, k: &str) -> Result<Option<String>> {
    match o.get(k) {
        None => Ok(None),
        _ => str_field(o, k).map(Some),
    }
}

pub fn user_id_field(o: &Obj, k: &str) -> Result<String> {
    let v = o.get(k).and_then(Value::as_str);
    match v {
        Some(s) if is_user_id(s) => Ok(s.to_string()),
        _ => fail("malformed", format!("{k} is not a v3 userId")),
    }
}

pub fn did_field(o: &Obj, k: &str) -> Result<String> {
    let v = o.get(k).and_then(Value::as_str);
    match v {
        Some(s) if is_did(s) => Ok(s.to_string()),
        _ => fail("malformed", format!("{k} is not a v3 device id")),
    }
}

pub fn cid_field(o: &Obj, k: &str) -> Result<String> {
    let v = o.get(k).and_then(Value::as_str);
    match v {
        Some(s) if is_circle_id(s) => Ok(s.to_string()),
        _ => fail("malformed", format!("{k} is not a v3 circle id")),
    }
}

const MAX_SAFE_INT: i64 = (1i64 << 53) - 1;

/// Upstream `int`: a safe integer `>= min`.
pub fn int_field(o: &Obj, k: &str, min: i64) -> Result<i64> {
    let v = o.get(k).ok_or_else(|| P2pError::malformed(format!("{k} must be an integer >= {min}")))?;
    let n = json_int(v).ok_or_else(|| P2pError::malformed(format!("{k} must be an integer >= {min}")))?;
    if n < min {
        return fail("malformed", format!("{k} must be an integer >= {min}"));
    }
    Ok(n)
}

/// A JSON number as an exact safe integer, mirroring `Number.isSafeInteger`.
pub fn json_int(v: &Value) -> Option<i64> {
    let n = v.as_number()?;
    if let Some(i) = n.as_i64() {
        if (-MAX_SAFE_INT..=MAX_SAFE_INT).contains(&i) {
            return Some(i);
        }
        return None;
    }
    if let Some(u) = n.as_u64() {
        if u <= MAX_SAFE_INT as u64 {
            return Some(u as i64);
        }
        return None;
    }
    let f = n.as_f64()?;
    if f.is_finite() && f.fract() == 0.0 && f.abs() <= MAX_SAFE_INT as f64 {
        return Some(f as i64);
    }
    None
}

/// Upstream `bytesField`: the field is the b64u string; its decoded length
/// must be exactly `len`. Returns the string, as upstream does.
pub fn bytes_field(o: &Obj, k: &str, len: usize) -> Result<String> {
    let v = str_field(o, k)?;
    b64u_decode(&v, Some(len))?;
    Ok(v)
}

/// Upstream `strArray`: an array of non-empty strings, unique by default.
pub fn str_array(
    o: &Obj,
    k: &str,
    max: Option<usize>,
    unique: bool,
    item: &dyn Fn(&str) -> Result<()>,
) -> Result<Vec<String>> {
    let v = o.get(k).and_then(Value::as_array);
    let arr = match v {
        Some(a) if a.iter().all(|x| matches!(x, Value::String(s) if !s.is_empty())) => a,
        _ => return fail("malformed", format!("{k} must be an array of strings")),
    };
    let out: Vec<String> = arr.iter().map(|x| x.as_str().unwrap().to_string()).collect();
    if let Some(m) = max {
        if out.len() > m {
            return fail("malformed", format!("{k} has more than {m} entries"));
        }
    }
    if unique {
        let mut seen = std::collections::HashSet::new();
        if out.iter().any(|s| !seen.insert(s.clone())) {
            return fail("malformed", format!("{k} has duplicate entries"));
        }
    }
    for s in &out {
        item(s)?;
    }
    Ok(out)
}

/// At most this many fields in a `crit` list.
pub const CRIT_MAX: usize = 16;

fn crit_field_shape(s: &str) -> bool {
    // ^[A-Za-z][A-Za-z0-9_]{0,31}$
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_alphabetic()
        && b.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_')
}

/// Forward-compatibility field discipline (upstream `checkFields`): unknown
/// fields are ignored, unless the object lists one in `crit` — then the
/// object is refused with `unsupported-critical`.
pub fn check_fields(o: &Obj, allowed: &[&str], what: &str) -> Result<()> {
    let crit = match o.get("crit") {
        None => return Ok(()),
        Some(c) => c,
    };
    let arr = crit.as_array();
    let valid = match arr {
        Some(a) => {
            !a.is_empty()
                && a.len() <= CRIT_MAX
                && a.iter().all(|c| matches!(c, Value::String(s) if crit_field_shape(s)))
                && {
                    let mut seen = std::collections::HashSet::new();
                    a.iter().all(|c| seen.insert(c.as_str().unwrap()))
                }
        }
        None => false,
    };
    if !valid {
        return fail("malformed", format!("{what}.crit must be 1-{CRIT_MAX} distinct field names"));
    }
    for c in arr.unwrap() {
        let name = c.as_str().unwrap();
        if name == "crit" || !o.contains_key(name) {
            return fail("malformed", format!("{what}.crit names {name}, which it doesn't carry"));
        }
        if !allowed.contains(&name) {
            return fail(
                "unsupported-critical",
                format!("{what}: {name} is critical and this version doesn't understand it: update to accept it"),
            );
        }
    }
    Ok(())
}

/// Upstream `checkIssued`: `iat` must not be in the future (beyond skew).
pub fn check_issued(iat: i64, now: i64, skew: i64) -> Result<()> {
    if iat > now + skew {
        return fail("not-yet-valid", format!("iat {iat} is in the future"));
    }
    Ok(())
}

/// Upstream `checkExpiry`: lifetime ≤ maxTtl, issued not in the future, and
/// `now < exp` (exp is exclusive).
pub fn check_expiry(iat: i64, exp: i64, max_ttl: i64, now: i64, skew: i64) -> Result<()> {
    if exp <= iat {
        return fail("malformed", "exp must be after iat");
    }
    if exp - iat > max_ttl {
        return fail("malformed", format!("lifetime {}s exceeds {max_ttl}s", exp - iat));
    }
    check_issued(iat, now, skew)?;
    if now >= exp {
        return fail("expired", format!("expired at {exp}"));
    }
    Ok(())
}

/// Bytewise (ASCII) comparison, upstream's `asciiCompare` for the id/hash
/// alphabets (all ASCII, so byte order is JS string order here).
pub fn ascii_compare(a: &str, b: &str) -> std::cmp::Ordering {
    a.as_bytes().cmp(b.as_bytes())
}

/// Set equality of string lists (upstream `setEq`).
pub fn set_eq(a: &[String], b: &[String]) -> bool {
    a.len() == b.len() && a.iter().all(|x| b.contains(x))
}
