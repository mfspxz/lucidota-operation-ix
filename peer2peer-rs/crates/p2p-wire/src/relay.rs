//! Relay-facing helpers (§5) — a port of upstream `v3/relay.ts`: relay
//! authentication, hello checks, outer-envelope verification and proof of
//! work. A relay sees only outer envelope fields, capability tokens,
//! identity documents and connection metadata; nothing here opens an
//! envelope. (Capability verification, upstream `caps.ts`, is the cap
//! codec's own module and is outside this crate's phase-2 scope.)

use p2p_crypto::ed25519::{ed25519_sign, ed25519_verify};
use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::{concat, fail, sha256, P2pError, Result};

use crate::device::{verify_device_cert_v3, AllowlistSource, VerifiedDeviceCertV3};
use crate::envelope::{decode_envelope_v3, verify_envelope_v3_signature, EnvelopeV3Payload};
use crate::identitydoc::IdentityDocPayload;
use crate::relayurl::canonical_relay_url;

pub const RELAY_AUTH_PREFIX: &str = "p2p/v3/relay-auth|";
/// §5.2: frames are at most 96 KiB.
pub const MAX_RELAY_FRAME_BYTES: usize = 96 * 1024;
/// §5.2: `hello.pow` is 0..24 bits.
pub const MAX_POW_BITS: u32 = 24;

/// The bytes a device signs to authenticate:
/// UTF-8("p2p/v3/relay-auth|" + hello.relay + "|" + nonce).
pub fn relay_auth_message(relay: &str, nonce: &str) -> Vec<u8> {
    format!("{RELAY_AUTH_PREFIX}{relay}|{nonce}").into_bytes()
}

/// Client: `sig` for the `auth` frame, over the relay URL from `hello`.
pub fn sign_relay_auth(relay: &str, nonce: &str, signing_secret_key: &[u8]) -> String {
    b64u_encode(&ed25519_sign(&relay_auth_message(relay, nonce), signing_secret_key))
}

/// Client (review H5): `hello.relay` must equal the canonical form of the
/// URL actually dialled; otherwise close the connection.
pub fn check_hello_relay(hello_relay: &str, dialled_url: &str) -> Result<String> {
    let dialled = canonical_relay_url(dialled_url)?;
    if hello_relay != dialled {
        return fail("relay-mismatch", format!("hello.relay {hello_relay} != dialled {dialled}"));
    }
    Ok(dialled)
}

pub struct RelayAuthParams<'a> {
    /// The device certificate from the `auth` frame.
    pub cert: &'a str,
    /// b64u Ed25519 signature from the `auth` frame.
    pub sig: &'a str,
    /// The relay's own canonical URL, as it sent in `hello`.
    pub relay: &'a str,
    /// The nonce the relay sent in `hello`.
    pub nonce: &'a str,
    pub now: Option<i64>,
    pub skew: Option<i64>,
    /// The issuer's identity document, when the relay holds one (rule 6).
    pub identity_doc: Option<&'a AllowlistSource>,
}

/// Relay (§5.2 step 3): the certificate is valid under §2.3 rules 1–5 (and
/// 6 with a document), and `sig` verifies under its `spk` over this relay's
/// URL and nonce.
pub fn verify_relay_auth(p: &RelayAuthParams) -> Result<VerifiedDeviceCertV3> {
    let cert = verify_device_cert_v3(p.cert, p.now, p.skew, p.identity_doc)?;
    let sig = b64u_decode(p.sig, Some(64))
        .map_err(|_| P2pError::new("bad-signature", "auth sig is not a 64-byte b64u signature"))?;
    let msg = relay_auth_message(&canonical_relay_url(p.relay)?, p.nonce);
    if !ed25519_verify(&sig, &msg, &cert.signing_public_key) {
        return fail("bad-signature", "auth signature does not verify for this relay and nonce");
    }
    Ok(cert)
}

/// §5.4 step 1 (structure): parses, ≤ 64 KiB, typ, payload shape,
/// kid == fdid. No signature check.
pub fn parse_outer_envelope(jws: &str) -> Result<(EnvelopeV3Payload, Vec<u8>)> {
    let (_, p) = decode_envelope_v3(jws)?;
    Ok((p, jws.as_bytes().to_vec()))
}

