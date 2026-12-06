//! Strict base64url / base32 encodings — a line-for-line port of upstream
//! `encoding.ts`. Decoding rejects padding, characters outside the alphabet
//! and non-canonical trailing bits, so one byte string has exactly one
//! textual form.

use crate::{P2pError, Result};

const B64U_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn b64u_index(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a' + 26) as u32),
        b'0'..=b'9' => Some((c - b'0' + 52) as u32),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

/// Base64url without padding (upstream `b64uEncode`).
pub fn b64u_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 4).div_ceil(3));
    let mut i = 0;
    while i + 2 < bytes.len() {
        let v = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8) | bytes[i + 2] as u32;
        out.push(B64U_ALPHABET[(v >> 18) as usize] as char);
        out.push(B64U_ALPHABET[((v >> 12) & 63) as usize] as char);
        out.push(B64U_ALPHABET[((v >> 6) & 63) as usize] as char);
        out.push(B64U_ALPHABET[(v & 63) as usize] as char);
        i += 3;
    }
    match bytes.len() - i {
        1 => {
            let v = (bytes[i] as u32) << 16;
            out.push(B64U_ALPHABET[(v >> 18) as usize] as char);
            out.push(B64U_ALPHABET[((v >> 12) & 63) as usize] as char);
        }
        2 => {
            let v = ((bytes[i] as u32) << 16) | ((bytes[i + 1] as u32) << 8);
            out.push(B64U_ALPHABET[(v >> 18) as usize] as char);
            out.push(B64U_ALPHABET[((v >> 12) & 63) as usize] as char);
            out.push(B64U_ALPHABET[((v >> 6) & 63) as usize] as char);
        }
        _ => {}
    }
    out
}

/// Strict base64url decode (upstream `b64uDecode`).
pub fn b64u_decode(s: &str, expected_length: Option<usize>) -> Result<Vec<u8>> {
    let bytes = s.as_bytes();
    if bytes.len() % 4 == 1 || bytes.iter().any(|&c| b64u_index(c).is_none()) {
        return Err(P2pError::malformed("invalid base64url"));
    }
    let mut out = vec![0u8; (bytes.len() * 3) / 4];
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut o = 0usize;
    for &c in bytes {
        acc = (acc << 6) | b64u_index(c).unwrap();
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out[o] = (acc >> bits) as u8;
            o += 1;
        }
        acc &= (1 << bits) - 1;
    }
    if acc != 0 {
        return Err(P2pError::malformed("non-canonical base64url"));
    }
    if let Some(want) = expected_length {
        if out.len() != want {
            return Err(P2pError::malformed(format!("expected {want} bytes, got {}", out.len())));
        }
    }
    Ok(out)
}

const B32_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

fn b32_index(c: u8) -> Option<u32> {
    match c {
        b'a'..=b'z' => Some((c - b'a') as u32),
        b'2'..=b'7' => Some((c - b'2' + 26) as u32),
        _ => None,
    }
}

/// RFC 4648 base32, lowercase, without padding (upstream `b32Encode`).
pub fn b32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    for &b in bytes {
        acc = (acc << 8) | b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(B32_ALPHABET[((acc >> bits) & 31) as usize] as char);
        }
        acc &= (1 << bits) - 1;
    }
    if bits > 0 {
        out.push(B32_ALPHABET[((acc << (5 - bits)) & 31) as usize] as char);
    }
    out
}

/// Strict inverse of `b32_encode` (upstream `b32Decode`).
pub fn b32_decode(s: &str, expected_length: Option<usize>) -> Result<Vec<u8>> {
    let bytes = s.as_bytes();
    if [1usize, 3, 6].contains(&(bytes.len() % 8)) || bytes.iter().any(|&c| b32_index(c).is_none()) {
        return Err(P2pError::malformed("invalid base32"));
    }
    let mut out = vec![0u8; (bytes.len() * 5) / 8];
    let mut acc: u32 = 0;
    let mut bits: u32 = 0;
    let mut o = 0usize;
    for &c in bytes {
        acc = (acc << 5) | b32_index(c).unwrap();
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[o] = (acc >> bits) as u8;
            o += 1;
        }
        acc &= (1 << bits) - 1;
    }
    if acc != 0 {
        return Err(P2pError::malformed("non-canonical base32"));
    }
    if let Some(want) = expected_length {
        if out.len() != want {
            return Err(P2pError::malformed(format!("expected {want} bytes, got {}", out.len())));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_base32_vectors() {
        // RFC 4648 §10 vectors, lowercased and unpadded per the v3 profile.
        let cases: &[(&[u8], &str)] = &[
            (b"", ""),
            (b"f", "my"),
            (b"fo", "mzxq"),
            (b"foo", "mzxw6"),
            (b"foob", "mzxw6yq"),
            (b"fooba", "mzxw6ytb"),
            (b"foobar", "mzxw6ytboj"),
        ];
        for (raw, enc) in cases {
            assert_eq!(&b32_encode(raw), enc);
            assert_eq!(&b32_decode(enc, None).unwrap(), raw);
        }
    }

    #[test]
    fn b64u_roundtrip_and_strictness() {
        assert_eq!(b64u_encode(&[0xfb, 0xff, 0xfe]), "-__-");
        assert_eq!(b64u_decode("-__-", None).unwrap(), vec![0xfb, 0xff, 0xfe]);
        // Padding is not in the alphabet.
        assert!(b64u_decode("Zg==", None).is_err());
        // Length % 4 == 1 is malformed.
        assert!(b64u_decode("Z", None).is_err());
        // Non-canonical trailing bits: "Zh" encodes 0x66 with a stray bit.
        assert!(b64u_decode("Zh", None).is_err());
        assert_eq!(b64u_decode("Zg", None).unwrap(), vec![0x66]);
        // Expected length enforced.
        assert!(b64u_decode("Zg", Some(2)).is_err());
        assert!(b64u_decode("Zg", Some(1)).is_ok());
        // b32: uppercase rejected, bad lengths rejected, stray bits rejected.
        assert!(b32_decode("MY", None).is_err());
        assert!(b32_decode("m", None).is_err());
        assert!(b32_decode("mz", None).is_err());
    }
}
