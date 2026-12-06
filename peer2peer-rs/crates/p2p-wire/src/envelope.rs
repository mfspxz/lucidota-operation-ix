//! Envelopes — a port of upstream `envelope.ts` (the shared sealing) and
//! `v3/envelope.ts` (the v3 outer payload, seal/decode/verify/open).
//! Plaintext parsing (§4.3 `parsePlaintextV3`) is the session layer's
//! concern and is not part of this module.
//!
//! The sealing, shared by every protocol version and by v3 device linking:
//!   ikm = X25519(eph, recipientKpk) [|| X25519(senderStatic, recipientKpk)]
//!         [|| extraIkm]
//!   key = HKDF-SHA256(ikm, salt = n, info)
//!   ct  = XChaCha20-Poly1305(key, n, plaintext, aad)

use p2p_crypto::aead::{aead_open, aead_seal};
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::kdf::hkdf_sha256;
use p2p_crypto::x25519::{x25519, x25519_public_key, XCHACHA_NONCE_LEN};
use p2p_crypto::{fail, random_bytes, Result};
use serde_json::{Map, Value};

use crate::base::{check_fields, is_did, is_user_id};
use crate::jws::{decode_jws, sign_jws, verify_jws, DecodedJws, MAX_ENVELOPE_BYTES};
use crate::base::TYP_MSG;

// ---------------------------------------------------------------------------
// The shared box sealing

/// The three crypto fields of a sealed box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SealedBox {
    pub n: Vec<u8>,
    pub epk: Vec<u8>,
    pub ct: Vec<u8>,
}

pub struct SealBoxParams<'a> {
    pub plaintext: &'a [u8],
    pub recipient_kpk: &'a [u8],
    pub sender_agreement_secret_key: Option<&'a [u8]>,
    pub extra_ikm: Option<&'a [u8]>,
    pub info: &'a [u8],
    pub aad: &'a [u8],
}

/// Seals with fresh random ephemeral key and nonce (upstream `sealBox`).
pub fn seal_box(p: &SealBoxParams) -> Result<SealedBox> {
    seal_box_with(p, &random_bytes(32), &random_bytes(XCHACHA_NONCE_LEN))
}

/// `sealBox` with the ephemeral secret and nonce supplied — the
/// deterministic form the upstream vector harness exercises.
pub fn seal_box_with(p: &SealBoxParams, eph_secret: &[u8], nonce: &[u8]) -> Result<SealedBox> {
    let mut ikm = x25519(eph_secret, p.recipient_kpk)?;
    if let Some(sk) = p.sender_agreement_secret_key {
        ikm.extend_from_slice(&x25519(sk, p.recipient_kpk)?);
    }
    if let Some(extra) = p.extra_ikm {
        ikm.extend_from_slice(extra);
    }
    let key = hkdf_sha256(&ikm, nonce, p.info, 32);
    Ok(SealedBox {
        n: nonce.to_vec(),
        epk: x25519_public_key(eph_secret),
        ct: aead_seal(&key, nonce, p.plaintext, p.aad),
    })
}

pub struct OpenBoxParams<'a> {
    pub recipient_agreement_secret_key: &'a [u8],
    pub sender_kpk: Option<&'a [u8]>,
    pub extra_ikm: Option<&'a [u8]>,
    pub info: &'a [u8],
    pub aad: &'a [u8],
}

/// Inverse of `sealBox`: pass the sender's static `kpk` iff the sealer used
/// its static key.
pub fn open_box(bx: &SealedBox, p: &OpenBoxParams) -> Result<Vec<u8>> {
    let mut ikm = x25519(p.recipient_agreement_secret_key, &bx.epk)?;
    if let Some(kpk) = p.sender_kpk {
        ikm.extend_from_slice(&x25519(p.recipient_agreement_secret_key, kpk)?);
    }
    if let Some(extra) = p.extra_ikm {
        ikm.extend_from_slice(extra);
    }
    let key = hkdf_sha256(&ikm, &bx.n, p.info, 32);
    aead_open(&key, &bx.n, &bx.ct, p.aad)
}

// ---------------------------------------------------------------------------
// Profiles and AAD / KDF strings

/// The protocol-specific strings of the envelope AAD and KDF info.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopeProfile {
    pub aad_prefix: &'static str,
    pub kdf_info_prefix: &'static str,
}

