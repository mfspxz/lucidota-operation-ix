//! Device linking (§2.4) — a port of upstream `v3/link.ts`. Pure
//! functions only; the relay I/O (pre-auth link mailboxes, §5.7) is the
//! caller's.
//!
//!  1. The linked, key-holding device makes a 16-byte link secret `s` and
//!     shows `p2p-link:<b32(s)>@<relay host[:port][/path]>`. The link
//!     mailbox id is lid = b32(H("p2p/v3/link-id|" || s))[:26].
//!  2. The new device puts {did, spk, kpk, x, label, mac} into slot `req`,
//!     with mac = HMAC-SHA256(HKDF(s, info "p2p/v3/link-mac"),
//!     lp(did) || lp(spk) || lp(kpk) || lp(x) || lp(label)), and shows its
//!     compare code b32(H("p2p/v3/link-cmp|" || s || "|" || did))[:8].
//!  3. The linked device verifies mac, shows the same compare code, aborts
//!     if more than one valid request arrived, and seals {cert, doc, ik?}
//!     to `x` with the envelope sealing, info "p2p/v3/link".

use p2p_crypto::ed25519::assert_strong_ed25519_public_key;
use p2p_crypto::encoding::{b32_decode, b32_encode, b64u_decode, b64u_encode};
use p2p_crypto::kdf::{hkdf_sha256, hmac_sha256};
use p2p_crypto::x25519::assert_strong_x25519_public_key;
use p2p_crypto::{bytes_equal, concat, fail, random_bytes, sha256, P2pError, Result};
use serde_json::{json, Map, Value};

use crate::base::{did_from_spk, is_did, user_id_from_ik};
use crate::device::{verify_device_cert_v3, AllowlistSource, VerifiedDeviceCertV3};
use crate::envelope::{open_box, seal_box, OpenBoxParams, SealBoxParams, SealedBox};
use crate::identity::{identity_key_from_seed, IdentityKey};
use crate::identitydoc::{verify_identity_doc, VerifiedIdentityDoc};
use crate::jws::MAX_JWS_BYTES;
use crate::relayurl::{relay_from_link_part, relay_link_part};
use crate::sanitize::{sanitize_peer_text, CAP_LABEL};

pub const LINK_SECRET_LEN: usize = 16;
/// §2.4: a link secret expires after 10 minutes and works once.
pub const LINK_TTL_SEC: i64 = 10 * 60;
pub const LINK_LABEL_MAX: usize = 64;

pub const LINK_ID_PREFIX: &str = "p2p/v3/link-id|";
pub const LINK_MAC_INFO: &str = "p2p/v3/link-mac";
pub const LINK_CMP_PREFIX: &str = "p2p/v3/link-cmp|";
pub const LINK_SEAL_INFO: &str = "p2p/v3/link";
pub const LINK_KEY_INFO: &str = "p2p/v3/link-key";

pub fn new_link_secret() -> Vec<u8> {
    random_bytes(LINK_SECRET_LEN)
}

fn check_secret(s: &[u8]) -> Result<()> {
    if s.len() != LINK_SECRET_LEN {
        return fail("malformed", "link secret must be 16 bytes");
    }
    Ok(())
}

/// `p2p-link:<b32(s)>@<canonical relay URL without wss://>`.
pub fn encode_link_code(s: &[u8], relay: &str) -> Result<String> {
    check_secret(s)?;
    Ok(format!("p2p-link:{}@{}", b32_encode(s), relay_link_part(relay)?))
}

pub fn parse_link_code(code: &str) -> Result<(Vec<u8>, String)> {
    let trimmed = code.trim();
    let rest = trimmed
        .strip_prefix("p2p-link:")
        .ok_or_else(|| P2pError::malformed("not a p2p-link code"))?;
    let (b32, relay_part) = rest
        .split_once('@')
        .ok_or_else(|| P2pError::malformed("not a p2p-link code"))?;
    if b32.len() != 26 || !b32.bytes().all(|b| b.is_ascii_lowercase() || (b'2'..=b'7').contains(&b)) {
        return fail("malformed", "not a p2p-link code");
    }
    Ok((b32_decode(b32, Some(LINK_SECRET_LEN))?, relay_from_link_part(relay_part)?))
}

/// lid = b32(H("p2p/v3/link-id|" || s))[:26].
pub fn link_id(s: &[u8]) -> Result<String> {
    check_secret(s)?;
    Ok(b32_encode(&sha256(&concat(&[LINK_ID_PREFIX.as_bytes(), s])))[..26].to_string())
}

/// HKDF-SHA256(ikm = s, salt = empty, info = "p2p/v3/link-mac", 32).
pub fn link_mac_key(s: &[u8]) -> Result<Vec<u8>> {
    check_secret(s)?;
    Ok(hkdf_sha256(s, &[], LINK_MAC_INFO.as_bytes(), 32))
}

