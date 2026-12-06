//! Identity keys and addresses (§2.1), the BIP-39 backup (§2.7) and
//! identity rotation statements (§2.8) — a port of upstream
//! `v3/identity.ts`.

use p2p_crypto::ed25519::{assert_strong_ed25519_public_key, ed25519_public_key};
use p2p_crypto::encoding::b64u_encode;
use p2p_crypto::{fail, random_bytes, Result};
use serde_json::{json, Value};

use crate::base::{
    bytes_field, check_fields, check_issued, int_field, is_user_id, now_sec, user_id_field,
    user_id_from_ik, DEFAULT_SKEW_SEC, IK_KID, TYP_ROTATE,
};
use crate::jws::{decode_typed, sign_jws, verify_jws, MAX_JWS_BYTES};

/// One user's identity key `ik`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityKey {
    pub user_id: String,
    /// Ed25519 seed (32 bytes): what the backup phrase encodes.
    pub secret_key: Vec<u8>,
    pub public_key: Vec<u8>,
}

/// §2.1: a fresh identity key, generated on the user's first device.
pub fn generate_identity_key() -> Result<IdentityKey> {
    identity_key_from_seed(&random_bytes(32))
}

pub fn identity_key_from_seed(seed: &[u8]) -> Result<IdentityKey> {
    if seed.len() != 32 {
        return fail("malformed", "identity seed must be 32 bytes");
    }
    let public_key = ed25519_public_key(seed);
    assert_strong_ed25519_public_key(&public_key)?;
    Ok(IdentityKey { user_id: user_id_from_ik(&public_key)?, secret_key: seed.to_vec(), public_key })
}

/// The b32 fingerprint of a userId (everything after `p2p:`).
pub fn fingerprint_of(user_id: &str) -> Result<String> {
    if !is_user_id(user_id) {
        return fail("malformed", format!("{user_id} is not a v3 userId"));
    }
    Ok(user_id[4..].to_string())
}

/// §2.1: the first 16 b32 characters of the fingerprint, grouped by four.
pub fn display_fingerprint(user_id: &str) -> Result<String> {
    let fp = fingerprint_of(user_id)?;
    let fp = &fp[..16];
    Ok(format!("{}-{}-{}-{}", &fp[..4], &fp[4..8], &fp[8..12], &fp[12..16]))
}

/// §2.1: `name` matches `[a-z0-9._-]{1,32}`. Self-chosen, not unique.
pub fn is_valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 32
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn assert_valid_name(name: &str) -> Result<()> {
    if !is_valid_name(name) {
        return fail("malformed", "name must match [a-z0-9._-]{1,32}");
    }
    Ok(())
}

/// §2.1 display address `<name>@<fp>`.
pub fn display_address(user_id: &str, name: &str, petname: Option<&str>) -> Result<String> {
    let shown = match petname {
        Some(p) if !p.trim().is_empty() => p.trim().to_string(),
        _ => {
            if is_valid_name(name) {
                name.to_string()
            } else {
                "?".to_string()
            }
        }
    };
    Ok(format!("{}@{}", shown, display_fingerprint(user_id)?))
}

// ---------------------------------------------------------------------------
// §2.7 Backup: a 24-word BIP-39 mnemonic of the 32-byte ik seed.

/// Encodes the 32-byte identity seed as a 24-word BIP-39 (English) mnemonic.
pub fn backup_phrase_from_seed(seed: &[u8]) -> Result<String> {
    if seed.len() != 32 {
        return fail("malformed", "identity seed must be 32 bytes");
    }
    let m = bip39::Mnemonic::from_entropy_in(bip39::Language::English, seed)
        .map_err(|_| p2p_crypto::P2pError::malformed("cannot encode seed as BIP-39"))?;
    Ok(m.to_string())
}

/// Decodes a 24-word backup phrase back to the seed. Whitespace and case
/// are normalised; the BIP-39 checksum must match.
pub fn seed_from_backup_phrase(phrase: &str) -> Result<Vec<u8>> {
    let words: Vec<&str> = phrase.trim().to_lowercase().split_whitespace().collect();
    if words.len() != 24 {
        return fail("malformed", format!("a backup phrase has 24 words, got {}", words.len()));
    }
    let normal = words.join(" ");
    let m = bip39::Mnemonic::parse_in_normalized(bip39::Language::English, &normal)
        .map_err(|_| p2p_crypto::P2pError::malformed("backup phrase checksum or word list mismatch"))?;
    let seed = m.to_entropy().to_vec();
    if seed.len() != 32 {
        return fail("malformed", "backup phrase does not encode 32 bytes");
    }
    Ok(seed)
}

pub fn identity_key_from_backup_phrase(phrase: &str) -> Result<IdentityKey> {
    identity_key_from_seed(&seed_from_backup_phrase(phrase)?)
}

// ---------------------------------------------------------------------------
// §2.8 Identity rotation: `{old, new}`, each a `p2p-rotate+jws` over
// `{from, to, ik, iat}`, one signed by the old ik and one by the new ik.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RotationStatement {
    pub old: String,
    pub new: String,
}

