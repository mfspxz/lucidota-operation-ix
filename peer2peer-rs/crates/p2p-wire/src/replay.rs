//! Envelope replay protection — a port of upstream `replay.ts`:
//! - a timestamp window (ts up to 10 min in the future; up to 24h + 10 min
//!   in the past for v2, 7d + 10 min for v3);
//! - a persisted sliding anti-replay window per (fdid, own, sid): the
//!   highest accepted seq H plus a bitmap of the last 512 seqs;
//! - an LRU of the last 10k nonces per sender device.
//!
//! `check_replay` / `record_replay` are pure; the store applies them as
//! one atomic check-and-record once the sender's signature has verified.
//! `merge_replay` is commutative and idempotent.

use std::collections::HashMap;

use p2p_crypto::encoding::{b64u_decode, b64u_encode};
use p2p_crypto::P2pError;

/// How far in the future an envelope's ts may be (clock skew).
pub const REPLAY_FUTURE_SKEW_MS: i64 = 10 * 60 * 1000;
/// v2: how old an envelope's ts may be.
pub const REPLAY_MAX_AGE_MS: i64 = 24 * 60 * 60 * 1000 + REPLAY_FUTURE_SKEW_MS;
/// v3 (§4.4): the relays' 7-day store plus skew.
pub const REPLAY_MAX_AGE_MS_V3: i64 = 7 * 24 * 60 * 60 * 1000 + REPLAY_FUTURE_SKEW_MS;
pub const NONCE_LRU_SIZE: usize = 10_000;
/// Anti-replay window size in seqs (a multiple of 8).
pub const REPLAY_WINDOW: i64 = 512;
const WINDOW_BYTES: usize = (REPLAY_WINDOW / 8) as usize;

/// Sliding window for one session: `h` is the highest accepted seq and
/// `bits` is b64u of a 512-bit map in which bit i stands for seq h - i.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeqWindow {
    pub h: i64,
    pub bits: String,
}

/// Replay state for one sender device (fdid).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayRecord {
    /// Accepted nonces, oldest first, at most NONCE_LRU_SIZE.
    pub nonces: Vec<String>,
    /// Anti-replay windows, keyed by session_key(own, sid).
    pub windows: HashMap<String, SeqWindow>,
}