fn link_seal_key(s: &[u8]) -> Vec<u8> {
    hkdf_sha256(s, &[], LINK_KEY_INFO.as_bytes(), 32)
}

/// lp(v): the 4-byte big-endian length of UTF-8(v), then those bytes.
pub fn lp(v: &str) -> Vec<u8> {
    let b = v.as_bytes();
    let mut out = Vec::with_capacity(4 + b.len());
    out.extend_from_slice(&(b.len() as u32).to_be_bytes());
    out.extend_from_slice(b);
    out
}

/// b32(H("p2p/v3/link-cmp|" || s || "|" || did))[:8]: shown on both devices.
pub fn link_compare_code(s: &[u8], did: &str) -> Result<String> {
    check_secret(s)?;
    let digest = sha256(&concat(&[LINK_CMP_PREFIX.as_bytes(), s, format!("|{did}").as_bytes()]));
    Ok(b32_encode(&digest)[..8].to_string())
}

pub fn link_expired(created_at: i64, now: i64) -> bool {
    now - created_at >= LINK_TTL_SEC
}

/// The `req` frame: every value a string (keys b64u), so lp() is well defined.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkRequest {
    pub did: String,
    pub spk: String,
    pub kpk: String,
    pub x: String,
    pub label: String,
    pub mac: String,
}

impl LinkRequest {
    pub fn to_value(&self) -> Value {
        json!({
            "did": self.did, "spk": self.spk, "kpk": self.kpk,
            "x": self.x, "label": self.label, "mac": self.mac
        })
    }
}

pub fn link_request_mac(s: &[u8], r: &LinkRequest) -> Result<Vec<u8>> {
    let msg = concat(&[
        &lp(&r.did),
        &lp(&r.spk),
        &lp(&r.kpk),
        &lp(&r.x),
        &lp(&r.label),
    ]);
    Ok(hmac_sha256(&link_mac_key(s)?, &msg).to_vec())
}

/// New device: builds the request for its device keys and an ephemeral
/// X25519 key `x`.
pub fn create_link_request(
    s: &[u8],
    signing_public_key: &[u8],
    agreement_public_key: &[u8],
    x_public_key: &[u8],
    label: &str,
) -> Result<LinkRequest> {
    if label.chars().count() > LINK_LABEL_MAX {
        return fail("malformed", format!("label is longer than {LINK_LABEL_MAX}"));
    }
    let mut r = LinkRequest {
        did: did_from_spk(signing_public_key)?,
        spk: b64u_encode(signing_public_key),
        kpk: b64u_encode(agreement_public_key),
        x: b64u_encode(x_public_key),
        label: label.to_string(),
        mac: String::new(),
    };
    r.mac = b64u_encode(&link_request_mac(s, &r)?);
    Ok(r)
}

#[derive(Debug, Clone, PartialEq)]
pub struct VerifiedLinkRequest {
    pub request: LinkRequest,
    pub signing_public_key: Vec<u8>,
    pub agreement_public_key: Vec<u8>,
    pub x_public_key: Vec<u8>,
    /// The label, sanitized for display (§4.3).
    pub display_label: String,
    pub compare_code: String,
}

/// Linked device: checks the MAC (constant time), did == H(spk), and the keys.
pub fn verify_link_request(s: &[u8], req: &Value) -> Result<VerifiedLinkRequest> {
    let o = req
        .as_object()
        .ok_or_else(|| P2pError::malformed("link request must be an object"))?;
    let get = |k: &str| -> Result<String> {
        match o.get(k) {
            Some(Value::String(v)) => Ok(v.clone()),
            _ => fail("malformed", format!("link request {k} must be a string")),
        }
    };
    let lr = LinkRequest {
        did: get("did")?,
        spk: get("spk")?,
        kpk: get("kpk")?,
        x: get("x")?,
        label: get("label")?,
        mac: get("mac")?,
    };
    if o.len() != 6 {
        return fail("malformed", "link request has unknown fields");
    }
    let mac = b64u_decode(&lr.mac, Some(32))?;
    if !bytes_equal(&mac, &link_request_mac(s, &lr)?) {
        return fail("link-mac-invalid", "link request MAC does not verify");
    }
    if !is_did(&lr.did) {
        return fail("malformed", "link request did");
    }
    let signing_public_key = b64u_decode(&lr.spk, Some(32))?;
    let agreement_public_key = b64u_decode(&lr.kpk, Some(32))?;
    let x_public_key = b64u_decode(&lr.x, Some(32))?;
    assert_strong_ed25519_public_key(&signing_public_key)?;
    assert_strong_x25519_public_key(&agreement_public_key)?;
    assert_strong_x25519_public_key(&x_public_key)?;
    if did_from_spk(&signing_public_key)? != lr.did {
        return fail("did-mismatch", "link request did does not derive from spk");
    }
    if lr.label.chars().count() > LINK_LABEL_MAX {
        return fail("malformed", "link request label too long");
    }
    Ok(VerifiedLinkRequest {
        display_label: sanitize_peer_text(&lr.label, CAP_LABEL),
        compare_code: link_compare_code(s, &lr.did)?,
        request: lr,
        signing_public_key,
        agreement_public_key,
        x_public_key,
    })
}

