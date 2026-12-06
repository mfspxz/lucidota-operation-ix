//! Compact JWS, EdDSA only — a port of upstream `jws.ts` (RFC 8037). The
//! signature covers the exact bytes `b64u(header) + "." + b64u(payload)` as
//! received; nothing is ever re-serialized before verification.

use p2p_crypto::ed25519::{ed25519_sign, ed25519_verify};
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::{fail, from_utf8, P2pError, Result};
use serde_json::{json, Map, Value};

/// Size cap for every non-envelope JWS (matches the Go authority).
pub const MAX_JWS_BYTES: usize = 16 * 1024;
/// Size cap for a `p2p-msg+jws` envelope.
pub const MAX_ENVELOPE_BYTES: usize = 64 * 1024;

/// A structurally decoded compact JWS (no signature check implied).
#[derive(Debug, Clone)]
pub struct DecodedJws {
    pub compact: String,
    pub header: Map<String, Value>,
    pub payload: Map<String, Value>,
    /// ASCII bytes of `b64u(header).b64u(payload)`, exactly as received.
    pub signing_input: Vec<u8>,
    pub signature: Vec<u8>,
}

impl DecodedJws {
    pub fn typ(&self) -> &str {
        self.header.get("typ").and_then(Value::as_str).unwrap_or("")
    }
    pub fn kid(&self) -> &str {
        self.header.get("kid").and_then(Value::as_str).unwrap_or("")
    }
}

/// Sign a payload object. The header is `{"alg":"EdDSA","typ","kid"}` in
/// that key order and the payload serializes in its map order, exactly as
/// upstream's `JSON.stringify` over insertion-ordered objects (serde_json
/// with `preserve_order`).
pub fn sign_jws(typ: &str, kid: &str, payload: &Value, secret_key: &[u8]) -> String {
    let header = json!({ "alg": "EdDSA", "typ": typ, "kid": kid });
    let signing_input = format!(
        "{}.{}",
        b64u_encode(serde_json::to_string(&header).unwrap().as_bytes()),
        b64u_encode(serde_json::to_string(payload).unwrap().as_bytes())
    );
    let sig = ed25519_sign(signing_input.as_bytes(), secret_key);
    format!("{signing_input}.{}", b64u_encode(&sig))
}

fn parse_json_object(bytes: &[u8], what: &str) -> Result<Map<String, Value>> {
    let text = from_utf8(bytes)?;
    let v: Value = serde_json::from_str(&text)
        .map_err(|_| P2pError::malformed(format!("{what} is not JSON")))?;
    v.as_object()
        .cloned()
        .ok_or_else(|| P2pError::malformed(format!("{what} is not a JSON object")))
}

/// Structural decode only: NO signature check. Checks `alg == EdDSA` and
/// that `typ` and `kid` are present strings; a `crit` header is refused.
pub fn decode_jws(compact: &str, max_bytes: usize) -> Result<DecodedJws> {
    if compact.len() > max_bytes {
        return fail("malformed", format!("JWS is {} bytes, max {max_bytes}", compact.len()));
    }
    let parts: Vec<&str> = compact.split('.').collect();
    if parts.len() != 3 {
        return fail("malformed", "JWS compact must have 3 parts");
    }
    let (h, p, s) = (parts[0], parts[1], parts[2]);
    let header = parse_json_object(&b64u_decode(h, None)?, "header")?;
    if header.get("alg").and_then(Value::as_str) != Some("EdDSA") {
        return fail("bad-alg", format!("alg {}", header.get("alg").map(|v| v.to_string()).unwrap_or_default()));
    }
    match header.get("typ") {
        Some(Value::String(t)) if !t.is_empty() => {}
        _ => return fail("malformed", "missing typ"),
    }
    match header.get("kid") {
        Some(Value::String(k)) if !k.is_empty() => {}
        _ => return fail("malformed", "missing kid"),
    }
    if header.contains_key("crit") {
        return fail("malformed", "crit is not supported");
    }
    let payload = parse_json_object(&b64u_decode(p, None)?, "payload")?;
    let signature = b64u_decode(s, Some(64))?;
    Ok(DecodedJws {
        compact: compact.to_string(),
        header,
        payload,
        signing_input: format!("{h}.{p}").into_bytes(),
        signature,
    })
}

