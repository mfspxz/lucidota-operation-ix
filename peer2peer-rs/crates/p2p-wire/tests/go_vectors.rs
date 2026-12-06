//! Known-answer tests against the Go attestation authority's vectors
//! (`testdata/go-vectors.json`, transcribed byte-for-byte from
//! `packages/core/src/__tests__/testdata/go-vectors.json` at pin cddb2472;
//! sha256 0da5d4f040621220f8ece380d0a3c8767a9e636ec531b9b96b3fbaa0c0c266d0).
//!
//! Coverage boundary, stated plainly: upstream's harness runs the full v2
//! object verifiers (objects.ts). This crate owns the layers those
//! verifiers are built on — the compact-JWS codec, strict Ed25519, the
//! strong-key (small-order) checks and the expiry predicate — and every
//! vector is exercised at exactly those layers:
//! - valid: `verify_jws` under the signer's key with the vector's typ/kid,
//!   the decoded payload equals the vector payload, and `sign_jws`
//!   reproduces the Go bytes exactly;
//! - invalid: rejection with a reason in upstream's EXPECTED_REASONS map
//!   for the vector's Go error category (for `expired`, the signature
//!   verifies and the object-layer expiry predicate is what rejects —
//!   exactly as in upstream, where verifyJws does not check expiry).

use p2p_crypto::ed25519::{assert_strong_ed25519_public_key, ed25519_public_key};
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::x25519::{assert_strong_x25519_public_key, x25519_public_key};
use p2p_crypto::sha256;
use p2p_wire::base::jws_hash;
use p2p_wire::jws::{decode_jws, sign_jws, verify_jws, MAX_JWS_BYTES};
use serde_json::Value;

fn vectors() -> Value {
    serde_json::from_str(include_str!("testdata/go-vectors.json")).unwrap()
}

fn key_x(v: &Value, signer: &str) -> Vec<u8> {
    b64u_decode(v["keys"][signer]["x"].as_str().unwrap(), Some(32)).unwrap()
}

fn key_seed(v: &Value, signer: &str) -> Vec<u8> {
    b64u_decode(v["keys"][signer]["seed"].as_str().unwrap(), Some(32)).unwrap()
}

/// Upstream's EXPECTED_REASONS (go-vectors.test.ts): Go error category ->
/// the reasons the core may give.
fn expected_reasons(category: &str) -> &'static [&'static str] {
    match category {
        "typ" => &["typ-mismatch", "malformed"],
        "kid" => &["unknown-kartr-key", "kid-mismatch"],
        "alg" => &["bad-alg"],
        "signature" => &["kartr-signature-invalid", "bad-signature"],
        "expired" => &["expired"],
        "crit" => &["malformed"],
        "malformed" => &["malformed"],
        "small_order_key" => &["small-order-key"],
        other => panic!("unmapped Go error category {other}"),
    }
}

#[test]
fn keys_derive() {
    let v = vectors();
    // Kartr kid = b64u(sha256(name))[:16].
    let kartr = &v["keys"]["kartr"];
    let kid = &b64u_encode(&sha256(kartr["name"].as_str().unwrap().as_bytes()))[..16];
    assert_eq!(kid, kartr["kid"].as_str().unwrap());
    for (name, k) in v["keys"].as_object().unwrap() {
        let seed = k["seed"].as_str().unwrap();
        if seed.is_empty() {
            // Public-only test key (smallOrder): a published point, no secret.
            assert_eq!(k["x"].as_str().unwrap().len(), 43);
            continue;
        }
        let seed = b64u_decode(seed, Some(32)).unwrap();
        assert_eq!(
            b64u_encode(&ed25519_public_key(&seed)),
            k["x"].as_str().unwrap(),
            "{name} ed25519 public key"
        );
        // X25519 seeds documented in the key notes: deviceA 0x80..0x9f, deviceB 0xa0..0xbf.
        if let Some(kpk) = k["kpk"].as_str() {
            let start = match name.as_str() {
                "deviceA" => 0x80u8,
                "deviceB" => 0xa0u8,
                _ => continue,
            };
            let xseed: Vec<u8> = (0..32).map(|i| start + i).collect();
            assert_eq!(b64u_encode(&x25519_public_key(&xseed)), kpk, "{name} x25519 public key");
        }
    }
}