/// Linked device: the one request to proceed with, from everything in the
/// `req` slot. Entries that fail the MAC are ignored; more than one
/// distinct valid request aborts the link (§2.4).
pub fn select_link_request(s: &[u8], entries: &[Value]) -> Result<Option<VerifiedLinkRequest>> {
    let mut valid: Vec<VerifiedLinkRequest> = Vec::new();
    for e in entries {
        let parsed = if let Some(text) = e.as_str() {
            match serde_json::from_str::<Value>(text) {
                Ok(v) => v,
                Err(_) => continue,
            }
        } else {
            e.clone()
        };
        if let Ok(v) = verify_link_request(s, &parsed) {
            if !valid.iter().any(|x| x.request.mac == v.request.mac) {
                valid.push(v);
            }
        }
    }
    if valid.len() > 1 {
        return fail("link-multiple-requests", "more than one valid link request: aborting the link");
    }
    Ok(valid.into_iter().next())
}

/// What the linked device sends back, sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkBundle {
    pub cert: String,
    pub doc: String,
    /// b64u of the 32-byte ik seed: only when the user made the new device
    /// key-holding.
    pub ik: Option<String>,
}

impl LinkBundle {
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("cert".into(), Value::String(self.cert.clone()));
        m.insert("doc".into(), Value::String(self.doc.clone()));
        if let Some(ik) = &self.ik {
            m.insert("ik".into(), Value::String(ik.clone()));
        }
        Value::Object(m)
    }
}

/// The `resp` frame. `fkpk` is the linked device's X25519 key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkResponseFrame {
    pub fkpk: String,
    pub n: String,
    pub epk: String,
    pub ct: String,
}

fn link_aad(s: &[u8], did: &str) -> Result<Vec<u8>> {
    Ok(format!("{LINK_SEAL_INFO}|{}|{did}", link_id(s)?).into_bytes())
}

/// Linked device: seals the bundle to the request's `x`.
pub fn seal_link_response(
    s: &[u8],
    req: &VerifiedLinkRequest,
    bundle: &LinkBundle,
    sender_agreement_secret_key: &[u8],
    sender_agreement_public_key: &[u8],
) -> Result<LinkResponseFrame> {
    let pt = serde_json::to_string(&bundle.to_value()).unwrap();
    let bx: SealedBox = seal_box(&SealBoxParams {
        plaintext: pt.as_bytes(),
        recipient_kpk: &req.x_public_key,
        sender_agreement_secret_key: Some(sender_agreement_secret_key),
        extra_ikm: Some(&link_seal_key(s)),
        info: LINK_SEAL_INFO.as_bytes(),
        aad: &link_aad(s, &req.request.did)?,
    })?;
    let frame = LinkResponseFrame {
        fkpk: b64u_encode(sender_agreement_public_key),
        n: b64u_encode(&bx.n),
        epk: b64u_encode(&bx.epk),
        ct: b64u_encode(&bx.ct),
    };
    if serde_json::to_string(&json!({
        "fkpk": frame.fkpk, "n": frame.n, "epk": frame.epk, "ct": frame.ct
    }))
    .unwrap()
    .len()
        > MAX_JWS_BYTES
    {
        return fail("malformed", "link response is larger than a 16 KiB slot entry");
    }
    Ok(frame)
}

#[derive(Debug)]
pub struct OpenedLink {
    pub cert: VerifiedDeviceCertV3,
    pub doc: VerifiedIdentityDoc,
    /// Present when the new device was made key-holding.
    pub ik: Option<IdentityKey>,
}