pub const ENVELOPE_PROFILE_V2: EnvelopeProfile =
    EnvelopeProfile { aad_prefix: "p2p/v1", kdf_info_prefix: "p2p/v1/msg" };
pub const ENVELOPE_PROFILE_V3: EnvelopeProfile =
    EnvelopeProfile { aad_prefix: "p2p/v3", kdf_info_prefix: "p2p/v3/msg" };

/// The fields the AAD binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AadFields {
    pub from: String,
    pub fdid: String,
    pub to: String,
    pub tdid: String,
    pub own: String,
    pub sid: String,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
}

pub fn envelope_aad(h: &AadFields, profile: EnvelopeProfile) -> Vec<u8> {
    format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        profile.aad_prefix, h.from, h.fdid, h.to, h.tdid, h.own, h.sid, h.seq, h.ts, h.kind
    )
    .into_bytes()
}

pub fn envelope_kdf_info(fdid: &str, tdid: &str, profile: EnvelopeProfile) -> Vec<u8> {
    format!("{}|{}|{}", profile.kdf_info_prefix, fdid, tdid).into_bytes()
}

// ---------------------------------------------------------------------------
// v3 envelopes

pub const ENVELOPE_VERSION_V3: i64 = 3;

/// §4.3: the reserved session ids.
pub const CONTACT_SID_V3: &str = "~contact";
pub const CIRCLE_SID: &str = "~circle";
pub const RECEIPT_SID: &str = "~receipt";

pub const CORE_KINDS_V3: &[&str] =
    &["msg", "roster", "idle", "status", "sync", "unfriend", "contact", "circle", "receipt"];

