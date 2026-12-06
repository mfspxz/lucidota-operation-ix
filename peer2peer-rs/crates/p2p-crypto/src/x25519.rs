//! X25519 with low-order rejection, matching upstream `crypto.ts` (noble
//! `x25519.getSharedSecret`, which throws when the shared secret is all
//! zero — exactly when the peer's point has order dividing the cofactor 8).

use crate::{P2pError, Result};

pub const X25519_KEY_LEN: usize = 32;
pub const XCHACHA_NONCE_LEN: usize = 24;

const BASEPOINT: [u8; 32] = {
    let mut b = [0u8; 32];
    b[0] = 9;
    b
};

/// X25519 public key from a 32-byte secret (upstream `x25519PublicKey`).
pub fn x25519_public_key(secret_key: &[u8]) -> Vec<u8> {
    let sk: [u8; 32] = secret_key.try_into().expect("x25519 secret must be 32 bytes");
    x25519_dalek::x25519(sk, BASEPOINT).to_vec()
}

/// X25519(k, u). Rejects low-order points (all-zero shared secret) with
/// `decrypt-failed`, as upstream's `x25519` wrapper does.
pub fn x25519(secret_key: &[u8], public_key: &[u8]) -> Result<Vec<u8>> {
    if secret_key.len() != X25519_KEY_LEN || public_key.len() != X25519_KEY_LEN {
        return Err(P2pError::decrypt_failed("invalid X25519 public key"));
    }
    let sk: [u8; 32] = secret_key.try_into().unwrap();
    let pk: [u8; 32] = public_key.try_into().unwrap();
    let shared = x25519_dalek::x25519(sk, pk);
    if shared.iter().all(|&b| b == 0) {
        return Err(P2pError::decrypt_failed("invalid X25519 public key"));
    }
    Ok(shared.to_vec())
}

const PROBE_SCALAR: [u8; 32] = [1u8; 32];

/// Rejects low-order X25519 public keys: a clamped scalar is a multiple of
/// the cofactor 8, so X25519(k, u) is all-zero exactly when u has order
/// dividing 8 (upstream `assertStrongX25519PublicKey`).
pub fn assert_strong_x25519_public_key(public_key: &[u8]) -> Result<()> {
    let ok = public_key.len() == X25519_KEY_LEN && {
        let pk: [u8; 32] = public_key.try_into().unwrap();
        let shared = x25519_dalek::x25519(PROBE_SCALAR, pk);
        !shared.iter().all(|&b| b == 0)
    };
    if !ok {
        return Err(P2pError::small_order_key("X25519 public key is of low order"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn rfc7748_vector() {
        // RFC 7748 §5.2 test vector.
        let sk = hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let pk = hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        assert_eq!(x25519_public_key(&sk), pk);
        let sk2 = hex("5dab087ebb8a4a2ea4f2d52e76541a02e3d8b15f72cd5e85b47b2c0fb6b4c2");
        let pk2 = hex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let shared = hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e1617");
        assert_eq!(x25519(&sk, &pk2).unwrap(), shared);
        assert_eq!(x25519(&sk2, &pk).unwrap(), shared);
    }

    #[test]
    fn low_order_points_rejected() {
        // u = 0 and u = 1 are the classic low-order encodings.
        assert!(assert_strong_x25519_public_key(&[0u8; 32]).is_err());
        let mut one = [0u8; 32];
        one[0] = 1;
        assert!(assert_strong_x25519_public_key(&one).is_err());
        // DH against a low-order point fails as decrypt-failed.
        assert_eq!(x25519(&[7u8; 32], &[0u8; 32]).unwrap_err().reason, "decrypt-failed");
        // An honest key passes.
        assert!(assert_strong_x25519_public_key(&x25519_public_key(&[7u8; 32])).is_ok());
    }
}
