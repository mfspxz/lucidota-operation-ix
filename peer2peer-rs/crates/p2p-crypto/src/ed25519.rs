//! Ed25519 with upstream's STRICT verification semantics.
//!
//! Upstream `ed25519Verify` (crypto.ts) is noble-curves `verify` with
//! `zip215: false`, plus one extra rule applied first: the signature's `R`
//! must be torsion-free. The upstream comment states noble's `zip215:false`
//! check is the *cofactored* equation `[8][S]B = [8]R + [8][k]A` and would
//! accept `R = rB + T` for a small-order `T`, while a cofactorless verifier
//! (OpenSSL) rejects it; with `R` torsion-free the two equations agree, so
//! every verifier gives the same answer for the same bytes.
//!
//! This port reproduces that composition exactly with curve25519-dalek:
//! canonical (re-encode-equal) decoding of `A` and `R`, `R` torsion-free,
//! `S` a canonical scalar in `[0, L)`, and the cofactored equation. Signing
//! and key derivation are RFC 8032 via ed25519-dalek.

use curve25519_dalek::edwards::{CompressedEdwardsY, EdwardsPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::IsIdentity;
use ed25519_dalek::SigningKey;

use crate::{sha512, P2pError, Result};

pub const ED25519_KEY_LEN: usize = 32;
pub const ED25519_SIG_LEN: usize = 64;

/// Ed25519 public key from a 32-byte secret (seed), per RFC 8032.
pub fn ed25519_public_key(secret_key: &[u8]) -> Vec<u8> {
    let seed: [u8; 32] = secret_key.try_into().expect("ed25519 secret must be 32 bytes");
    SigningKey::from_bytes(&seed).verifying_key().to_bytes().to_vec()
}

/// RFC 8032 deterministic signature (upstream `ed25519Sign`).
pub fn ed25519_sign(message: &[u8], secret_key: &[u8]) -> Vec<u8> {
    use ed25519_dalek::Signer;
    let seed: [u8; 32] = secret_key.try_into().expect("ed25519 secret must be 32 bytes");
    SigningKey::from_bytes(&seed).sign(message).to_bytes().to_vec()
}

/// Decode a compressed Edwards point, rejecting non-canonical encodings
/// (the encoding must re-encode to itself), as noble's `fromBytes(_, false)`.
fn decode_canonical(bytes: &[u8; 32]) -> Option<EdwardsPoint> {
    let point = CompressedEdwardsY(*bytes).decompress()?;
    if point.compress().to_bytes() != *bytes {
        return None;
    }
    Some(point)
}

/// Strict RFC 8032 verification (not ZIP-215); never fails with an error,
/// returns `false` (upstream `ed25519Verify`).
pub fn ed25519_verify(signature: &[u8], message: &[u8], public_key: &[u8]) -> bool {
    if signature.len() != ED25519_SIG_LEN || public_key.len() != ED25519_KEY_LEN {
        return false;
    }
    let a_bytes: &[u8; 32] = public_key.try_into().unwrap();
    let r_bytes: &[u8; 32] = signature[..32].try_into().unwrap();
    let (Some(a), Some(r)) = (decode_canonical(a_bytes), decode_canonical(r_bytes)) else {
        return false;
    };
    // The one extra rule on every path: R must be torsion-free.
    if !r.is_torsion_free() {
        return false;
    }
    let s_bytes: &[u8; 32] = signature[32..].try_into().unwrap();
    let s_ct = Scalar::from_canonical_bytes(s_bytes);
    if bool::from(s_ct.is_none()) {
        return false;
    }
    let s = s_ct.unwrap();
    // k = SHA-512(R || A || M) mod L, over the encodings as received.
    let mut h_input = Vec::with_capacity(64 + message.len());
    h_input.extend_from_slice(r_bytes);
    h_input.extend_from_slice(a_bytes);
    h_input.extend_from_slice(message);
    let k = Scalar::from_bytes_mod_order_wide(&sha512(&h_input));
    // Cofactored equation, as noble's zip215:false: [8][S]B == [8](R + [k]A).
    let lhs = EdwardsPoint::mul_base(&s).mul_by_cofactor();
    let rhs = (r + a * k).mul_by_cofactor();
    lhs == rhs
}

/// Rejects Ed25519 public keys that don't decode canonically to a curve
/// point, are of small order (e.g. the identity), or carry a torsion
/// component (upstream `assertStrongEd25519PublicKey`).
pub fn assert_strong_ed25519_public_key(public_key: &[u8]) -> Result<()> {
    let ok = public_key.len() == ED25519_KEY_LEN && {
        let bytes: &[u8; 32] = public_key.try_into().unwrap();
        match decode_canonical(bytes) {
            Some(p) => !p.is_small_order() && !p.is_identity() && p.is_torsion_free(),
            None => false,
        }
    };
    if !ok {
        return Err(P2pError::small_order_key("Ed25519 public key is non-canonical or of small order"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoding::b64u_decode;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc8032_test_vector_1() {
        // RFC 8032 §7.1, TEST 1 (empty message).
        let seed = hex("9d61b19deffebc3a6429fb4d72b103e82cbe4422c35fa1a5a58043d9e00a59");
        let pk = hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a");
        let sig = hex(concat!(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
            "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        ));
        assert_eq!(ed25519_public_key(&seed), pk);
        assert_eq!(ed25519_sign(&[], &seed), sig);
        assert!(ed25519_verify(&sig, &[], &pk));
        assert!(!ed25519_verify(&sig, b"x", &pk));
    }

    #[test]
    fn small_order_keys_rejected() {
        // The identity point (the go-vectors `smallOrder` key) and u=0-style traps.
        let identity = b64u_decode("AQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", None).unwrap();
        assert!(assert_strong_ed25519_public_key(&identity).is_err());
        assert!(assert_strong_ed25519_public_key(&[0u8; 32]).is_err());
        // A real key passes.
        let seed = [7u8; 32];
        assert!(assert_strong_ed25519_public_key(&ed25519_public_key(&seed)).is_ok());
    }

    #[test]
    fn torsioned_r_rejected() {
        // Craft a signature whose R carries a torsion component but which
        // satisfies the cofactored equation (solve S against the torsioned
        // R): noble zip215:false alone would accept it; the R torsion rule
        // must reject it. Mirrors upstream crypto.test.ts.
        use curve25519_dalek::scalar::Scalar;
        let seed = [3u8; 32];
        let pk = ed25519_public_key(&seed);
        let msg = b"hello";
        // The signer's scalar: SHA-512(seed)[..32], clamped, as in RFC 8032.
        let h = crate::sha512(&seed);
        let mut a_bytes = [0u8; 32];
        a_bytes.copy_from_slice(&h[..32]);
        a_bytes[0] &= 248;
        a_bytes[31] &= 63;
        a_bytes[31] |= 64;
        let a = Scalar::from_bytes_mod_order(a_bytes);
        // The order-2 point (0, -1): compressed y = p - 1.
        let t_enc = hex("ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
        let t = CompressedEdwardsY(t_enc.try_into().unwrap()).decompress().unwrap();
        assert!(!t.is_torsion_free());
        let r_scalar = Scalar::from_bytes_mod_order([9u8; 32]);
        let r_point = EdwardsPoint::mul_base(&r_scalar) + t;
        let r_enc = r_point.compress().to_bytes();
        let mut h_input = Vec::new();
        h_input.extend_from_slice(&r_enc);
        h_input.extend_from_slice(&pk);
        h_input.extend_from_slice(msg);
        let k = Scalar::from_bytes_mod_order_wide(&crate::sha512(&h_input));
        let s = r_scalar + k * a;
        let mut sig = Vec::new();
        sig.extend_from_slice(&r_enc);
        sig.extend_from_slice(&s.to_bytes());
        // Sanity: the cofactored equation really does hold for this forgery.
        let lhs = EdwardsPoint::mul_base(&s).mul_by_cofactor();
        let a_point = CompressedEdwardsY(pk.clone().try_into().unwrap()).decompress().unwrap();
        let rhs = (r_point + a_point * k).mul_by_cofactor();
        assert_eq!(lhs, rhs, "forgery must satisfy the cofactored equation");
        assert!(!ed25519_verify(&sig, msg, &pk), "torsioned R must be rejected");
    }
}
