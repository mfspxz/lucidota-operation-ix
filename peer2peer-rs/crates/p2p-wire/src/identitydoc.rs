//! Identity documents (§2.5) — a port of upstream `v3/identitydoc.ts`,
//! up through the link rules, freshness, the single-writer schedule and
//! merge fields. (The chain store — upstream's `IdentityChain` — is a
//! separate store concern and is not part of this crate's phase-2 scope.)
//!
//! A document is the issuer's allowlist: §2.3 rule 6 reads its `devices`.
//! While an identity is forked, the effective allowlist is the
//! intersection of the branches' `devices` (see `intersect_devices`).

use p2p_crypto::ed25519::assert_strong_ed25519_public_key;
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::{fail, P2pError, Result};
use serde_json::{json, Map, Value};

use crate::base::{
    ascii_compare, bytes_field, check_fields, check_issued, did_field, int_field, jws_hash,
    now_sec, str_array, str_field, user_id_field, user_id_from_ik, DEFAULT_SKEW_SEC, DAY,
    HOUR, IDENTITY_DOC_MAX_TTL_SEC, IDENTITY_FAIL_CLOSED_AFTER_SEC, IK_KID, MAX_DEVICES,
    MAX_RELAYS, TYP_IDENTITY,
};
use crate::identity::{
    assert_valid_name, parse_rotation_statement, verify_rotation_signatures, IdentityKey,
    RotationStatement,
};
use crate::jws::{decode_typed, sign_jws, verify_jws, MAX_JWS_BYTES};
use crate::relayurl::is_canonical_relay_url;
use crate::sanitize::{sanitize_peer_text, CAP_BIO};

// ---------------------------------------------------------------------------
// Profile (draft 3 additions)

pub const PROFILE_BIO_MAX: usize = 280;
pub const PROFILE_LINKS_MAX: usize = 5;
pub const PROFILE_URL_MAX: usize = 512;
pub const PROFILE_AVATAR_DATA_MAX: usize = 4 * 1024;

fn is_https_url(s: &str) -> bool {
    crate::relayurl::is_https_url(s, PROFILE_URL_MAX)
}

fn is_data_avatar(s: &str) -> bool {
    // ^data:image\/(png|jpeg|webp|gif);base64,[A-Za-z0-9+/]+={0,2}$
    let Some(rest) = s.strip_prefix("data:image/") else { return false };
    let Some((kind, b64)) = rest.split_once(";base64,") else { return false };
    if !matches!(kind, "png" | "jpeg" | "webp" | "gif") || b64.is_empty() {
        return false;
    }
    let pad = b64.bytes().rev().take_while(|&b| b == b'=').count();
    pad <= 2
        && b64[..b64.len() - pad]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/')
}

/// Validates a profile and returns the normalized copy (known fields only,
/// in upstream's construction order).
pub fn validate_profile(v: &Value) -> Result<Value> {
    let p = v
        .as_object()
        .ok_or_else(|| P2pError::malformed("profile must be an object"))?;
    check_fields(p, &["bio", "avatar", "links"], "profile")?;
    let mut out = Map::new();
    if let Some(bio) = p.get("bio") {
        let bio = bio.as_str().filter(|s| s.chars().count() <= PROFILE_BIO_MAX);
        match bio {
            Some(b) => out.insert("bio".into(), Value::String(b.to_string())),
            None => return fail("malformed", format!("profile.bio must be ≤ {PROFILE_BIO_MAX} chars")),
        };
    }
    if let Some(a) = p.get("avatar") {
        let ok = a.as_str().map(|s| {
            is_https_url(s) || (s.chars().count() <= PROFILE_AVATAR_DATA_MAX && is_data_avatar(s))
        }) == Some(true);
        if !ok {
            return fail(
                "malformed",
                "profile.avatar must be an https URL or a ≤ 4 KiB data:image/(png|jpeg|webp|gif) URI",
            );
        }
        out.insert("avatar".into(), a.clone());
    }
    if p.get("links").is_some() {
        let links = str_array(p, "links", Some(PROFILE_LINKS_MAX), true, &|s| {
            if is_https_url(s) {
                Ok(())
            } else {
                fail("malformed", "profile.links entries must be https URLs")
            }
        })?;
        out.insert("links".into(), Value::Array(links.into_iter().map(Value::String).collect()));
    }
    Ok(Value::Object(out))
}

