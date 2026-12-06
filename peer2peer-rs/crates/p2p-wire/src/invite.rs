//! Invite codes (§3.1) — a port of the invite half of upstream
//! `packages/p2p/src/shortcode.ts`.
//!
//! The seal is plain ChaCha20-Poly1305 (RFC 8439, node's
//! `chacha20-poly1305`), NOT the XChaCha20-Poly1305 used everywhere else in
//! the protocol: a uniform-XChaCha port fails invite interop silently.
//!
//! The secret `s` is 100 random bits, carried in 13 bytes big-endian
//! whose top 4 bits are zero, shown as 20 Crockford base32 characters.
//! (Upstream's `checkSecret` throws a CLI-layer `usage` error; here it is
//! the wire taxonomy's `malformed`.)

use p2p_crypto::aead::{chacha_open, chacha_seal};
use p2p_crypto::encoding::{b32_encode, b64u_decode, b64u_encode};
use p2p_crypto::kdf::hkdf_sha256;
use p2p_crypto::{fail, random_bytes, sha256, P2pError, Result};
use serde_json::Value;

use crate::base::DAY;

/// 100 bits, carried in 13 bytes whose top 4 bits are zero.
pub const CODE_SECRET_LEN: usize = 13;
pub const CODE_CHARS: usize = 20;
/// A code (and the invite it carries) lives at most 7 days.
pub const CODE_MAX_TTL_SEC: i64 = 7 * DAY;
/// A code joins at most this many circles.
pub const CODE_MAX_CIRCLES: usize = 5;
/// The sealed bundle a relay stores is at most this many bytes.
pub const INVITE_BLOB_MAX: usize = 32 * 1024;

const INVITE_ID_PREFIX: &str = "p2p/v3/invite-id|";
const INVITE_KEY_INFO: &str = "p2p/v3/invite-key";
const INVITE_ADMIT_INFO: &str = "p2p/v3/relay-admit";
const INVITE_AAD_PREFIX: &str = "p2p/v3/invite|";

fn check_secret(s: &[u8]) -> Result<()> {
    if s.len() != CODE_SECRET_LEN || s[0] > 0x0f {
        return fail("malformed", "a code secret is 100 bits (13 bytes, top 4 bits zero)");
    }
    Ok(())
}

/// A fresh code secret (upstream `newCodeSecret`).
pub fn new_code_secret() -> Vec<u8> {
    let mut s = random_bytes(CODE_SECRET_LEN);
    s[0] &= 0x0f;
    s
}

const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The 100-bit secret -> 20 Crockford base32 characters (no padding).
/// Upstream computes over a BigInt; a u128 carries the 104-bit container
/// exactly, and the top 4 bits are zero by the secret's shape.
pub fn encode_code_chars(s: &[u8]) -> Result<String> {
    check_secret(s)?;
    let mut acc: u128 = 0;
    for &b in s {
        acc = (acc << 8) | b as u128;
    }
    let mut out = String::with_capacity(CODE_CHARS);
    for i in (0..CODE_CHARS as u32).rev() {
        out.push(CROCKFORD[((acc >> (i * 5)) & 31) as usize] as char);
    }
    Ok(out)
}

/// Inverse of `encode_code_chars`, forgiving of case, hyphens, spaces and
/// O/I/L. None when it isn't a code (upstream returns undefined).
pub fn decode_code_chars(input: &str) -> Option<Vec<u8>> {
    let c: String = input
        .to_uppercase()
        .chars()
        .filter(|&ch| ch != '-' && !ch.is_whitespace())
        .map(|ch| match ch {
            'O' => '0',
            'I' | 'L' => '1',
            _ => ch,
        })
        .collect();
    if c.len() != CODE_CHARS {
        return None;
    }
    let mut acc: u128 = 0;
    for ch in c.bytes() {
        let v = CROCKFORD.iter().position(|&x| x == ch)? as u128;
        acc = (acc << 5) | v;
    }
    let bytes = acc.to_be_bytes();
    Some(bytes[16 - CODE_SECRET_LEN..].to_vec())
}

/// `K7QM3XPD9TWAHF2N6RJC` -> `K7QM-3XPD-9TWA-HF2N-6RJC`.
pub fn group_code(chars: &str) -> String {
    chars
        .as_bytes()
        .chunks(4)
        .map(|c| std::str::from_utf8(c).unwrap())
        .collect::<Vec<_>>()
        .join("-")
}

/// lid = b32(H("p2p/v3/invite-id|" || s))[:26].
pub fn invite_lid(s: &[u8]) -> Result<String> {
    check_secret(s)?;
    let mut pre = INVITE_ID_PREFIX.as_bytes().to_vec();
    pre.extend_from_slice(s);
    Ok(b32_encode(&sha256(&pre))[..26].to_string())
}

fn invite_key(s: &[u8]) -> Vec<u8> {
    hkdf_sha256(s, &[], INVITE_KEY_INFO.as_bytes(), 32)
}

/// Members-only relays: the key a redeemer presents at auth. The inviter's
/// `invite-put` carries only its hash.
pub fn invite_admit_key(s: &[u8]) -> Result<String> {
    check_secret(s)?;
    Ok(b64u_encode(&hkdf_sha256(s, &[], INVITE_ADMIT_INFO.as_bytes(), 32)))
}

/// What `invite-put` carries: b64u(SHA-256(key)).
pub fn invite_admit_hash(key_b64u: &str) -> Result<String> {
    Ok(b64u_encode(&sha256(&b64u_decode(key_b64u, Some(32))?)))
}

fn aad(lid: &str) -> Vec<u8> {
    format!("{INVITE_AAD_PREFIX}{lid}").into_bytes()
}