#[test]
fn valid_vectors_verify_and_resign() {
    let v = vectors();
    let valid = v["valid"].as_array().unwrap();
    assert_eq!(valid.len(), 6);
    for entry in valid {
        let name = entry["name"].as_str().unwrap();
        let typ = entry["typ"].as_str().unwrap();
        let kid = entry["kid"].as_str().unwrap();
        let jws = entry["jws"].as_str().unwrap();
        let signer = entry["signer"].as_str().unwrap();
        // Verifies at the JWS layer under the signer's published key.
        let d = verify_jws(jws, typ, Some(kid), &key_x(&v, signer), None, MAX_JWS_BYTES)
            .unwrap_or_else(|e| panic!("{name}: valid vector rejected: {e}"));
        assert_eq!(Value::Object(d.payload.clone()), entry["payload"], "{name} payload");
        assert_eq!(d.header["alg"], Value::from("EdDSA"));
        // The signer reproduces Go's bytes exactly.
        let resigned = sign_jws(typ, kid, &entry["payload"], &key_seed(&v, signer));
        assert_eq!(resigned, jws, "{name}: re-signed bytes differ");
    }
}

#[test]
fn invalid_vectors_rejected() {
    let v = vectors();
    let now = v["now"].as_i64().unwrap();
    let invalid = v["invalid"].as_array().unwrap();
    assert_eq!(invalid.len(), 13);
    for entry in invalid {
        let name = entry["name"].as_str().unwrap();
        let expect_typ = entry["expect_typ"].as_str().unwrap();
        let signer = entry["signer"].as_str().unwrap();
        let jws = entry["jws"].as_str().unwrap();
        let category = entry["error"].as_str().unwrap();
        let allowed = expected_reasons(category);
        // The expected kid for the signer: device objects use kid = did,
        // Kartr objects carry their kid in the keys table.
        let kid = v["keys"][signer]["did"]
            .as_str()
            .or_else(|| v["keys"][signer]["kid"].as_str())
            .unwrap_or("");
        let reason: String = match category {
            // Object-layer rejection: the payload's own keys are weak. The
            // signature may be perfectly valid over those keys (that is the
            // trap), so the strong-key check is what must refuse.
            "small_order_key" => {
                let d = decode_jws(jws, MAX_JWS_BYTES).unwrap();
                let mut reasons = Vec::new();
                if let Some(spk) = d.payload.get("spk").and_then(Value::as_str) {
                    let bytes = b64u_decode(spk, Some(32)).unwrap();
                    if let Err(e) = assert_strong_ed25519_public_key(&bytes) {
                        reasons.push(e.reason);
                    }
                }
                if let Some(kpk) = d.payload.get("kpk").and_then(Value::as_str) {
                    let bytes = b64u_decode(kpk, Some(32)).unwrap();
                    if let Err(e) = assert_strong_x25519_public_key(&bytes) {
                        reasons.push(e.reason);
                    }
                }
                assert!(
                    reasons.contains(&"small-order-key"),
                    "{name}: no payload key was refused as small-order"
                );
                "small-order-key".to_string()
            }
            // Object-layer rejection: verifyJws (correctly) does not check
            // expiry; the v2 cert layer does. Assert both halves.
            "expired" => {
                verify_jws(jws, expect_typ, Some(kid), &key_x(&v, signer), None, MAX_JWS_BYTES)
                    .unwrap_or_else(|e| panic!("{name}: signature layer should accept, got {e}"));
                let d = decode_jws(jws, MAX_JWS_BYTES).unwrap();
                let exp = d.payload["exp"].as_i64().unwrap();
                assert!(exp <= now, "{name}: exp {exp} should be <= now {now}");
                "expired".to_string()
            }
            _ => verify_jws(jws, expect_typ, Some(kid), &key_x(&v, signer), None, MAX_JWS_BYTES)
                .expect_err(&format!("{name}: invalid vector accepted"))
                .reason
                .to_string(),
        };
        assert!(
            allowed.contains(&reason.as_str()),
            "{name}: reason {reason} not in EXPECTED_REASONS[{category}] = {allowed:?}"
        );
    }
}

#[test]
fn derived_values() {
    let v = vectors();
    let valid = v["valid"].as_array().unwrap();
    let find = |name: &str| {
        valid.iter().find(|e| e["name"] == name).unwrap()["jws"].as_str().unwrap().to_string()
    };
    let invite = find("friend_invite");
    let accept = find("friend_accept");
    // inviteHash(jws) = jwsHash.
    assert_eq!(jws_hash(&invite), v["derived"]["friend_invite.sha256_b64u"].as_str().unwrap());
    // X-P2P-Proof formats: the invite alone, and invite~accept.
    assert_eq!(v["derived"]["x_p2p_proof.invite"].as_str().unwrap(), invite);
    assert_eq!(
        v["derived"]["x_p2p_proof.friendship"].as_str().unwrap(),
        format!("{invite}~{accept}")
    );
}