/// `^x:[a-z][a-z0-9]{0,15}\.[a-z][a-z0-9_-]{0,31}$`
pub fn is_extension_kind(k: &str) -> bool {
    let Some(rest) = k.strip_prefix("x:") else { return false };
    let Some((ns, ty)) = rest.split_once('.') else { return false };
    let nsb = ns.as_bytes();
    !nsb.is_empty()
        && nsb.len() <= 16
        && nsb[0].is_ascii_lowercase()
        && nsb.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && !ty.is_empty()
        && ty.len() <= 32
        && ty.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

pub fn is_kind_v3(k: &str) -> bool {
    CORE_KINDS_V3.contains(&k) || is_extension_kind(k)
}

/// The name of a core kind defined after this version:
/// `^[a-z][a-z0-9_-]{0,31}$` and not a known kind.
pub fn is_future_kind(k: &str) -> bool {
    let b = k.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-')
        && !is_kind_v3(k)
}

/// Kinds authorised by §4.2 against the (own, sid) roster.
pub fn is_session_kind(k: &str) -> bool {
    matches!(k, "msg" | "roster" | "idle" | "status") || is_extension_kind(k)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvelopeV3Payload {
    pub v: i64,
    pub from: String,
    pub fdid: String,
    /// The sender device's §2.3 certificate.
    pub fcert: String,
    pub to: String,
    pub tdid: String,
    pub own: String,
    pub sid: String,
    pub seq: i64,
    /// Milliseconds since the epoch.
    pub ts: i64,
    pub n: String,
    pub epk: String,
    pub ct: String,
    pub kind: String,
}

impl EnvelopeV3Payload {
    pub fn aad_fields(&self) -> AadFields {
        AadFields {
            from: self.from.clone(),
            fdid: self.fdid.clone(),
            to: self.to.clone(),
            tdid: self.tdid.clone(),
            own: self.own.clone(),
            sid: self.sid.clone(),
            seq: self.seq,
            ts: self.ts,
            kind: self.kind.clone(),
        }
    }

    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("v".into(), Value::from(self.v));
        m.insert("from".into(), Value::String(self.from.clone()));
        m.insert("fdid".into(), Value::String(self.fdid.clone()));
        m.insert("fcert".into(), Value::String(self.fcert.clone()));
        m.insert("to".into(), Value::String(self.to.clone()));
        m.insert("tdid".into(), Value::String(self.tdid.clone()));
        m.insert("own".into(), Value::String(self.own.clone()));
        m.insert("sid".into(), Value::String(self.sid.clone()));
        m.insert("seq".into(), Value::from(self.seq));
        m.insert("ts".into(), Value::from(self.ts));
        m.insert("n".into(), Value::String(self.n.clone()));
        m.insert("epk".into(), Value::String(self.epk.clone()));
        m.insert("ct".into(), Value::String(self.ct.clone()));
        m.insert("kind".into(), Value::String(self.kind.clone()));
        Value::Object(m)
    }
}

/// Structural validation of the outer payload (all a relay can check
/// without keys).
pub fn validate_envelope_v3_payload(p: &Map<String, Value>) -> Result<EnvelopeV3Payload> {
    if p.get("v") != Some(&Value::from(ENVELOPE_VERSION_V3)) {
        return fail("malformed", "unsupported envelope v");
    }
    check_fields(
        p,
        &["v", "from", "fdid", "fcert", "to", "tdid", "own", "sid", "seq", "ts", "n", "epk", "ct", "kind"],
        "envelope",
    )?;
    for k in ["fcert", "sid", "n", "epk", "ct"] {
        match p.get(k) {
            Some(Value::String(s)) if !s.is_empty() => {}
            _ => return fail("malformed", format!("{k} must be a non-empty string")),
        }
    }
    for k in ["from", "to", "own"] {
        match p.get(k).and_then(Value::as_str) {
            Some(s) if is_user_id(s) => {}
            _ => return fail("malformed", format!("{k} must be a v3 userId")),
        }
    }
    let fdid = p.get("fdid").and_then(Value::as_str).unwrap_or("");
    let tdid = p.get("tdid").and_then(Value::as_str).unwrap_or("");
    if !is_did(fdid) || !is_did(tdid) {
        return fail("malformed", "fdid/tdid must be v3 device ids");
    }
    for k in ["seq", "ts"] {
        match p.get(k).and_then(crate::base::json_int) {
            Some(i) if i >= 0 => {}
            _ => return fail("malformed", format!("{k} must be an integer")),
        }
    }
    let kind = p.get("kind").and_then(Value::as_str).unwrap_or("");
    if !is_kind_v3(kind) && !is_future_kind(kind) {
        return fail("malformed", format!("unknown kind {kind:?}"));
    }
    let sid = p.get("sid").and_then(Value::as_str).unwrap_or("");
    if sid.contains('|') {
        return fail("malformed", "sid must not contain \"|\"");
    }
    let own = p.get("own").and_then(Value::as_str).unwrap_or("");
    let from = p.get("from").and_then(Value::as_str).unwrap_or("");
    let reserved = match kind {
        "contact" => Some(CONTACT_SID_V3),
        "circle" => Some(CIRCLE_SID),
        "receipt" => Some(RECEIPT_SID),
        _ => None,
    };
    if let Some(want) = reserved {
        if sid != want {
            return fail("malformed", format!("kind {kind} requires sid {want}"));
        }
        if own != from {
            return fail("malformed", format!("kind {kind} requires own == from"));
        }
    } else if sid == CONTACT_SID_V3 || sid == CIRCLE_SID || sid == RECEIPT_SID {
        return fail("malformed", format!("sid {sid} is reserved"));
    }
    let get = |k: &str| p.get(k).and_then(Value::as_str).unwrap().to_string();
    b64u_decode(&get("n"), Some(XCHACHA_NONCE_LEN))?;
    b64u_decode(&get("epk"), Some(32))?;
    b64u_decode(&get("ct"), None)?;
    Ok(EnvelopeV3Payload {
        v: ENVELOPE_VERSION_V3,
        from: from.to_string(),
        fdid: fdid.to_string(),
        fcert: get("fcert"),
        to: get("to"),
        tdid: tdid.to_string(),
        own: own.to_string(),
        sid: sid.to_string(),
        seq: crate::base::json_int(p.get("seq").unwrap()).unwrap(),
        ts: crate::base::json_int(p.get("ts").unwrap()).unwrap(),
        n: get("n"),
        epk: get("epk"),
        ct: get("ct"),
        kind: kind.to_string(),
    })
}

pub struct SealV3Params<'a> {
    pub from: String,
    pub fdid: String,
    pub fcert: String,
    pub to: String,
    pub tdid: String,
    pub own: String,
    pub sid: String,
    pub seq: i64,
    pub ts: i64,
    pub kind: String,
    /// The plaintext object; serialized with JSON.stringify semantics.
    pub plaintext: &'a Value,
    pub sender_signing_secret_key: &'a [u8],
    pub sender_agreement_secret_key: &'a [u8],
    /// The recipient device's `kpk` (from its certificate).
    pub recipient_kpk: &'a [u8],
}