/// Seals `bundle` (JSON) under the code: b64u(nonce || ciphertext || tag),
/// plain ChaCha20-Poly1305 with a random 12-byte nonce.
pub fn seal_invite_bundle(s: &[u8], bundle: &Value) -> Result<String> {
    seal_invite_bundle_with_nonce(s, bundle, &random_bytes(12))
}

/// `sealInviteBundle` with the nonce supplied (deterministic form).
pub fn seal_invite_bundle_with_nonce(s: &[u8], bundle: &Value, nonce: &[u8]) -> Result<String> {
    let lid = invite_lid(s)?;
    let pt = serde_json::to_string(bundle).unwrap();
    let ct = chacha_seal(&invite_key(s), nonce, pt.as_bytes(), &aad(&lid));
    let mut blob = nonce.to_vec();
    blob.extend_from_slice(&ct);
    Ok(b64u_encode(&blob))
}

/// Opens a blob sealed under `s`; `code-invalid` if it was sealed under
/// anything else, or altered.
pub fn open_invite_bundle(s: &[u8], blob: &str) -> Result<Value> {
    let bad = || P2pError::new("code-invalid", "what the relay returned doesn't open under this code");
    check_secret(s)?;
    let raw = b64u_decode(blob, None).map_err(|_| bad())?;
    if raw.len() < 12 + 16 + 2 {
        return Err(bad());
    }
    let pt = chacha_open(&invite_key(s), &raw[..12], &raw[12..], &aad(&invite_lid(s)?)).map_err(|_| bad())?;
    let text = String::from_utf8(pt).map_err(|_| bad())?;
    serde_json::from_str(&text).map_err(|_| bad())
}

/// The sealed bundle (version 1): structural validation (upstream
/// `parseInviteBundle`).
pub fn parse_invite_bundle(v: &Value) -> Result<Value> {
    let bad = || P2pError::new("code-invalid", "the invite under this code is malformed");
    let o = v.as_object().ok_or_else(bad)?;
    if o.get("v") != Some(&Value::from(1)) || !matches!(o.get("invite"), Some(Value::String(_))) {
        return Err(bad());
    }
    let mut out = serde_json::Map::new();
    out.insert("v".into(), Value::from(1));
    out.insert("invite".into(), o.get("invite").unwrap().clone());
    if let Some(c) = o.get("circle") {
        let c = c.as_object().ok_or_else(bad)?;
        if !matches!(c.get("head"), Some(Value::String(_))) {
            return Err(bad());
        }
        let mut circle = serde_json::Map::new();
        circle.insert("head".into(), c.get("head").unwrap().clone());
        if let Some(chain) = c.get("chain") {
            let arr = chain.as_array().ok_or_else(bad)?;
            if arr.len() > 512 || arr.iter().any(|x| !x.is_string()) {
                return Err(bad());
            }
            circle.insert("chain".into(), chain.clone());
        }
        out.insert("circle".into(), Value::Object(circle));
    }
    if let Some(cs) = o.get("circles") {
        let arr = cs.as_array().ok_or_else(bad)?;
        if o.get("circle").is_none()
            || arr.len() > CODE_MAX_CIRCLES - 1
            || arr.iter().any(|c| !matches!(c.as_object().and_then(|m| m.get("head")), Some(Value::String(_))))
        {
            return Err(bad());
        }
        if !arr.is_empty() {
            let circles: Vec<Value> = arr
                .iter()
                .map(|c| {
                    let mut m = serde_json::Map::new();
                    m.insert("head".into(), c.as_object().unwrap().get("head").unwrap().clone());
                    Value::Object(m)
                })
                .collect();
            out.insert("circles".into(), Value::Array(circles));
        }
    }
    Ok(Value::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn bundle_roundtrip_and_wrong_secret() {
        let s = [4u8; 13];
        let bundle = json!({ "v": 1, "invite": "some.jws.here" });
        let blob = seal_invite_bundle_with_nonce(&s, &bundle, &[9u8; 12]).unwrap();
        assert_eq!(open_invite_bundle(&s, &blob).unwrap(), bundle);
        // A different secret cannot open it (code-invalid, not decrypt-failed).
        let other = [5u8; 13];
        assert_eq!(open_invite_bundle(&other, &blob).unwrap_err().reason, "code-invalid");
        // Tampering is code-invalid too.
        let mut raw = b64u_decode(&blob, None).unwrap();
        raw[20] ^= 1;
        assert_eq!(open_invite_bundle(&s, &b64u_encode(&raw)).unwrap_err().reason, "code-invalid");
    }

    #[test]
    fn lid_and_admit_shapes() {
        let s = [4u8; 13];
        let lid = invite_lid(&s).unwrap();
        assert_eq!(lid.len(), 26);
        let key = invite_admit_key(&s).unwrap();
        assert_eq!(b64u_decode(&key, Some(32)).unwrap().len(), 32);
        assert_eq!(invite_admit_hash(&key).unwrap().len(), 43);
        // Secret shape enforced: top nibble set → malformed.
        let mut bad = [0u8; 13];
        bad[0] = 0x14;
        assert!(invite_lid(&bad).is_err());
    }

    #[test]
    fn code_chars_roundtrip() {
        let s = [4u8; 13];
        let chars = encode_code_chars(&s).unwrap();
        assert_eq!(chars.len(), 20);
        assert_eq!(decode_code_chars(&chars).unwrap(), s.to_vec());
        // Forgiving decode: lowercase, hyphens, O/I/L confusion.
        let grouped = group_code(&chars);
        assert_eq!(decode_code_chars(&grouped.to_lowercase()).unwrap(), s.to_vec());
        assert_eq!(grouped.len(), 24);
        assert!(decode_code_chars("U23456789ABCDEFGHJKM").is_none(), "U is not Crockford");
        assert!(decode_code_chars("short").is_none());
    }
}