/// The `typ` check (upstream `expectTyp`).
pub fn expect_typ(d: &DecodedJws, typ: &str) -> Result<()> {
    if d.typ() != typ {
        return fail("typ-mismatch", format!("typ {} != {typ}", d.typ()));
    }
    Ok(())
}

/// Structural decode plus the `typ` check, before any key lookup (§1).
pub fn decode_typed(jws: &str, typ: &str, max_bytes: usize) -> Result<DecodedJws> {
    let d = decode_jws(jws, max_bytes)?;
    expect_typ(&d, typ)?;
    Ok(d)
}

/// Checks alg, typ and kid, then the Ed25519 signature over the exact
/// received bytes (upstream `verifyJws`). `bad_signature_reason` defaults to
/// `bad-signature`.
pub fn verify_jws(
    compact: &str,
    typ: &str,
    kid: Option<&str>,
    public_key: &[u8],
    bad_signature_reason: Option<&'static str>,
    max_bytes: usize,
) -> Result<DecodedJws> {
    let d = decode_jws(compact, max_bytes)?;
    expect_typ(&d, typ)?;
    if let Some(want) = kid {
        if d.kid() != want {
            return fail("kid-mismatch", format!("kid {} != {want}", d.kid()));
        }
    }
    if !ed25519_verify(&d.signature, &d.signing_input, public_key) {
        return fail(bad_signature_reason.unwrap_or("bad-signature"), "signature does not verify");
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sign_verify_roundtrip_and_header_order() {
        let seed = [1u8; 32];
        let pk = p2p_crypto::ed25519::ed25519_public_key(&seed);
        let jws = sign_jws("p2p-device+jws", "ik", &json!({ "a": 1 }), &seed);
        // Header must serialize exactly as upstream's object literal.
        let head = b64u_decode(jws.split('.').next().unwrap(), None).unwrap();
        assert_eq!(String::from_utf8(head).unwrap(), "{\"alg\":\"EdDSA\",\"typ\":\"p2p-device+jws\",\"kid\":\"ik\"}");
        let d = verify_jws(&jws, "p2p-device+jws", Some("ik"), &pk, None, MAX_JWS_BYTES).unwrap();
        assert_eq!(d.payload["a"], json!(1));
        // Wrong typ is refused before the signature is consulted.
        let err = verify_jws(&jws, "p2p-identity+jws", Some("ik"), &pk, None, MAX_JWS_BYTES).unwrap_err();
        assert_eq!(err.reason, "typ-mismatch");
        // Tampered payload fails the signature over the received bytes.
        let parts: Vec<&str> = jws.split('.').collect();
        let tampered = format!("{}.{}.{}", parts[0], b64u_encode(b"{\"a\":2}"), parts[2]);
        assert_eq!(
            verify_jws(&tampered, "p2p-device+jws", Some("ik"), &pk, None, MAX_JWS_BYTES).unwrap_err().reason,
            "bad-signature"
        );
    }

    #[test]
    fn decode_refusals() {
        // crit header → malformed; alg != EdDSA → bad-alg; size cap → malformed.
        let seed = [2u8; 32];
        let pk = p2p_crypto::ed25519::ed25519_public_key(&seed);
        let good = sign_jws("t", "k", &json!({}), &seed);
        let sig = good.split('.').nth(2).unwrap().to_string();
        let crit = format!(
            "{}.{}.{}",
            b64u_encode(b"{\"alg\":\"EdDSA\",\"typ\":\"t\",\"kid\":\"k\",\"crit\":[\"x\"]}"),
            b64u_encode(b"{}"),
            sig
        );
        assert_eq!(decode_jws(&crit, MAX_JWS_BYTES).unwrap_err().reason, "malformed");
        let es = format!(
            "{}.{}.{}",
            b64u_encode(b"{\"alg\":\"ES256\",\"typ\":\"t\",\"kid\":\"k\"}"),
            b64u_encode(b"{}"),
            sig
        );
        assert_eq!(decode_jws(&es, MAX_JWS_BYTES).unwrap_err().reason, "bad-alg");
        assert_eq!(decode_jws(&good, 8).unwrap_err().reason, "malformed");
        let _ = pk;
    }
}