/// What a client may show of a peer's profile (upstream `displayProfile`).
pub fn display_profile(profile: Option<&Value>) -> Value {
    let mut out = Map::new();
    out.insert("links".into(), json!([]));
    let Some(p) = profile.and_then(Value::as_object) else {
        return Value::Object(out);
    };
    if let Some(bio) = p.get("bio").and_then(Value::as_str) {
        out.insert("bio".into(), Value::String(sanitize_peer_text(bio, CAP_BIO)));
    }
    let mut links = Vec::new();
    if let Some(arr) = p.get("links").and_then(Value::as_array) {
        for l in arr.iter().filter_map(Value::as_str) {
            let s = sanitize_peer_text(l, PROFILE_URL_MAX);
            if s == l && is_https_url(&s) {
                links.push(Value::String(s));
            }
        }
    }
    out.insert("links".into(), Value::Array(links));
    if let Some(a) = p.get("avatar").and_then(Value::as_str) {
        if is_data_avatar(a) && a.chars().count() <= PROFILE_AVATAR_DATA_MAX {
            out.insert("avatar".into(), json!({ "kind": "inline", "dataUri": a }));
        } else if is_https_url(a) && sanitize_peer_text(a, PROFILE_URL_MAX) == a {
            out.insert("avatar".into(), json!({ "kind": "remote", "url": a, "requiresOptIn": true }));
        }
    }
    Value::Object(out)
}

// ---------------------------------------------------------------------------
// dinfo

/// A client version string: at most 40 of [A-Za-z0-9._+-].
pub fn is_client_version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 40
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'+' | b'-'))
}

pub const DINFO_CAPS_MAX: usize = 16;

fn is_dinfo_cap(s: &str) -> bool {
    // ^(?:x:)?[a-z][a-z0-9_-]*(?:\.[a-z0-9_-]+)*$
    let body = s.strip_prefix("x:").unwrap_or(s);
    let mut parts = body.split('.');
    let first = parts.next().unwrap_or("");
    let fb = first.as_bytes();
    if fb.is_empty() || !fb[0].is_ascii_lowercase() {
        return false;
    }
    if !fb.iter().all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-') {
        return false;
    }
    parts.all(|p| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    })
}

fn validate_device_info(v: &Value, devices: &[String]) -> Result<Value> {
    let o = v
        .as_object()
        .ok_or_else(|| P2pError::malformed("dinfo must be an object"))?;
    if o.len() > MAX_DEVICES {
        return fail("malformed", format!("dinfo has more than {MAX_DEVICES} entries"));
    }
    let mut out = Map::new();
    for (did, e) in o {
        if !devices.contains(did) {
            return fail("malformed", format!("dinfo names {}, which isn't a listed device", &did[..did.len().min(64)]));
        }
        let e = e
            .as_object()
            .ok_or_else(|| P2pError::malformed("a dinfo entry must be an object"))?;
        check_fields(e, &["caps", "client"], "dinfo entry")?;
        let caps = e.get("caps").and_then(Value::as_array);
        let caps_ok = match caps {
            Some(c) => {
                c.len() <= DINFO_CAPS_MAX
                    && c.iter().all(|x| matches!(x, Value::String(s) if s.len() <= 40 && is_dinfo_cap(s)))
                    && {
                        let mut seen = std::collections::HashSet::new();
                        c.iter().all(|x| seen.insert(x.as_str().unwrap()))
                    }
            }
            None => false,
        };
        if !caps_ok {
            return fail(
                "malformed",
                format!("dinfo caps must be at most {DINFO_CAPS_MAX} distinct caps of [a-z0-9._-]"),
            );
        }
        let mut entry = Map::new();
        entry.insert("caps".into(), e.get("caps").unwrap().clone());
        if let Some(client) = e.get("client") {
            match client.as_str() {
                Some(c) if is_client_version(c) => {
                    entry.insert("client".into(), Value::String(c.to_string()));
                }
                _ => return fail("malformed", "dinfo client must be a version string"),
            }
        }
        out.insert(did.clone(), Value::Object(entry));
    }
    Ok(Value::Object(out))
}

