//! ext-ix hashed names (`x:ix.footprint`, SPEC.md §8.6) — a port of
//! upstream `packages/ext-ix/src/hmac.ts`.
//!
//! The key comes from the repository itself (normalized remote + root
//! commit), so only people who have the repository can compute it:
//!   K     = sha256("p2p/ix-footprint/v1|" + remote + "|" + rootCommit)
//!   keyId = "k:" + first 8 hex of sha256(K)
//!   token = "h:" + first 22 chars of base64url(HMAC-SHA256(K, m))
//! with m = "f|" + lower(path), "s|" + lower(path) + "#" + qualifiedKey, or
//! "c|" + regionName. `rootCommit` is the lexicographically smallest of
//! `git rev-list --max-parents=0 HEAD`; without one, hashed names fail
//! closed (nothing is published) — that policy lives with the caller, this
//! module provides the deterministic schedule.

use crate::encoding::b64u_encode;
use crate::kdf::hmac_sha256;
use crate::sha256;

/// A repository's footprint name key (upstream `NameKey`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameKey {
    /// 32 bytes: sha256("p2p/ix-footprint/v1|" + remote + "|" + rootCommit).
    pub key: [u8; 32],
    /// "k:" + the first 8 hex of sha256(key).
    pub key_id: String,
}

/// The repository's key (upstream `deriveNameKey`).
pub fn derive_name_key(remote: &str, root_commit: &str) -> NameKey {
    let key = sha256(format!("p2p/ix-footprint/v1|{remote}|{root_commit}").as_bytes());
    let digest = sha256(&key);
    let key_id = format!("k:{}", hex8(&digest));
    NameKey { key, key_id }
}

fn hex8(bytes: &[u8; 32]) -> String {
    let mut out = String::with_capacity(8);
    for b in &bytes[..4] {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

/// Picks the root commit from `git rev-list --max-parents=0 HEAD` output
/// (upstream `pickRootCommit`): whitespace-split, lowercased, only 40- or
/// 64-hex-char ids, lexicographically smallest.
pub fn pick_root_commit(rev_list_output: &str) -> Option<String> {
    rev_list_output
        .split_whitespace()
        .map(|s| s.trim().to_lowercase())
        .filter(|s| {
            (s.len() == 40 || s.len() == 64) && s.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
        .min()
}

fn token(k: &NameKey, msg: &str) -> String {
    let mac = hmac_sha256(&k.key, msg.as_bytes());
    format!("h:{}", &b64u_encode(&mac)[..22])
}

/// A file: "f|" + lower(relPath). Case-folded, as Ix compares paths.
pub fn hash_file(k: &NameKey, rel_path: &str) -> String {
    token(k, &format!("f|{}", rel_path.to_lowercase()))
}

/// A symbol key `path#qualifiedKey`: "s|" + lower(path) + "#" + qualifiedKey
/// (the qualified key is NOT case-folded).
pub fn hash_symbol(k: &NameKey, key: &str) -> String {
    match key.find('#') {
        Some(i) => token(k, &format!("s|{}#{}", key[..i].to_lowercase(), &key[i + 1..])),
        None => token(k, &format!("s|{}", key.to_lowercase())),
    }
}

/// A region (component) name: "c|" + name.
pub fn hash_region(k: &NameKey, name: &str) -> String {
    token(k, &format!("c|{name}"))
}

/// `HMAC_TOKEN_RE` from upstream: `^h:[A-Za-z0-9_-]{22}$`.
pub fn is_hmac_token(s: &str) -> bool {
    s.len() == 24
        && s.starts_with("h:")
        && s[2..].bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// `KEY_ID_RE` from upstream: `^k:[0-9a-f]{8}$`.
pub fn is_key_id(s: &str) -> bool {
    s.len() == 10 && s.starts_with("k:") && s[2..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_shape() {
        let k = derive_name_key("github.com/acme/api", "abc12340000000000000000000000000000000");
        assert!(is_key_id(&k.key_id), "keyId {}", k.key_id);
        for t in [hash_file(&k, "Src/Main.rs"), hash_symbol(&k, "src/main.rs#fn::run"), hash_region(&k, "auth")] {
            assert!(is_hmac_token(&t), "token {t}");
        }
        // File and symbol paths are case-folded; the qualified key is not.
        assert_eq!(hash_file(&k, "SRC/MAIN.RS"), hash_file(&k, "src/main.rs"));
        assert_ne!(hash_symbol(&k, "a.rs#Fn::Run"), hash_symbol(&k, "a.rs#fn::run"));
        assert_eq!(hash_symbol(&k, "A.RS#Fn::Run"), hash_symbol(&k, "a.rs#Fn::Run"));
        // A different root commit is a different key (footprints incomparable).
        let k2 = derive_name_key("github.com/acme/api", "abc12350000000000000000000000000000000");
        assert_ne!(k.key_id, k2.key_id);
    }

    #[test]
    fn pick_root() {
        let out = "  BBBB1111bbbb1111bbbb1111bbbb1111bbbb1111\nAAAA2222aaaa2222aaaa2222aaaa2222aaaa2222 \nnot-a-hash\n";
        // Uppercase entries lowercase then sort: aaaa... < bbbb...
        assert_eq!(
            pick_root_commit(out).as_deref(),
            Some("aaaa2222aaaa2222aaaa2222aaaa2222aaaa2222")
        );
        assert_eq!(pick_root_commit(""), None);
        assert_eq!(pick_root_commit("deadbeef"), None);
    }
}
