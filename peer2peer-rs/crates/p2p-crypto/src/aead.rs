//! AEAD: XChaCha20-Poly1305 (the envelope/box sealing, upstream `aeadSeal` /
//! `aeadOpen` over noble's `xchacha20poly1305`) and plain ChaCha20-Poly1305
//! (RFC 8439, 12-byte nonce — the P4 invite seal in upstream `shortcode.ts`,
//! which uses node's `chacha20-poly1305`, NOT the XChaCha variant).
//!
//! Both produce `ciphertext || tag`, as noble and node do.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, XChaCha20Poly1305, XNonce};

use crate::{P2pError, Result};

/// XChaCha20-Poly1305 seal (upstream `aeadSeal`).
pub fn aead_seal(key: &[u8], nonce: &[u8], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new_from_slice(key).expect("aead key must be 32 bytes");
    let nonce: &[u8; 24] = nonce.try_into().expect("xchacha nonce must be 24 bytes");
    cipher
        .encrypt(XNonce::from_slice(nonce), Payload { msg: plaintext, aad })
        .expect("xchacha20poly1305 encryption cannot fail for in-memory inputs")
}

/// XChaCha20-Poly1305 open; authentication failure is `decrypt-failed`
/// (upstream `aeadOpen`).
pub fn aead_open(key: &[u8], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let cipher = XChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| P2pError::decrypt_failed("AEAD authentication failed"))?;
    if nonce.len() != 24 {
        return Err(P2pError::decrypt_failed("AEAD authentication failed"));
    }
    cipher
        .decrypt(XNonce::from_slice(nonce), Payload { msg: ciphertext, aad })
        .map_err(|_| P2pError::decrypt_failed("AEAD authentication failed"))
}

/// Plain ChaCha20-Poly1305 (RFC 8439) seal: the invite-bundle seal.
pub fn chacha_seal(key: &[u8], nonce: &[u8], plaintext: &[u8], aad: &[u8]) -> Vec<u8> {
    let cipher = ChaCha20Poly1305::new_from_slice(key).expect("aead key must be 32 bytes");
    let nonce: &[u8; 12] = nonce.try_into().expect("chacha nonce must be 12 bytes");
    cipher
        .encrypt(chacha20poly1305::Nonce::from_slice(nonce), Payload { msg: plaintext, aad })
        .expect("chacha20poly1305 encryption cannot fail for in-memory inputs")
}

/// Plain ChaCha20-Poly1305 (RFC 8439) open.
pub fn chacha_open(key: &[u8], nonce: &[u8], ciphertext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|_| P2pError::decrypt_failed("AEAD authentication failed"))?;
    if nonce.len() != 12 {
        return Err(P2pError::decrypt_failed("AEAD authentication failed"));
    }
    cipher
        .decrypt(chacha20poly1305::Nonce::from_slice(nonce), Payload { msg: ciphertext, aad })
        .map_err(|_| P2pError::decrypt_failed("AEAD authentication failed"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn xchacha20poly1305_roundtrip_and_tamper() {
        // Byte-exactness of XChaCha20-Poly1305 against upstream is proven by
        // the v3 envelope known-answer vector in p2p-wire's tests; here we
        // pin the roundtrip and the decrypt-failed mapping.
        let key = hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
        let nonce = hex("07000000404142434445464748494a4b0000000000000001");
        let aad = hex("50515253c0c1c2c3c4c5c6c7");
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let ct = aead_seal(&key, &nonce, pt, &aad);
        assert_eq!(ct.len(), pt.len() + 16);
        assert_eq!(aead_open(&key, &nonce, &ct, &aad).unwrap(), pt.to_vec());
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert_eq!(aead_open(&key, &nonce, &bad, &aad).unwrap_err().reason, "decrypt-failed");
        assert_eq!(aead_open(&key, &nonce, &ct, b"wrong aad").unwrap_err().reason, "decrypt-failed");
    }

    #[test]
    fn chacha20poly1305_rfc8439_vector() {
        // RFC 8439 §A.5 test vector.
        let key = hex("808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f");
        let nonce = hex("070000004041424344454647");
        let aad = hex("50515253c0c1c2c3c4c5c6c7");
        let pt = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
        let ct = chacha_seal(&key, &nonce, pt, &aad);
        let want_prefix = hex("d31a8d34648e60db7b86afbc53ef7ec2a4aded51296e08fea9e2b5a736ee62d63dbea45e8ca9671282fafb69da92728b1a71de0a9e060b2905d6a5b67ecd3b3692ddbd7f2d778b315ca3be");
        assert_eq!(&ct[..want_prefix.len()], &want_prefix[..]);
        assert_eq!(chacha_open(&key, &nonce, &ct, &aad).unwrap(), pt.to_vec());
    }
}