/// A session is identified by (owner, sid): upstream `sessionKey` is
/// `JSON.stringify([own, sid])`.
pub fn session_key(own: &str, sid: &str) -> String {
    serde_json::to_string(&[own, sid]).unwrap()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayFields {
    pub own: String,
    pub sid: String,
    pub seq: i64,
    pub ts: i64,
    pub n: String,
}

fn get_bit(bits: &[u8], i: usize) -> bool {
    bits[i >> 3] & (1 << (i & 7)) != 0
}

fn set_bit(bits: &mut [u8], i: usize) {
    bits[i >> 3] |= 1 << (i & 7);
}

/// Bit i moves to i + shift; bits shifted past the window drop off.
fn shifted(bits: &[u8], shift: i64) -> Vec<u8> {
    let mut out = vec![0u8; WINDOW_BYTES];
    if shift >= REPLAY_WINDOW {
        return out;
    }
    let shift = shift as usize;
    for i in 0..(REPLAY_WINDOW as usize - shift) {
        if get_bit(bits, i) {
            set_bit(&mut out, i + shift);
        }
    }
    out
}

fn decode_bits(w: &SeqWindow) -> Vec<u8> {
    b64u_decode(&w.bits, Some(WINDOW_BYTES)).unwrap_or_else(|_| vec![0u8; WINDOW_BYTES])
}

/// The window's verdict for `seq`, without the timestamp or nonce checks.
pub fn check_seq(seq: i64, w: Option<&SeqWindow>) -> Option<P2pError> {
    let w = w?;
    if seq > w.h {
        return None;
    }
    let i = w.h - seq;
    if i >= REPLAY_WINDOW {
        return Some(P2pError::new(
            "seq-too-old",
            format!("seq {seq} is at or below {} - {REPLAY_WINDOW}", w.h),
        ));
    }
    if get_bit(&decode_bits(w), i as usize) {
        return Some(P2pError::new("replayed-seq", format!("seq {seq} already accepted")));
    }
    None
}

/// The window after accepting `seq` (which `check_seq` must have allowed).
pub fn advance_window(seq: i64, w: Option<&SeqWindow>) -> SeqWindow {
    match w {
        None => {
            let mut bits = vec![0u8; WINDOW_BYTES];
            set_bit(&mut bits, 0);
            SeqWindow { h: seq, bits: b64u_encode(&bits) }
        }
        Some(w) if seq > w.h => {
            let mut bits = shifted(&decode_bits(w), seq - w.h);
            set_bit(&mut bits, 0);
            SeqWindow { h: seq, bits: b64u_encode(&bits) }
        }
        Some(w) => {
            let mut bits = decode_bits(w);
            set_bit(&mut bits, (w.h - seq) as usize);
            SeqWindow { h: w.h, bits: b64u_encode(&bits) }
        }
    }
}

/// OR of two windows after aligning both to the larger h.
pub fn merge_windows(a: Option<&SeqWindow>, b: Option<&SeqWindow>) -> Option<SeqWindow> {
    match (a, b) {
        (None, b) => b.cloned(),
        (a, None) => a.cloned(),
        (Some(a), Some(b)) => {
            let h = a.h.max(b.h);
            let mut x = shifted(&decode_bits(a), h - a.h);
            let y = shifted(&decode_bits(b), h - b.h);
            for i in 0..WINDOW_BYTES {
                x[i] |= y[i];
            }
            Some(SeqWindow { h, bits: b64u_encode(&x) })
        }
    }
}

/// The replay verdict for an envelope, or None to accept. `max_age_ms` is
/// the oldest acceptable ts: `REPLAY_MAX_AGE_MS` (v2) or
/// `REPLAY_MAX_AGE_MS_V3`.
pub fn check_replay(
    p: &ReplayFields,
    rec: Option<&ReplayRecord>,
    now_ms: i64,
    max_age_ms: i64,
) -> Option<P2pError> {
    if p.ts > now_ms + REPLAY_FUTURE_SKEW_MS {
        return Some(P2pError::new(
            "stale-timestamp",
            format!("ts {} is more than 10 min ahead of {now_ms}", p.ts),
        ));
    }
    if p.ts < now_ms - max_age_ms {
        return Some(P2pError::new(
            "stale-timestamp",
            format!("ts {} is older than {max_age_ms} ms before {now_ms}", p.ts),
        ));
    }
    if let Some(rec) = rec {
        if let Some(v) = check_seq(p.seq, rec.windows.get(&session_key(&p.own, &p.sid))) {
            return Some(v);
        }
        if rec.nonces.contains(&p.n) {
            return Some(P2pError::new("replayed-nonce", format!("nonce {} already seen", p.n)));
        }
    }
    None
}

/// The state after accepting `p`.
pub fn record_replay(p: &ReplayFields, rec: Option<&ReplayRecord>) -> ReplayRecord {
    let k = session_key(&p.own, &p.sid);
    let mut windows = HashMap::new();
    windows.insert(k.clone(), advance_window(p.seq, rec.and_then(|r| r.windows.get(&k))));
    merge_replay(rec, &ReplayRecord { nonces: vec![p.n.clone()], windows })
}

/// Union of nonces (oldest first, capped) and the OR-merge of every window.
pub fn merge_replay(a: Option<&ReplayRecord>, b: &ReplayRecord) -> ReplayRecord {
    let mut nonces: Vec<String> = a.map(|r| r.nonces.clone()).unwrap_or_default();
    let mut seen: std::collections::HashSet<String> = nonces.iter().cloned().collect();
    for n in &b.nonces {
        if seen.insert(n.clone()) {
            nonces.push(n.clone());
        }
    }
    if nonces.len() > NONCE_LRU_SIZE {
        nonces.drain(..nonces.len() - NONCE_LRU_SIZE);
    }
    let mut windows: HashMap<String, SeqWindow> =
        a.map(|r| r.windows.clone()).unwrap_or_default();
    for (k, w) in &b.windows {
        let merged = merge_windows(windows.get(k), Some(w));
        windows.insert(k.clone(), merged.unwrap());
    }
    ReplayRecord { nonces, windows }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(seq: i64, ts: i64, n: &str) -> ReplayFields {
        ReplayFields { own: "p2p:own".into(), sid: "s1".into(), seq, ts, n: n.into() }
    }

    #[test]
    fn window_semantics() {
        let now = 1_800_000_000_000i64;
        let rec = record_replay(&fields(10, now, "n1"), None);
        // Same seq again → replayed-seq.
        assert_eq!(
            check_replay(&fields(10, now, "n2"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3).unwrap().reason,
            "replayed-seq"
        );
        // Same nonce with a fresh seq → replayed-nonce.
        assert_eq!(
            check_replay(&fields(11, now, "n1"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3).unwrap().reason,
            "replayed-nonce"
        );
        // Out-of-order delivery within the window is fine, once.
        let rec = record_replay(&fields(9, now, "n3"), Some(&rec));
        assert!(check_replay(&fields(8, now, "n4"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3).is_none());
        // Below the window → seq-too-old.
        let rec = record_replay(&fields(10 + 600, now, "n5"), Some(&rec));
        assert_eq!(
            check_replay(&fields(10, now, "n6"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3).unwrap().reason,
            "seq-too-old"
        );
        // Timestamps: too far in the future / past.
        assert_eq!(
            check_replay(&fields(611, now + REPLAY_FUTURE_SKEW_MS + 1, "n7"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3)
                .unwrap()
                .reason,
            "stale-timestamp"
        );
        assert_eq!(
            check_replay(&fields(611, now - REPLAY_MAX_AGE_MS_V3 - 1, "n7"), Some(&rec), now, REPLAY_MAX_AGE_MS_V3)
                .unwrap()
                .reason,
            "stale-timestamp"
        );
    }

    #[test]
    fn merge_is_idempotent() {
        let now = 1_800_000_000_000i64;
        let a = record_replay(&fields(5, now, "a"), None);
        let b = record_replay(&fields(7, now, "b"), None);
        let m1 = merge_replay(Some(&a), &b);
        let m2 = merge_replay(Some(&m1), &b);
        assert_eq!(m1, m2);
        assert_eq!(m1.nonces, vec!["a".to_string(), "b".to_string()]);
    }
}
