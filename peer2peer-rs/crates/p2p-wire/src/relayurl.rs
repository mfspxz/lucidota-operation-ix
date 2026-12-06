//! Canonical relay URLs (§5.1) — a port of upstream `v3/relayurl.ts`.
//!
//! Upstream delegates parsing to WHATWG URL (IDNA + lowercasing for the
//! special `wss` scheme). This port implements the WHATWG subset that
//! relay URLs can actually exercise — scheme and host case folding,
//! default-port elision, dot-segment removal, trailing-slash stripping —
//! with two documented divergences, both fail-closed (`bad-relay-url`
//! where Node would succeed):
//! - non-ASCII hostnames are refused instead of IDNA/punycode-encoded
//!   (relay addresses are infrastructure names; no vector or document in
//!   the protocol uses one);
//! - the authority must be in `wss://` form (WHATWG also repairs some
//!   missing-slash forms for special schemes).

use p2p_crypto::{fail, Result};

pub const DEFAULT_RELAY_PATH: &str = "/v3";

struct Parsed {
    host: String,
    port: Option<u16>,
    path: String,
}

/// Minimal authority-form URL parse for the special schemes `wss`/`https`:
/// `<scheme>://[userinfo@]host[:port][/path]`. `want_scheme` is enforced.
fn parse_special_url(input: &str, want_scheme: &str) -> Result<Parsed> {
    let (scheme, rest) = input
        .split_once("://")
        .ok_or_else(|| p2p_crypto::P2pError::new("bad-relay-url", format!("not a URL: {input}")))?;
    if scheme.to_ascii_lowercase() != want_scheme {
        return fail("bad-relay-url", format!("URL scheme must be {want_scheme}"));
    }
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    // Userinfo: everything before the last '@'. An empty userinfo (a bare
    // '@') is what WHATWG parses to empty username/password.
    let hostport = match authority.rfind('@') {
        Some(at) => {
            let userinfo = &authority[..at];
            let (user, pass) = match userinfo.split_once(':') {
                Some((u, p)) => (u, Some(p)),
                None => (userinfo, None),
            };
            if !user.is_empty() || pass.map(|p| !p.is_empty()).unwrap_or(false) {
                return fail("bad-relay-url", "URL must have no userinfo");
            }
            &authority[at + 1..]
        }
        None => authority,
    };
    // Host and port: bracketed IPv6, or host[:port].
    let (host_raw, port_raw) = if hostport.starts_with('[') {
        match hostport.find(']') {
            Some(end) => {
                let rest = &hostport[end + 1..];
                if rest.is_empty() {
                    (&hostport[..end + 1], None)
                } else if let Some(p) = rest.strip_prefix(':') {
                    (&hostport[..end + 1], Some(p))
                } else {
                    return fail("bad-relay-url", "bad host/port");
                }
            }
            None => return fail("bad-relay-url", "bad host"),
        }
    } else {
        match hostport.split_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (hostport, None),
        }
    };
    if host_raw.is_empty() {
        return fail("bad-relay-url", "URL needs a host");
    }
    // Host: case-folded; ASCII only in this subset (see module docs).
    if !host_raw.is_ascii() {
        return fail("bad-relay-url", "non-ASCII hostnames are outside this port's URL subset");
    }
    let host = host_raw.to_ascii_lowercase();
    let host_ok = if host.starts_with('[') {
        host.ends_with(']')
            && host[1..host.len() - 1]
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.')
    } else {
        host.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.' | b'_'))
    };
    if !host_ok {
        return fail("bad-relay-url", "bad host");
    }
    let port = match port_raw {
        None => None,
        Some("") => None,
        Some(p) => {
            if !p.bytes().all(|b| b.is_ascii_digit()) {
                return fail("bad-relay-url", "bad port");
            }
            Some(
                p.parse::<u32>()
                    .ok()
                    .filter(|&v| v <= 65535)
                    .ok_or_else(|| p2p_crypto::P2pError::new("bad-relay-url", "bad port"))?
                    as u16,
            )
        }
    };
    Ok(Parsed { host, port, path: remove_dot_segments(path) })
}

