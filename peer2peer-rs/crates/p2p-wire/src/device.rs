//! Device keys and device certificates (§2.3) — a port of upstream
//! `v3/device.ts`. A certificate is valid when all six rules hold:
//!   1. iss == "p2p:" + b32(H(ik));
//!   2. the JWS verifies under ik;
//!   3. did recomputes from spk;
//!   4. spk, kpk and ik pass the small-order checks;
//!   5. it is unexpired (lifetime at most 90 days);
//!   6. did is listed in `devices` of the issuer's current identity
//!      document — the document is an allowlist; while the identity is
//!      forked, the allowlist is the intersection of the branches.
//! Rule 6 needs the document; relays apply it when they hold one (§5.2).

use p2p_crypto::ed25519::{assert_strong_ed25519_public_key, ed25519_public_key};
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::x25519::{assert_strong_x25519_public_key, x25519_public_key};
use p2p_crypto::{fail, random_bytes, Result};
use serde_json::{Map, Value};

use crate::base::{
    bytes_field, check_expiry, check_fields, did_field, did_from_spk, int_field, now_sec,
    opt_str_field, user_id_field, user_id_from_ik, DEFAULT_SKEW_SEC, DEVICE_CERT_MAX_TTL_SEC,
    IK_KID, TYP_DEVICE,
};
use crate::identity::IdentityKey;
use crate::identitydoc::verify_identity_doc_signature;
use crate::jws::{decode_typed, sign_jws, verify_jws, MAX_JWS_BYTES};

/// A v3 device's keys. `did` is derived from `spk`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKeysV3 {
    pub user_id: String,
    pub did: String,
    /// Ed25519 seed (32 bytes).
    pub signing_secret_key: Vec<u8>,
    pub signing_public_key: Vec<u8>,
    /// X25519 secret (32 bytes).
    pub agreement_secret_key: Vec<u8>,
    pub agreement_public_key: Vec<u8>,
}

pub fn generate_device_keys_v3(user_id: &str) -> Result<DeviceKeysV3> {
    device_keys_v3_from_secrets(user_id, &random_bytes(32), &random_bytes(32))
}

