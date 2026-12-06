// Copyright 2026 Ix Infrastructure Inc. (upstream) — Rust port, OPERATION IX.
//
// p2p-crypto: the primitive layer of the Peer2Peer protocol, a semantic port
// of upstream `packages/core/src/crypto.ts` and `encoding.ts`
// (tissuethotkaliyuga/Peer2Peer @ cddb24722a94211ff2e091a6a885961cbcd89ffd).
//
// Everything cryptographic is delegated to established crates
// (ed25519-dalek / curve25519-dalek / x25519-dalek / chacha20poly1305 /
// hkdf / hmac / sha2). The only hand-written parts are the strict encodings
// (upstream hand-writes them too) and the strict-verify composition, which
// exists to reproduce noble-curves' `zip215: false` semantics exactly.

pub mod aead;
pub mod ed25519;
pub mod encoding;
pub mod footprint;
pub mod kdf;
pub mod x25519;

use sha2::Digest;

/// The one error type shared by both crates: a stable machine-readable
/// `reason` (the upstream `RejectReason` string) plus a human message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct P2pError {
    pub reason: &'static str,
    pub message: String,
}

impl P2pError {
    pub fn new(reason: &'static str, message: impl Into<String>) -> Self {
        P2pError { reason, message: message.into() }
    }
    pub fn malformed(message: impl Into<String>) -> Self {
        Self::new("malformed", message)
    }
    pub fn small_order_key(message: impl Into<String>) -> Self {
        Self::new("small-order-key", message)
    }
    pub fn decrypt_failed(message: impl Into<String>) -> Self {
        Self::new("decrypt-failed", message)
    }
}

impl std::fmt::Display for P2pError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.reason, self.message)
    }
}

impl std::error::Error for P2pError {}

pub type Result<T> = std::result::Result<T, P2pError>;

/// `fail(reason, message)` — the upstream error constructor, as a helper.
pub fn fail<T>(reason: &'static str, message: impl Into<String>) -> Result<T> {
    Err(P2pError::new(reason, message))
}

/// SHA-256 over the concatenation of `parts`.
pub fn sha256_concat(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = sha2::Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

/// SHA-256 of one byte string (upstream `sha256`).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    sha256_concat(&[data])
}

/// SHA-512 (used by the Ed25519 verification composition).
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut h = sha2::Sha512::new();
    h.update(data);
    h.finalize().into()
}

/// Random bytes from the OS (upstream `randomBytes`). Read from
/// /dev/urandom directly: this keeps the crate free of the libc/getrandom
/// dependency chain (and its build scripts) for a two-line std operation.
pub fn random_bytes(n: usize) -> Vec<u8> {
    use std::io::Read;
    let mut out = vec![0u8; n];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut out))
        .expect("OS randomness unavailable");
    out
}

/// Constant-time byte equality (upstream `bytesEqual`).
pub fn bytes_equal(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut d = 0u8;
    for i in 0..a.len() {
        d |= a[i] ^ b[i];
    }
    d == 0
}

/// UTF-8 encode (upstream `utf8`).
pub fn utf8(s: &str) -> Vec<u8> {
    s.as_bytes().to_vec()
}

/// Strict UTF-8 decode (upstream `fromUtf8`, fatal TextDecoder).
pub fn from_utf8(bytes: &[u8]) -> Result<String> {
    String::from_utf8(bytes.to_vec()).map_err(|_| P2pError::malformed("invalid UTF-8"))
}

/// Concatenate byte strings (upstream `concat`).
pub fn concat(parts: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
    for p in parts {
        out.extend_from_slice(p);
    }
    out
}