/// §5.4 step 2 without opening: `fcert` verifies (rules 1–5, 6 with a
/// document), `fcert.iss == from`, `fcert.did == fdid == kid`, and the
/// envelope signature verifies under `fcert.spk`.
pub fn verify_outer_envelope(
    jws: &str,
    now: Option<i64>,
    skew: Option<i64>,
    identity_doc: Option<&AllowlistSource>,
) -> Result<(EnvelopeV3Payload, VerifiedDeviceCertV3)> {
    let (p, _) = parse_outer_envelope(jws)?;
    let cert = verify_device_cert_v3(&p.fcert, now, skew, identity_doc)?;
    if cert.payload.iss != p.from {
        return fail(
            "cert-mismatch",
            format!("fcert is for {}, envelope from {}", cert.payload.iss, p.from),
        );
    }
    if cert.payload.did != p.fdid {
        return fail(
            "kid-mismatch",
            format!("fcert is for {}, envelope from {}", cert.payload.did, p.fdid),
        );
    }
    verify_envelope_v3_signature(jws, &cert.signing_public_key)?;
    Ok((p, cert))
}

/// Number of leading zero bits of `h`.
pub fn leading_zero_bits(h: &[u8]) -> u32 {
    let mut n = 0u32;
    for &b in h {
        if b == 0 {
            n += 8;
            continue;
        }
        return n + b.leading_zeros();
    }
    n
}

/// §5.4: the pow condition is H(env_bytes || pow) having at least `bits`
/// leading zero bits. `pow_nonce` is the frame's b64u `pow`.
pub fn pow_ok(env_bytes: &[u8], pow_nonce_b64u: &str, bits: u32) -> bool {
    if bits > 256 {
        return false;
    }
    if bits == 0 {
        return true;
    }
    let Ok(nonce) = b64u_decode(pow_nonce_b64u, None) else {
        return false;
    };
    pow_ok_bytes(env_bytes, &nonce, bits)
}

/// `powOk` with the nonce already decoded.
pub fn pow_ok_bytes(env_bytes: &[u8], nonce: &[u8], bits: u32) -> bool {
    if bits > 256 {
        return false;
    }
    if bits == 0 {
        return true;
    }
    if nonce.is_empty() || nonce.len() > 64 {
        return false;
    }
    leading_zero_bits(&sha256(&concat(&[env_bytes, nonce]))) >= bits
}

/// Client: finds a `pow` nonce (b64u) for `bits` by counting.
pub fn solve_pow(env_bytes: &[u8], bits: u32, max_tries: u64) -> Result<String> {
    let max_tries = if max_tries == 0 { 1u64 << 28 } else { max_tries };
    let mut nonce = [0u8; 8];
    for i in 0..max_tries {
        nonce.copy_from_slice(&i.to_be_bytes());
        if leading_zero_bits(&sha256(&concat(&[env_bytes, &nonce]))) >= bits {
            return Ok(b64u_encode(&nonce));
        }
    }
    fail("rate-limited", format!("no pow solution for {bits} bits within {max_tries} tries"))
}

/// §5.6 scope: a relay serves only documents whose `relays` include its
/// canonical URL.
pub fn doc_lists_relay(doc: &IdentityDocPayload, relay_url: &str) -> Result<bool> {
    Ok(doc.relays.contains(&canonical_relay_url(relay_url)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pow_roundtrip() {
        let env = b"some envelope bytes";
        assert!(pow_ok(env, "AAAA", 0));
        let nonce = solve_pow(env, 8, 1 << 20).unwrap();
        assert!(pow_ok(env, &nonce, 8));
        assert_eq!(leading_zero_bits(&[0, 0, 0x0f]), 20);
        assert_eq!(leading_zero_bits(&[0x80]), 0);
        assert_eq!(leading_zero_bits(&[]), 0);
    }

    #[test]
    fn hello_relay_check() {
        assert_eq!(
            check_hello_relay("wss://relay.example/v3", "wss://Relay.Example:443/v3/").unwrap(),
            "wss://relay.example/v3"
        );
        assert_eq!(
            check_hello_relay("wss://other.example/v3", "wss://relay.example/v3").unwrap_err().reason,
            "relay-mismatch"
        );
    }
}