pub fn device_keys_v3_from_secrets(
    user_id: &str,
    signing_secret_key: &[u8],
    agreement_secret_key: &[u8],
) -> Result<DeviceKeysV3> {
    let signing_public_key = ed25519_public_key(signing_secret_key);
    Ok(DeviceKeysV3 {
        user_id: user_id.to_string(),
        did: did_from_spk(&signing_public_key)?,
        signing_secret_key: signing_secret_key.to_vec(),
        signing_public_key,
        agreement_secret_key: agreement_secret_key.to_vec(),
        agreement_public_key: x25519_public_key(agreement_secret_key),
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceCertV3Payload {
    pub iss: String,
    /// b64u of the identity public key.
    pub ik: String,
    pub did: String,
    /// b64u of the device signing public key.
    pub spk: String,
    /// b64u of the device agreement public key.
    pub kpk: String,
    pub label: Option<String>,
    pub iat: i64,
    pub exp: i64,
}

impl DeviceCertV3Payload {
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("iss".into(), Value::String(self.iss.clone()));
        m.insert("ik".into(), Value::String(self.ik.clone()));
        m.insert("did".into(), Value::String(self.did.clone()));
        m.insert("spk".into(), Value::String(self.spk.clone()));
        m.insert("kpk".into(), Value::String(self.kpk.clone()));
        if let Some(label) = &self.label {
            m.insert("label".into(), Value::String(label.clone()));
        }
        m.insert("iat".into(), Value::from(self.iat));
        m.insert("exp".into(), Value::from(self.exp));
        Value::Object(m)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDeviceCertV3 {
    pub payload: DeviceCertV3Payload,
    pub jws: String,
    pub ik_public_key: Vec<u8>,
    pub signing_public_key: Vec<u8>,
    pub agreement_public_key: Vec<u8>,
}

/// Signs a certificate for a device with the identity key.
pub fn create_device_cert(
    ik: &IdentityKey,
    signing_public_key: &[u8],
    agreement_public_key: &[u8],
    label: Option<&str>,
    iat: Option<i64>,
    ttl_sec: Option<i64>,
) -> Result<String> {
    let iat = iat.unwrap_or_else(now_sec);
    let ttl = ttl_sec.unwrap_or(DEVICE_CERT_MAX_TTL_SEC);
    if ttl <= 0 || ttl > DEVICE_CERT_MAX_TTL_SEC {
        return fail("malformed", "certificate ttl must be in (0, 90d]");
    }
    assert_strong_ed25519_public_key(signing_public_key)?;
    assert_strong_x25519_public_key(agreement_public_key)?;
    let payload = DeviceCertV3Payload {
        iss: ik.user_id.clone(),
        ik: b64u_encode(&ik.public_key),
        did: did_from_spk(signing_public_key)?,
        spk: b64u_encode(signing_public_key),
        kpk: b64u_encode(agreement_public_key),
        label: label.map(str::to_string),
        iat,
        exp: iat + ttl,
    };
    Ok(sign_jws(TYP_DEVICE, IK_KID, &payload.to_value(), &ik.secret_key))
}

/// What rule 6 checks against: the issuer's current document, either as a
/// compact JWS (its signature and `iss`/`ik` are checked, its `exp` is not)
/// or as an already-verified view whose `devices` is the effective
/// allowlist (the intersection of the branches while forked).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AllowlistSource {
    Jws(String),
    View { iss: String, devices: Vec<String>, ik: Option<String> },
}

fn parse_cert_payload(p: &Map<String, Value>) -> Result<DeviceCertV3Payload> {
    check_fields(p, &["iss", "ik", "did", "spk", "kpk", "label", "iat", "exp"], "device certificate")?;
    Ok(DeviceCertV3Payload {
        iss: user_id_field(p, "iss")?,
        ik: bytes_field(p, "ik", 32)?,
        did: did_field(p, "did")?,
        spk: bytes_field(p, "spk", 32)?,
        kpk: bytes_field(p, "kpk", 32)?,
        label: opt_str_field(p, "label")?,
        iat: int_field(p, "iat", 0)?,
        exp: int_field(p, "exp", 0)?,
    })
}

/// Rule 6 against a document or an effective allowlist.
pub fn check_device_listed(
    cert: &DeviceCertV3Payload,
    source: &AllowlistSource,
) -> Result<()> {
    let (iss, ik, devices): (String, Option<String>, Vec<String>) = match source {
        AllowlistSource::Jws(jws) => {
            let doc = verify_identity_doc_signature(jws)?;
            (doc.payload.iss.clone(), Some(doc.payload.ik.clone()), doc.payload.devices.clone())
        }
        AllowlistSource::View { iss, devices, ik } => (iss.clone(), ik.clone(), devices.clone()),
    };
    if iss != cert.iss {
        return fail("issuer-mismatch", format!("identity document is for {iss}, certificate for {}", cert.iss));
    }
    if let Some(doc_ik) = &ik {
        if *doc_ik != cert.ik {
            return fail("issuer-mismatch", "identity document and certificate name different keys");
        }
    }
    if !devices.contains(&cert.did) {
        return fail("device-not-listed", format!("{} is not in {}'s identity document", cert.did, cert.iss));
    }
    Ok(())
}

/// §2.3 rules 1–5, and rule 6 when `identity_doc` is supplied.
pub fn verify_device_cert_v3(
    jws: &str,
    now: Option<i64>,
    skew: Option<i64>,
    identity_doc: Option<&AllowlistSource>,
) -> Result<VerifiedDeviceCertV3> {
    let now = now.unwrap_or_else(now_sec);
    let skew = skew.unwrap_or(DEFAULT_SKEW_SEC);
    let d = decode_typed(jws, TYP_DEVICE, MAX_JWS_BYTES)?;
    if d.kid() != IK_KID {
        return fail("kid-mismatch", format!("kid {} != {IK_KID}", d.kid()));
    }
    let p = parse_cert_payload(&d.payload)?;
    let ik_public_key = b64u_decode(&p.ik, Some(32))?;
    let signing_public_key = b64u_decode(&p.spk, Some(32))?;
    let agreement_public_key = b64u_decode(&p.kpk, Some(32))?;
    // Rule 4 before the signature: a small-order key can make a forged
    // signature verify.
    assert_strong_ed25519_public_key(&ik_public_key)?;
    assert_strong_ed25519_public_key(&signing_public_key)?;
    assert_strong_x25519_public_key(&agreement_public_key)?;
    // Rule 1.
    if user_id_from_ik(&ik_public_key)? != p.iss {
        return fail("issuer-mismatch", "iss is not the fingerprint of ik");
    }
    // Rule 2.
    verify_jws(jws, TYP_DEVICE, Some(IK_KID), &ik_public_key, None, MAX_JWS_BYTES)?;
    // Rule 3 (H4).
    if did_from_spk(&signing_public_key)? != p.did {
        return fail("did-mismatch", format!("did {} does not derive from spk", p.did));
    }
    // Rule 5.
    check_expiry(p.iat, p.exp, DEVICE_CERT_MAX_TTL_SEC, now, skew)?;
    // Rule 6.
    if let Some(source) = identity_doc {
        check_device_listed(&p, source)?;
    }
    Ok(VerifiedDeviceCertV3 { payload: p, jws: jws.to_string(), ik_public_key, signing_public_key, agreement_public_key })
}

/// True when the certificate is within `within_sec` of expiry.
pub fn cert_expires_within(cert: &DeviceCertV3Payload, within_sec: i64, now: Option<i64>) -> bool {
    cert.exp - now.unwrap_or_else(now_sec) <= within_sec
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::identity_key_from_seed;

    #[test]
    fn cert_roundtrip_and_rules() {
        let ik = identity_key_from_seed(&[1u8; 32]).unwrap();
        let dev = device_keys_v3_from_secrets(&ik.user_id, &[2u8; 32], &[3u8; 32]).unwrap();
        let cert = create_device_cert(
            &ik,
            &dev.signing_public_key,
            &dev.agreement_public_key,
            Some("laptop"),
            Some(1_800_000_000),
            Some(90 * 86_400),
        )
        .unwrap();
        let v = verify_device_cert_v3(&cert, Some(1_800_000_060), None, None).unwrap();
        assert_eq!(v.payload.did, dev.did);
        // Expired.
        assert_eq!(
            verify_device_cert_v3(&cert, Some(1_800_000_000 + 91 * 86_400), None, None).unwrap_err().reason,
            "expired"
        );
        // Rule 6: not listed.
        let view = AllowlistSource::View { iss: ik.user_id.clone(), devices: vec![], ik: None };
        assert_eq!(
            verify_device_cert_v3(&cert, Some(1_800_000_060), None, Some(&view)).unwrap_err().reason,
            "device-not-listed"
        );
    }
}