// ---------------------------------------------------------------------------
// The document payload

#[derive(Debug, Clone, PartialEq)]
pub struct IdentityDocPayload {
    pub iss: String,
    /// b64u of the identity public key.
    pub ik: String,
    pub ver: i64,
    /// jwsHash of the previous version; None iff ver 1.
    pub prev: Option<String>,
    pub name: String,
    pub relays: Vec<String>,
    pub devices: Vec<String>,
    pub keyholders: Vec<String>,
    pub certs: Option<Vec<String>>,
    pub proofs: Option<Vec<String>>,
    pub profile: Option<Value>,
    /// The key-holding device that published this version.
    pub by: String,
    /// Merge versions only: jwsHash of the other tip.
    pub merge: Option<String>,
    /// P3 (§2.8): the old identity's final version carries a rotation.
    pub rotation: Option<RotationStatement>,
    pub dinfo: Option<Value>,
    pub iat: i64,
    pub exp: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedIdentityDoc {
    pub payload: IdentityDocPayload,
    pub jws: String,
    /// jwsHash(jws).
    pub hash: String,
    pub ik_public_key: Vec<u8>,
}

const DOC_FIELDS: &[&str] = &[
    "iss", "ik", "ver", "prev", "name", "relays", "devices", "keyholders", "certs", "proofs",
    "profile", "by", "merge", "rotation", "dinfo", "iat", "exp",
];

fn hash_field(o: &Map<String, Value>, k: &str) -> Result<String> {
    bytes_field(o, k, 32)
}

/// Structural validation of a document payload (upstream
/// `validateIdentityDocPayload`).
pub fn validate_identity_doc_payload(p: &Map<String, Value>) -> Result<IdentityDocPayload> {
    check_fields(p, DOC_FIELDS, "identity document")?;
    let ver = int_field(p, "ver", 1)?;
    let prev: Option<String> = if ver == 1 {
        if p.get("prev") != Some(&Value::Null) {
            return fail("malformed", "ver 1 must have prev: null");
        }
        None
    } else {
        Some(hash_field(p, "prev")?)
    };
    let name = str_field(p, "name")?;
    assert_valid_name(&name)?;
    let relays = str_array(p, "relays", Some(MAX_RELAYS), true, &|r| {
        if is_canonical_relay_url(r) {
            Ok(())
        } else {
            fail("malformed", format!("relay {r} is not canonical (§5.1)"))
        }
    })?;
    if relays.is_empty() {
        return fail("malformed", "an identity document lists 1–5 relays");
    }
    let devices = str_array(p, "devices", Some(MAX_DEVICES), true, &|d| {
        if crate::base::is_did(d) {
            Ok(())
        } else {
            fail("malformed", format!("devices entry {d} is not a device id"))
        }
    })?;
    let devices_for_kh = devices.clone();
    let keyholders = str_array(p, "keyholders", None, true, &|d| {
        if devices_for_kh.contains(&d.to_string()) {
            Ok(())
        } else {
            fail("malformed", format!("keyholder {d} is not in devices"))
        }
    })?;
    let by = did_field(p, "by")?;
    let certs = if p.get("certs").is_some() {
        Some(str_array(p, "certs", Some(MAX_DEVICES), true, &|_| Ok(()))?)
    } else {
        None
    };
    let proofs = if p.get("proofs").is_some() {
        Some(str_array(p, "proofs", Some(16), true, &|_| Ok(()))?)
    } else {
        None
    };
    let profile = match p.get("profile") {
        Some(v) => Some(validate_profile(v)?),
        None => None,
    };
    let dinfo = match p.get("dinfo") {
        Some(v) => Some(validate_device_info(v, &devices)?),
        None => None,
    };
    let merge = if p.get("merge").is_some() {
        if ver < 2 {
            return fail("malformed", "a merge version has ver ≥ 2");
        }
        let m = hash_field(p, "merge")?;
        if Some(&m) == prev.as_ref() {
            return fail("merge-invalid", "merge and prev name the same version");
        }
        Some(m)
    } else {
        None
    };
    let rotation = match p.get("rotation") {
        Some(v) => {
            let r = parse_rotation_statement(v)?;
            if !devices.is_empty() || !keyholders.is_empty() {
                return fail("malformed", "a rotation version lists no devices and no key holders");
            }
            if merge.is_some() {
                return fail("malformed", "a rotation version is not a merge");
            }
            Some(r)
        }
        None => None,
    };
    if !devices.is_empty() && !keyholders.contains(&by) {
        return fail("malformed", "by must be one of keyholders");
    }
    let iat = int_field(p, "iat", 0)?;
    let exp = int_field(p, "exp", 0)?;
    if exp <= iat {
        return fail("malformed", "exp must be after iat");
    }
    if exp - iat > IDENTITY_DOC_MAX_TTL_SEC {
        return fail("malformed", "an identity document lives at most 30 days");
    }
    Ok(IdentityDocPayload {
        iss: user_id_field(p, "iss")?,
        ik: bytes_field(p, "ik", 32)?,
        ver,
        prev,
        name,
        relays,
        devices,
        keyholders,
        certs,
        proofs,
        profile,
        by,
        merge,
        rotation,
        dinfo,
        iat,
        exp,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct CreateIdentityDocParams {
    pub ver: i64,
    pub prev: Option<String>,
    pub name: String,
    pub relays: Vec<String>,
    pub devices: Vec<String>,
    pub keyholders: Vec<String>,
    pub by: String,
    pub certs: Option<Vec<String>>,
    pub proofs: Option<Vec<String>>,
    pub profile: Option<Value>,
    pub merge: Option<String>,
    pub rotation: Option<RotationStatement>,
    pub dinfo: Option<Value>,
    pub iat: Option<i64>,
    pub ttl_sec: Option<i64>,
}

fn strings(v: &[String]) -> Value {
    Value::Array(v.iter().map(|s| Value::String(s.clone())).collect())
}

pub fn create_identity_doc(ik: &IdentityKey, params: &CreateIdentityDocParams) -> Result<String> {
    let iat = params.iat.unwrap_or_else(now_sec);
    // Field order is upstream's construction order; the signature covers
    // exactly this serialization.
    let mut m = Map::new();
    m.insert("iss".into(), Value::String(ik.user_id.clone()));
    m.insert("ik".into(), Value::String(b64u_encode(&ik.public_key)));
    m.insert("ver".into(), Value::from(params.ver));
    m.insert("prev".into(), params.prev.clone().map(Value::String).unwrap_or(Value::Null));
    m.insert("name".into(), Value::String(params.name.clone()));
    m.insert("relays".into(), strings(&params.relays));
    m.insert("devices".into(), strings(&params.devices));
    m.insert("keyholders".into(), strings(&params.keyholders));
    if let Some(certs) = &params.certs {
        m.insert("certs".into(), strings(certs));
    }
    if let Some(proofs) = &params.proofs {
        m.insert("proofs".into(), strings(proofs));
    }
    if let Some(profile) = &params.profile {
        m.insert("profile".into(), profile.clone());
    }
    m.insert("by".into(), Value::String(params.by.clone()));
    if let Some(merge) = &params.merge {
        m.insert("merge".into(), Value::String(merge.clone()));
    }
    if let Some(rotation) = &params.rotation {
        m.insert("rotation".into(), rotation.to_value());
    }
    if let Some(dinfo) = &params.dinfo {
        m.insert("dinfo".into(), dinfo.clone());
    }
    m.insert("iat".into(), Value::from(iat));
    m.insert("exp".into(), Value::from(iat + params.ttl_sec.unwrap_or(IDENTITY_DOC_MAX_TTL_SEC)));
    validate_identity_doc_payload(&m)?;
    let jws = sign_jws(TYP_IDENTITY, IK_KID, &Value::Object(m), &ik.secret_key);
    if jws.len() > MAX_JWS_BYTES {
        return fail("malformed", format!("identity document is {} bytes, max {MAX_JWS_BYTES}", jws.len()));
    }
    Ok(jws)
}

/// Structural decode (no signature check), for routing.
pub fn peek_identity_doc(jws: &str) -> Result<(IdentityDocPayload, String)> {
    let d = decode_typed(jws, TYP_IDENTITY, MAX_JWS_BYTES)?;
    Ok((validate_identity_doc_payload(&d.payload)?, jws_hash(jws)))
}

/// The document on its own: typ, kid, structure, small-order ik,
/// iss == H(ik), and the signature. No time checks: relays serve and
/// authenticate against expired documents (§2.5). (Upstream memoizes the
/// strong-ik check in a bounded set; the memo is semantics-neutral and is
/// not reproduced here.)
pub fn verify_identity_doc_signature(jws: &str) -> Result<VerifiedIdentityDoc> {
    let d = decode_typed(jws, TYP_IDENTITY, MAX_JWS_BYTES)?;
    if d.kid() != IK_KID {
        return fail("kid-mismatch", format!("kid {} != {IK_KID}", d.kid()));
    }
    let p = validate_identity_doc_payload(&d.payload)?;
    let ik_public_key = b64u_decode(&p.ik, Some(32))?;
    // Hash first: a stranger's junk costs one SHA-256, no curve work.
    if user_id_from_ik(&ik_public_key)? != p.iss {
        return fail("issuer-mismatch", "iss is not the fingerprint of ik");
    }
    assert_strong_ed25519_public_key(&ik_public_key)?;
    verify_jws(jws, TYP_IDENTITY, Some(IK_KID), &ik_public_key, None, MAX_JWS_BYTES)?;
    if let Some(rotation) = &p.rotation {
        check_doc_rotation(&p, rotation)?;
    }
    Ok(VerifiedIdentityDoc { payload: p, jws: jws.to_string(), hash: jws_hash(jws), ik_public_key })
}

/// P3: a rotation carried by a document is from this identity and was
/// signed no later than the document (with the usual skew).
fn check_doc_rotation(p: &IdentityDocPayload, rotation: &RotationStatement) -> Result<()> {
    let r = verify_rotation_signatures(rotation)?;
    if r.from != p.iss || b64u_encode(&r.old_ik) != p.ik {
        return fail("rotation-invalid", "the document's rotation is another identity's");
    }
    if r.iat > p.iat + DEFAULT_SKEW_SEC {
        return fail("rotation-invalid", "the rotation is newer than the document carrying it");
    }
    Ok(())
}

/// `verify_identity_doc_signature` plus "not issued in the future".
pub fn verify_identity_doc(
    jws: &str,
    now: Option<i64>,
    skew: Option<i64>,
) -> Result<VerifiedIdentityDoc> {
    let doc = verify_identity_doc_signature(jws)?;
    check_issued(doc.payload.iat, now.unwrap_or_else(now_sec), skew.unwrap_or(DEFAULT_SKEW_SEC))?;
    Ok(doc)
}

// ---------------------------------------------------------------------------
// Chain links (§2.5, §5.6)

/// Of two fork tips, the one a merge names as `prev`: the higher ver, on a
/// tie the higher jwsHash.
pub fn merge_prev_tip<'a, T: HasVerHash>(a: &'a T, b: &'a T) -> (&'a T, &'a T) {
    if a.ver() != b.ver() {
        if a.ver() > b.ver() {
            (a, b)
        } else {
            (b, a)
        }
    } else if ascii_compare(a.hash(), b.hash()) == std::cmp::Ordering::Greater {
        (a, b)
    } else {
        (b, a)
    }
}

pub trait HasVerHash {
    fn ver(&self) -> i64;
    fn hash(&self) -> &str;
}

impl HasVerHash for VerifiedIdentityDoc {
    fn ver(&self) -> i64 {
        self.payload.ver
    }
    fn hash(&self) -> &str {
        &self.hash
    }
}

fn same_identity(a: &VerifiedIdentityDoc, b: &VerifiedIdentityDoc) -> Result<()> {
    if a.payload.iss != b.payload.iss || a.payload.ik != b.payload.ik {
        return fail("issuer-mismatch", "versions of different identities");
    }
    Ok(())
}

fn subset(a: &[String], of: &[&[String]]) -> bool {
    a.iter().all(|x| of.iter().all(|s| s.contains(x)))
}

/// The link rules between already-verified versions (no signature work).
pub fn check_link(
    prev: &VerifiedIdentityDoc,
    doc: &VerifiedIdentityDoc,
    other: Option<&VerifiedIdentityDoc>,
) -> Result<()> {
    same_identity(prev, doc)?;
    // P3 (§2.8): a rotation version is the identity's last.
    if prev.payload.rotation.is_some() || other.map(|o| o.payload.rotation.is_some()).unwrap_or(false) {
        return fail("identity-rotated", format!("{} was rotated: no version may follow its final one", doc.payload.iss));
    }
    if doc.payload.prev.as_deref() != Some(prev.hash.as_str()) {
        return fail(
            "chain-broken",
            format!("prev {:?} != jwsHash of the given version", doc.payload.prev),
        );
    }
    if doc.payload.merge.is_none() {
        if doc.payload.ver != prev.payload.ver + 1 {
            return fail("chain-broken", format!("ver {} != {} + 1", doc.payload.ver, prev.payload.ver));
        }
        return Ok(());
    }
    let other = other.ok_or_else(|| P2pError::new("merge-invalid", "merge parent not supplied"))?;
    same_identity(other, doc)?;
    if doc.payload.merge.as_deref() != Some(other.hash.as_str()) {
        return fail("merge-invalid", "merge does not name the given version");
    }
    if doc.payload.ver != prev.payload.ver.max(other.payload.ver) + 1 {
        return fail("merge-invalid", "merge ver must be max(tip vers) + 1");
    }
    let (tip, _) = merge_prev_tip(prev, other);
    if tip.hash != prev.hash {
        return fail("merge-invalid", "prev must be the tip with the higher ver (tie: higher jwsHash)");
    }
    if !subset(&doc.payload.devices, &[&prev.payload.devices, &other.payload.devices]) {
        return fail("merge-adds-device", "merge.devices ⊄ A.devices ∩ B.devices");
    }
    if !subset(&doc.payload.keyholders, &[&prev.payload.keyholders, &other.payload.keyholders]) {
        return fail("merge-adds-device", "merge.keyholders ⊄ A.keyholders ∩ B.keyholders");
    }
    Ok(())
}

/// Verifies `doc_jws` as a link of its chain (§2.5, §5.6). With no parent,
/// a ver > 1 document is an UNANCHORED root (see upstream's comment); a
/// merge can't be checked without its parents and is refused.
pub fn verify_identity_doc_link(
    prev_doc_jws: Option<&str>,
    doc_jws: &str,
    merge_doc_jws: Option<&str>,
    now: Option<i64>,
    skew: Option<i64>,
) -> Result<VerifiedIdentityDoc> {
    let doc = verify_identity_doc(doc_jws, now, skew)?;
    let prev_jws = match prev_doc_jws {
        None => {
            if doc.payload.merge.is_some() {
                return fail("merge-invalid", "a merge needs both parents");
            }
            return Ok(doc);
        }
        Some(p) => p,
    };
    if doc.payload.merge.is_some() && merge_doc_jws.is_none() {
        return fail("merge-invalid", "merge parent not supplied");
    }
    let prev = verify_identity_doc_signature(prev_jws)?;
    let other = merge_doc_jws.map(verify_identity_doc_signature).transpose()?;
    check_link(&prev, &doc, other.as_ref())?;
    Ok(doc)
}

/// The effective allowlist of a forked identity (§2.3 rule 6): the
/// intersection of every held tip's `devices`, in the first tip's order.
pub fn intersect_devices(tips: &[&VerifiedIdentityDoc]) -> Vec<String> {
    let Some((first, rest)) = tips.split_first() else {
        return Vec::new();
    };
    first
        .payload
        .devices
        .iter()
        .filter(|d| rest.iter().all(|t| t.payload.devices.contains(d)))
        .cloned()
        .collect()
}

// ---------------------------------------------------------------------------
// Expiry and freshness (§2.5)

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityFreshness {
    Fresh,
    Expired,
    FailClosed,
}

/// fresh before `exp`; expired from `exp`; fail-closed when more than 60
/// days past `exp`.
pub fn identity_freshness(exp: i64, now: Option<i64>) -> IdentityFreshness {
    let now = now.unwrap_or_else(now_sec);
    if now < exp {
        IdentityFreshness::Fresh
    } else if now > exp + IDENTITY_FAIL_CLOSED_AFTER_SEC {
        IdentityFreshness::FailClosed
    } else {
        IdentityFreshness::Expired
    }
}

/// Whole days past `exp` (0 when fresh).
pub fn days_past_exp(exp: i64, now: Option<i64>) -> i64 {
    let now = now.unwrap_or_else(now_sec);
    if now < exp {
        0
    } else {
        (now - exp) / DAY
    }
}

/// Errors `identity-fail-closed` when authorisation for this user must
/// stop. `own_sync` (a `sync` from the user's own device) is exempt.
pub fn assert_not_fail_closed(exp: i64, now: Option<i64>, own_sync: bool) -> Result<IdentityFreshness> {
    let now = now.unwrap_or_else(now_sec);
    let f = identity_freshness(exp, Some(now));
    if f == IdentityFreshness::FailClosed && !own_sync {
        return fail(
            "identity-fail-closed",
            format!("identity document expired {} days ago", days_past_exp(exp, Some(now))),
        );
    }
    Ok(f)
}

// ---------------------------------------------------------------------------
// Single writer (§2.5)

/// The scheduled writer: the lowest `did` among the key holders.
pub fn scheduled_writer(keyholders: &[String]) -> Option<String> {
    keyholders.iter().min_by(|a, b| ascii_compare(a, b)).cloned()
}

/// Non-scheduled key holders re-publish only when the head is within 3
/// days of exp.
pub const REPUBLISH_WINDOW_SEC: i64 = 3 * DAY;

/// May `self_id` re-publish now?
pub fn may_republish(self_id: &str, keyholders: &[String], exp: i64, now: Option<i64>) -> bool {
    if !keyholders.iter().any(|k| k == self_id) {
        return false;
    }
    scheduled_writer(keyholders).as_deref() == Some(self_id)
        || exp - now.unwrap_or_else(now_sec) <= REPUBLISH_WINDOW_SEC
}

/// After a fork is this old, any key holder may publish the merge.
pub const MERGE_TAKEOVER_SEC: i64 = 24 * HOUR;

/// May `self_id` publish the merge?
pub fn may_publish_merge(
    self_id: &str,
    keyholders: &[String],
    fork_seen_at: i64,
    now: Option<i64>,
) -> bool {
    if !keyholders.iter().any(|k| k == self_id) {
        return false;
    }
    scheduled_writer(keyholders).as_deref() == Some(self_id)
        || now.unwrap_or_else(now_sec) - fork_seen_at >= MERGE_TAKEOVER_SEC
}

/// The merge fields for two tips (upstream `mergeFields`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeFields {
    pub ver: i64,
    pub prev: String,
    pub merge: String,
    pub devices: Vec<String>,
    pub keyholders: Vec<String>,
    pub relays: Vec<String>,
    pub name: String,
}

pub fn merge_fields(a: &VerifiedIdentityDoc, b: &VerifiedIdentityDoc) -> MergeFields {
    let (prev, other) = merge_prev_tip(a, b);
    MergeFields {
        ver: a.payload.ver.max(b.payload.ver) + 1,
        prev: prev.hash.clone(),
        merge: other.hash.clone(),
        devices: prev
            .payload
            .devices
            .iter()
            .filter(|d| other.payload.devices.contains(d))
            .cloned()
            .collect(),
        keyholders: prev
            .payload
            .keyholders
            .iter()
            .filter(|d| other.payload.keyholders.contains(d))
            .cloned()
            .collect(),
        relays: prev.payload.relays.clone(),
        name: prev.payload.name.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::{create_device_cert, device_keys_v3_from_secrets, verify_device_cert_v3, AllowlistSource};
    use crate::identity::identity_key_from_seed;

    const IAT: i64 = 1_800_000_000;

    fn fixture() -> (IdentityKey, String, String) {
        let ik = identity_key_from_seed(&[1u8; 32]).unwrap();
        let dev = device_keys_v3_from_secrets(&ik.user_id, &[2u8; 32], &[3u8; 32]).unwrap();
        let cert = create_device_cert(
            &ik,
            &dev.signing_public_key,
            &dev.agreement_public_key,
            Some("laptop"),
            Some(IAT),
            Some(90 * DAY),
        )
        .unwrap();
        let doc = create_identity_doc(
            &ik,
            &CreateIdentityDocParams {
                ver: 1,
                prev: None,
                name: "tanner".into(),
                relays: vec!["wss://relay.example/v3".into()],
                devices: vec![dev.did.clone()],
                keyholders: vec![dev.did.clone()],
                by: dev.did.clone(),
                certs: Some(vec![cert.clone()]),
                proofs: None,
                profile: None,
                merge: None,
                rotation: None,
                dinfo: None,
                iat: Some(IAT),
                ttl_sec: Some(30 * DAY),
            },
        )
        .unwrap();
        (ik, cert, doc)
    }

    #[test]
    fn doc_chain_and_rule6() {
        let (ik, cert, doc) = fixture();
        let v = verify_identity_doc(&doc, Some(IAT + 60), None).unwrap();
        assert_eq!(v.payload.iss, ik.user_id);
        // Rule 6 via the document JWS.
        verify_device_cert_v3(&cert, Some(IAT + 60), None, Some(&AllowlistSource::Jws(doc.clone()))).unwrap();
        // Ver 2 chains onto ver 1.
        let dev_did = v.payload.devices[0].clone();
        let doc2 = create_identity_doc(
            &ik,
            &CreateIdentityDocParams {
                ver: 2,
                prev: Some(v.hash.clone()),
                name: "tanner".into(),
                relays: vec!["wss://relay.example/v3".into()],
                devices: vec![dev_did.clone()],
                keyholders: vec![dev_did.clone()],
                by: dev_did,
                certs: None,
                proofs: None,
                profile: None,
                merge: None,
                rotation: None,
                dinfo: None,
                iat: Some(IAT + 100),
                ttl_sec: Some(30 * DAY),
            },
        )
        .unwrap();
        verify_identity_doc_link(Some(&doc), &doc2, None, Some(IAT + 160), None).unwrap();
        // A broken link is chain-broken.
        assert_eq!(
            verify_identity_doc_link(Some(&doc2), &doc2, None, Some(IAT + 160), None).unwrap_err().reason,
            "chain-broken"
        );
        // Freshness: fresh, expired, fail-closed.
        let exp = IAT + 30 * DAY;
        assert_eq!(identity_freshness(exp, Some(exp - 1)), IdentityFreshness::Fresh);
        assert_eq!(identity_freshness(exp, Some(exp + 1)), IdentityFreshness::Expired);
        assert_eq!(
            identity_freshness(exp, Some(exp + IDENTITY_FAIL_CLOSED_AFTER_SEC + 1)),
            IdentityFreshness::FailClosed
        );
    }
}