/// New device: opens the `resp` frame and checks that the bundle is for it.
pub fn open_link_response(
    s: &[u8],
    signing_public_key: &[u8],
    agreement_public_key: &[u8],
    x_secret_key: &[u8],
    frame: &LinkResponseFrame,
    now: Option<i64>,
) -> Result<OpenedLink> {
    let did = did_from_spk(signing_public_key)?;
    let bx = SealedBox {
        n: b64u_decode(&frame.n, Some(p2p_crypto::x25519::XCHACHA_NONCE_LEN))?,
        epk: b64u_decode(&frame.epk, Some(32))?,
        ct: b64u_decode(&frame.ct, None)?,
    };
    let pt = open_box(
        &bx,
        &OpenBoxParams {
            recipient_agreement_secret_key: x_secret_key,
            sender_kpk: Some(&b64u_decode(&frame.fkpk, Some(32))?),
            extra_ikm: Some(&link_seal_key(s)),
            info: LINK_SEAL_INFO.as_bytes(),
            aad: &link_aad(s, &did)?,
        },
    )?;
    let bundle_value: Value = serde_json::from_slice(&pt)
        .map_err(|_| P2pError::malformed("link bundle is not JSON"))?;
    let bundle_o = bundle_value
        .as_object()
        .ok_or_else(|| P2pError::malformed("link bundle needs cert and doc"))?;
    let cert_s = bundle_o.get("cert").and_then(Value::as_str);
    let doc_s = bundle_o.get("doc").and_then(Value::as_str);
    let (Some(cert_s), Some(doc_s)) = (cert_s, doc_s) else {
        return fail("malformed", "link bundle needs cert and doc");
    };
    let doc = verify_identity_doc(doc_s, now, None)?;
    let cert = verify_device_cert_v3(
        cert_s,
        now,
        None,
        Some(&AllowlistSource::View {
            iss: doc.payload.iss.clone(),
            devices: doc.payload.devices.clone(),
            ik: Some(doc.payload.ik.clone()),
        }),
    )?;
    if cert.payload.did != did {
        return fail("did-mismatch", "the bundled certificate is for another device");
    }
    if !bytes_equal(&cert.signing_public_key, signing_public_key)
        || !bytes_equal(&cert.agreement_public_key, agreement_public_key)
    {
        return fail("cert-mismatch", "the bundled certificate names other keys");
    }
    let mut ik = None;
    if let Some(ik_v) = bundle_o.get("ik") {
        let ik_s = ik_v
            .as_str()
            .ok_or_else(|| P2pError::malformed("bundle ik"))?;
        let key = identity_key_from_seed(&b64u_decode(ik_s, Some(32))?)?;
        if key.user_id != doc.payload.iss || user_id_from_ik(&cert.ik_public_key)? != key.user_id {
            return fail("issuer-mismatch", "bundled ik is not the document's");
        }
        if !doc.payload.keyholders.contains(&did) {
            return fail("malformed", "a key-holding device must be in keyholders");
        }
        ik = Some(key);
    }
    Ok(OpenedLink { cert, doc, ik })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::DAY;
    use crate::device::{create_device_cert, device_keys_v3_from_secrets};
    use crate::identity::identity_key_from_seed;
    use crate::identitydoc::{create_identity_doc, CreateIdentityDocParams};

    #[test]
    fn link_roundtrip() {
        let s = [4u8; 16];
        let ik = identity_key_from_seed(&[1u8; 32]).unwrap();
        let old_dev = device_keys_v3_from_secrets(&ik.user_id, &[2u8; 32], &[3u8; 32]).unwrap();
        let new_dev = device_keys_v3_from_secrets(&ik.user_id, &[5u8; 32], &[6u8; 32]).unwrap();
        let x_secret = [8u8; 32];
        let x_public = p2p_crypto::x25519::x25519_public_key(&x_secret);
        let req = create_link_request(
            &s,
            &new_dev.signing_public_key,
            &new_dev.agreement_public_key,
            &x_public,
            "laptop",
        )
        .unwrap();
        let v = verify_link_request(&s, &req.to_value()).unwrap();
        assert_eq!(v.request.did, new_dev.did);
        assert_eq!(v.compare_code, link_compare_code(&s, &new_dev.did).unwrap());
        // Cert + doc for the new device, then seal/open the response.
        let cert = create_device_cert(
            &ik,
            &new_dev.signing_public_key,
            &new_dev.agreement_public_key,
            Some("laptop"),
            Some(1_800_000_000),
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
                devices: vec![old_dev.did.clone(), new_dev.did.clone()],
                keyholders: vec![old_dev.did.clone()],
                by: old_dev.did.clone(),
                certs: None,
                proofs: None,
                profile: None,
                merge: None,
                rotation: None,
                dinfo: None,
                iat: Some(1_800_000_000),
                ttl_sec: Some(30 * DAY),
            },
        )
        .unwrap();
        let frame = seal_link_response(
            &s,
            &v,
            &LinkBundle { cert, doc, ik: None },
            &old_dev.agreement_secret_key,
            &old_dev.agreement_public_key,
        )
        .unwrap();
        let opened = open_link_response(
            &s,
            &new_dev.signing_public_key,
            &new_dev.agreement_public_key,
            &x_secret,
            &frame,
            Some(1_800_000_060),
        )
        .unwrap();
        assert_eq!(opened.cert.payload.did, new_dev.did);
    }
}