/// RFC 3986 §5.2.4 dot-segment removal (WHATWG path normalization for the
/// segments that can appear in a configured relay path).
fn remove_dot_segments(path: &str) -> String {
    if !path.contains('.') {
        return path.to_string();
    }
    let mut out: Vec<&str> = Vec::new();
    let trailing = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
    for seg in path.split('/') {
        match seg {
            "." => {}
            ".." => {
                out.pop();
            }
            s => out.push(s),
        }
    }
    let mut joined = out.join("/");
    if trailing && !joined.ends_with('/') {
        joined.push('/');
    }
    if joined.is_empty() {
        joined = "/".to_string();
    }
    joined
}

/// Canonicalises a relay URL, or errors `bad-relay-url`. Idempotent.
pub fn canonical_relay_url(url: &str) -> Result<String> {
    if url.chars().count() > 2048 {
        return fail("bad-relay-url", "relay URL must be a string");
    }
    if url.contains('?') || url.contains('#') {
        return fail("bad-relay-url", "relay URL must have no query or fragment");
    }
    let u = parse_special_url(url, "wss")?;
    let mut path = u.path.as_str();
    while let Some(stripped) = path.strip_suffix('/') {
        path = stripped;
    }
    if path.is_empty() {
        path = DEFAULT_RELAY_PATH;
    }
    // The port is omitted when it is the scheme default (443).
    Ok(match u.port {
        Some(port) if port != 443 => format!("wss://{}:{}{}", u.host, port, path),
        _ => format!("wss://{}{}", u.host, path),
    })
}

pub fn is_canonical_relay_url(url: &str) -> bool {
    canonical_relay_url(url).map(|c| c == url).unwrap_or(false)
}

/// §2.4: the relay part of a link code is the canonical URL without `wss://`.
pub fn relay_link_part(relay: &str) -> Result<String> {
    Ok(canonical_relay_url(relay)?["wss://".len()..].to_string())
}

/// Inverse of `relay_link_part`.
pub fn relay_from_link_part(part: &str) -> Result<String> {
    if part.is_empty() || part.contains("://") {
        return fail("bad-relay-url", "bad relay part");
    }
    canonical_relay_url(&format!("wss://{part}"))
}

/// The HTTPS base of a relay's document API (§5.6).
pub fn relay_https_base(relay: &str) -> Result<String> {
    Ok(format!("https://{}", &canonical_relay_url(relay)?["wss://".len()..]))
}

/// The profile validator's https check (upstream `isHttpsUrl`): https
/// scheme, a host, no userinfo, at most 512 chars. Same URL subset as
/// above.
pub fn is_https_url(s: &str, max_chars: usize) -> bool {
    if s.chars().count() > max_chars {
        return false;
    }
    parse_special_url(s, "https").is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalisation() {
        assert_eq!(canonical_relay_url("wss://Relay.Example:443/v3/").unwrap(), "wss://relay.example/v3");
        assert_eq!(canonical_relay_url("wss://relay.example").unwrap(), "wss://relay.example/v3");
        assert_eq!(canonical_relay_url("wss://relay.example:8443/x//").unwrap(), "wss://relay.example:8443/x");
        assert!(is_canonical_relay_url("wss://relay.example/v3"));
        assert!(!is_canonical_relay_url("wss://Relay.Example/v3"));
        assert_eq!(canonical_relay_url("https://relay.example/v3").unwrap_err().reason, "bad-relay-url");
        assert_eq!(canonical_relay_url("wss://relay.example/v3?x=1").unwrap_err().reason, "bad-relay-url");
        assert_eq!(canonical_relay_url("wss://user@relay.example/v3").unwrap_err().reason, "bad-relay-url");
        assert_eq!(relay_link_part("wss://relay.example:8443/v3").unwrap(), "relay.example:8443/v3");
        assert_eq!(relay_from_link_part("relay.example:8443/v3").unwrap(), "wss://relay.example:8443/v3");
        assert_eq!(relay_https_base("wss://relay.example/v3").unwrap(), "https://relay.example/v3");
        // Dot segments normalize away, as WHATWG requires.
        assert_eq!(canonical_relay_url("wss://relay.example/a/../v3").unwrap(), "wss://relay.example/v3");
        assert!(is_https_url("https://example.com/avatar.png", 512));
        assert!(!is_https_url("http://example.com/avatar.png", 512));
        assert!(!is_https_url("https://user@example.com/avatar.png", 512));
    }
}