/// Seals and signs a v3 envelope for one recipient device.
pub fn seal_envelope_v3(params: &SealV3Params) -> Result<String> {
    let aad_fields = AadFields {
        from: params.from.clone(),
        fdid: params.fdid.clone(),
        to: params.to.clone(),
        tdid: params.tdid.clone(),
        own: params.own.clone(),
        sid: params.sid.clone(),
        seq: params.seq,
        ts: params.ts,
        kind: params.kind.clone(),
    };
    let pt = serde_json::to_string(params.plaintext).unwrap();
    let bx = seal_box(&SealBoxParams {
        plaintext: pt.as_bytes(),
        recipient_kpk: params.recipient_kpk,
        sender_agreement_secret_key: Some(params.sender_agreement_secret_key),
        extra_ikm: None,
        info: &envelope_kdf_info(&params.fdid, &params.tdid, ENVELOPE_PROFILE_V3),
        aad: &envelope_aad(&aad_fields, ENVELOPE_PROFILE_V3),
    })?;
    let payload = EnvelopeV3Payload {
        v: ENVELOPE_VERSION_V3,
        from: params.from.clone(),
        fdid: params.fdid.clone(),
        fcert: params.fcert.clone(),
        to: params.to.clone(),
        tdid: params.tdid.clone(),
        own: params.own.clone(),
        sid: params.sid.clone(),
        seq: params.seq,
        ts: params.ts,
        n: b64u_encode(&bx.n),
        epk: b64u_encode(&bx.epk),
        ct: b64u_encode(&bx.ct),
        kind: params.kind.clone(),
    };
    validate_envelope_v3_payload(payload.to_value().as_object().unwrap())?;
    let jws = sign_jws(TYP_MSG, &params.fdid, &payload.to_value(), params.sender_signing_secret_key);
    if jws.len() > MAX_ENVELOPE_BYTES {
        return fail("malformed", format!("envelope is {} bytes, max {MAX_ENVELOPE_BYTES}", jws.len()));
    }
    Ok(jws)
}

/// Structural decode: size cap, typ, payload shape and kid == fdid. No
/// signature check.
pub fn decode_envelope_v3(jws: &str) -> Result<(DecodedJws, EnvelopeV3Payload)> {
    let d = decode_jws(jws, MAX_ENVELOPE_BYTES)?;
    if d.typ() != TYP_MSG {
        return fail("typ-mismatch", format!("typ {} != {TYP_MSG}", d.typ()));
    }
    let p = validate_envelope_v3_payload(&d.payload)?;
    if d.kid() != p.fdid {
        return fail("kid-mismatch", format!("kid {} != fdid {}", d.kid(), p.fdid));
    }
    Ok((d, p))
}

pub fn verify_envelope_v3_signature(jws: &str, sender_spk: &[u8]) -> Result<(DecodedJws, EnvelopeV3Payload)> {
    let (d, p) = decode_envelope_v3(jws)?;
    verify_jws(jws, TYP_MSG, Some(&p.fdid), sender_spk, None, MAX_ENVELOPE_BYTES)?;
    Ok((d, p))
}

/// Decrypts. The caller must already have run the §4.1 receiver checks.
pub fn open_envelope_v3(
    payload: &EnvelopeV3Payload,
    recipient_agreement_secret_key: &[u8],
    sender_kpk: &[u8],
) -> Result<Vec<u8>> {
    let bx = SealedBox {
        n: b64u_decode(&payload.n, Some(XCHACHA_NONCE_LEN))?,
        epk: b64u_decode(&payload.epk, Some(32))?,
        ct: b64u_decode(&payload.ct, None)?,
    };
    open_box(
        &bx,
        &OpenBoxParams {
            recipient_agreement_secret_key,
            sender_kpk: Some(sender_kpk),
            extra_ikm: None,
            info: &envelope_kdf_info(&payload.fdid, &payload.tdid, ENVELOPE_PROFILE_V3),
            aad: &envelope_aad(&payload.aad_fields(), ENVELOPE_PROFILE_V3),
        },
    )
}

/// The v3 AAD for a header (upstream `envelopeAadV3`).
pub fn envelope_aad_v3(h: &AadFields) -> Vec<u8> {
    envelope_aad(h, ENVELOPE_PROFILE_V3)
}

/// The v3 KDF info (upstream `envelopeKdfInfoV3`).
pub fn envelope_kdf_info_v3(fdid: &str, tdid: &str) -> Vec<u8> {
    envelope_kdf_info(fdid, tdid, ENVELOPE_PROFILE_V3)
}