impl RotationStatement {
    pub fn to_value(&self) -> Value {
        json!({ "old": self.old, "new": self.new })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRotation {
    pub from: String,
    pub to: String,
    pub iat: i64,
    pub old_ik: Vec<u8>,
    pub new_ik: Vec<u8>,
    pub statement: RotationStatement,
}

pub fn create_rotation(old_key: &IdentityKey, new_key: &IdentityKey, iat: Option<i64>) -> Result<RotationStatement> {
    let iat = iat.unwrap_or_else(now_sec);
    if old_key.user_id == new_key.user_id {
        return fail("malformed", "a rotation needs a different identity key");
    }
    let half = |ik_b64: &str| json!({ "from": old_key.user_id, "to": new_key.user_id, "ik": ik_b64, "iat": iat });
    Ok(RotationStatement {
        old: sign_jws(TYP_ROTATE, IK_KID, &half(&b64u_encode(&old_key.public_key)), &old_key.secret_key),
        new: sign_jws(TYP_ROTATE, IK_KID, &half(&b64u_encode(&new_key.public_key)), &new_key.secret_key),
    })
}

struct RotationHalf {
    from: String,
    to: String,
    iat: i64,
    ik_bytes: Vec<u8>,
}

fn rotation_half(jws: &str, expect_signer: &str) -> Result<RotationHalf> {
    let d = decode_typed(jws, TYP_ROTATE, MAX_JWS_BYTES)?;
    let p = &d.payload;
    check_fields(p, &["from", "to", "ik", "iat"], "rotation")?;
    let from = user_id_field(p, "from")?;
    let to = user_id_field(p, "to")?;
    let ik = bytes_field(p, "ik", 32)?;
    let iat = int_field(p, "iat", 0)?;
    let ik_bytes = p2p_crypto::encoding::b64u_decode(&ik, Some(32))?;
    assert_strong_ed25519_public_key(&ik_bytes)?;
    let expect = if expect_signer == "from" { &from } else { &to };
    if user_id_from_ik(&ik_bytes)? != *expect {
        return fail("issuer-mismatch", format!("rotation half is not signed by {expect_signer}"));
    }
    verify_jws(jws, TYP_ROTATE, Some(IK_KID), &ik_bytes, None, MAX_JWS_BYTES)?;
    Ok(RotationHalf { from, to, iat, ik_bytes })
}

/// Structural check of a `{old, new}` rotation statement (no signature work).
pub fn parse_rotation_statement(v: &Value) -> Result<RotationStatement> {
    let o = v
        .as_object()
        .ok_or_else(|| p2p_crypto::P2pError::malformed("rotation must be {old, new}"))?;
    check_fields(o, &["old", "new"], "rotation")?;
    let old = o.get("old").and_then(Value::as_str);
    let new = o.get("new").and_then(Value::as_str);
    match (old, new) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => {
            Ok(RotationStatement { old: a.to_string(), new: b.to_string() })
        }
        _ => fail("malformed", "rotation must be {old, new}"),
    }
}

/// Both halves verified, without a time check (upstream
/// `verifyRotationSignatures`).
pub fn verify_rotation_signatures(statement: &RotationStatement) -> Result<VerifiedRotation> {
    let o = rotation_half(&statement.old, "from")?;
    let n = rotation_half(&statement.new, "to")?;
    if o.from != n.from || o.to != n.to || o.iat != n.iat {
        return fail("rotation-invalid", "the halves sign different statements");
    }
    if o.from == o.to {
        return fail("rotation-invalid", "rotation to the same identity");
    }
    Ok(VerifiedRotation {
        from: o.from,
        to: o.to,
        iat: o.iat,
        old_ik: o.ik_bytes,
        new_ik: n.ik_bytes,
        statement: statement.clone(),
    })
}

/// `verifyRotationSignatures` plus "not issued in the future".
pub fn verify_rotation(
    statement: &RotationStatement,
    now: Option<i64>,
    skew: Option<i64>,
) -> Result<VerifiedRotation> {
    let r = verify_rotation_signatures(statement)?;
    check_issued(r.iat, now.unwrap_or_else(now_sec), skew.unwrap_or(DEFAULT_SKEW_SEC))?;
    Ok(r)
}

/// A stable key for one statement, for de-duplication.
pub fn rotation_key(statement: &RotationStatement) -> String {
    format!("{}~{}", statement.old, statement.new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_roundtrip() {
        let a = identity_key_from_seed(&[1u8; 32]).unwrap();
        let b = identity_key_from_seed(&[9u8; 32]).unwrap();
        let st = create_rotation(&a, &b, Some(1_800_000_000)).unwrap();
        let v = verify_rotation(&st, Some(1_800_000_060), None).unwrap();
        assert_eq!(v.from, a.user_id);
        assert_eq!(v.to, b.user_id);
        // A half signed by the wrong side is refused.
        let swapped = RotationStatement { old: st.new.clone(), new: st.old.clone() };
        assert!(verify_rotation_signatures(&swapped).is_err());
    }

    #[test]
    fn bip39_roundtrip() {
        let seed = [1u8; 32];
        let phrase = backup_phrase_from_seed(&seed).unwrap();
        assert_eq!(phrase.split(' ').count(), 24);
        assert_eq!(seed_from_backup_phrase(&phrase).unwrap(), seed.to_vec());
        assert!(seed_from_backup_phrase("zoo zoo zoo").is_err());
    }
}
