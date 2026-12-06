//! p2p-relay-store — native Rust port of the Peer2Peer relay store.
//!
//! Upstream: ix-infrastructure/Peer2Peer @ cddb2472 (Apache-2.0,
//! Copyright 2026 Ix Infrastructure Inc.) — `packages/relay/src/store.ts`
//! and `sqlite-store.ts`, plus the `storeAndDeliver` cascade from
//! `server.ts`. See NOTICE.md.
//!
//! Design invariants carried over unchanged:
//! - `totals` counters are maintained in the same transaction as every
//!   envelope insert/delete; no hot path aggregates over `envelopes`.
//! - In `envelopes`, the (up to 64 KiB) `env` column is last, so routing
//!   queries never touch overflow pages.
//! - `src` is an opaque tag (upstream: a keyed hash of the sender's IP
//!   bucket under a process-memory-only key). The store treats it as an
//!   anonymous group label; nothing here links it to a network.
//! - Eviction fairness is F-6: a flood pays for itself before it touches
//!   anyone else's parked mail.
//!
//! This crate never spawns a process, on any code path.

use rusqlite::{params, Connection, OptionalExtension};
use std::collections::HashMap;
use std::path::Path;

pub type Result<T> = rusqlite::Result<T>;

pub const SCHEMA_VERSION: i64 = 1;
/// Seen-device rows kept per userId (upstream MAX_SEEN_PER_ISS).
pub const MAX_SEEN_PER_ISS: i64 = 2048;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS devices (
  did TEXT PRIMARY KEY,
  iss TEXT NOT NULL,
  last_seen INTEGER NOT NULL,
  evictable INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS devices_seen ON devices (last_seen);
CREATE INDEX IF NOT EXISTS devices_evictable ON devices (last_seen, did) WHERE evictable = 1;
CREATE TABLE IF NOT EXISTS envelopes (
  rid INTEGER PRIMARY KEY AUTOINCREMENT,
  mbox_to TEXT NOT NULL,
  mbox_did TEXT NOT NULL,
  src TEXT NOT NULL,
  size INTEGER NOT NULL,
  received_at INTEGER NOT NULL,
  env TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS envelopes_mbox ON envelopes (mbox_to, mbox_did, rid);
CREATE INDEX IF NOT EXISTS envelopes_time ON envelopes (received_at);
CREATE INDEX IF NOT EXISTS envelopes_src_mbox ON envelopes (src, mbox_to, mbox_did, rid);
CREATE INDEX IF NOT EXISTS envelopes_to_src ON envelopes (mbox_to, src, rid);
CREATE TABLE IF NOT EXISTS totals (
  kind TEXT NOT NULL,
  key TEXT NOT NULL,
  bytes INTEGER NOT NULL,
  n INTEGER NOT NULL,
  PRIMARY KEY (kind, key)
);
CREATE INDEX IF NOT EXISTS totals_bytes ON totals (kind, bytes);
CREATE TABLE IF NOT EXISTS caps (
  key TEXT PRIMARY KEY,
  revoked INTEGER NOT NULL DEFAULT 0,
  uses INTEGER NOT NULL DEFAULT 0,
  updated_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS caps_time ON caps (updated_at);
CREATE TABLE IF NOT EXISTS identity_docs (
  hash TEXT PRIMARY KEY,
  iss TEXT NOT NULL,
  ver INTEGER NOT NULL,
  prev TEXT,
  merge TEXT,
  devices TEXT NOT NULL,
  iat INTEGER NOT NULL,
  exp INTEGER NOT NULL,
  received_at INTEGER NOT NULL,
  jws TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS identity_iss ON identity_docs (iss, ver);
CREATE INDEX IF NOT EXISTS identity_prev ON identity_docs (prev);
CREATE INDEX IF NOT EXISTS identity_merge ON identity_docs (merge);
CREATE INDEX IF NOT EXISTS identity_received ON identity_docs (received_at);
CREATE TABLE IF NOT EXISTS identity_index (
  iss TEXT PRIMARY KEY,
  head TEXT NOT NULL,
  head_ver INTEGER NOT NULL,
  head_exp INTEGER NOT NULL,
  tips TEXT NOT NULL,
  allowed TEXT NOT NULL,
  cap TEXT,
  left_at INTEGER
);
CREATE INDEX IF NOT EXISTS identity_index_exp ON identity_index (head_exp);
CREATE INDEX IF NOT EXISTS identity_index_left ON identity_index (left_at);
CREATE TABLE IF NOT EXISTS allowed_devices (
  did TEXT NOT NULL,
  iss TEXT NOT NULL,
  PRIMARY KEY (did, iss)
);
CREATE INDEX IF NOT EXISTS allowed_devices_iss ON allowed_devices (iss);
CREATE TABLE IF NOT EXISTS identity_seen (
  iss TEXT NOT NULL,
  did TEXT NOT NULL,
  at INTEGER NOT NULL,
  PRIMARY KEY (iss, did)
);
CREATE INDEX IF NOT EXISTS identity_seen_at ON identity_seen (at);
CREATE TABLE IF NOT EXISTS invites (
  lid TEXT PRIMARY KEY,
  iss TEXT NOT NULL,
  blob TEXT NOT NULL,
  size INTEGER NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  src TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS invites_iss ON invites (iss, created_at);
CREATE INDEX IF NOT EXISTS invites_src ON invites (src);
CREATE INDEX IF NOT EXISTS invites_src_size ON invites (src, size);
CREATE TABLE IF NOT EXISTS invite_iss (iss TEXT PRIMARY KEY, bytes INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS invite_iss_bytes ON invite_iss (bytes);
CREATE TABLE IF NOT EXISTS invite_evicted (lid TEXT PRIMARY KEY, iss TEXT NOT NULL, expires_at INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS invite_evicted_iss ON invite_evicted (iss);
CREATE INDEX IF NOT EXISTS invites_exp ON invites (expires_at);
CREATE INDEX IF NOT EXISTS invite_evicted_exp ON invite_evicted (expires_at);
DROP TABLE IF EXISTS identity_revoked;
DROP TABLE IF EXISTS retired_devices;
";

// ---------------------------------------------------------------------------
// Types (field-for-field with upstream store.ts)

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEnvelope {
    pub rid: i64,
    pub to: String,
    pub tdid: String,
    pub env: String,
    pub size: i64,
    pub received_at: i64,
}

#[derive(Debug, Clone)]
pub struct NewEnvelope {
    pub to: String,
    pub tdid: String,
    pub env: String,
    pub size: i64,
    pub received_at: i64,
    /// Opaque source-group tag (upstream: keyed hash of the sender's IP bucket).
    pub src: String,
}

#[derive(Debug, Clone, Copy)]
pub struct MailboxCaps {
    pub max_envelopes: i64,
    pub max_bytes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredIdentityDoc {
    pub hash: String,
    pub iss: String,
    pub ver: i64,
    pub prev: Option<String>,
    pub merge: Option<String>,
    pub jws: String,
    pub devices: Vec<String>,
    /// Seconds.
    pub iat: i64,
    pub exp: i64,
    pub received_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityIndex {
    pub iss: String,
    pub head: String,
    pub head_ver: i64,
    pub head_exp: i64,
    pub tips: Vec<String>,
    pub allowed: Vec<String>,
    pub cap: Option<Vec<String>>,
    pub left_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredInvite {
    pub lid: String,
    pub iss: String,
    pub blob: String,
    pub size: i64,
    pub created_at: i64,
    pub expires_at: i64,
    pub src: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CapState {
    pub revoked: bool,
    pub uses: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepCutoffs {
    pub caps_before: i64,
    pub identity_versions_before: i64,
    pub seen_before: Option<i64>,
    pub now_ms: Option<i64>,
    pub devices_before: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepResult {
    pub caps: i64,
    pub identity_docs: i64,
    pub devices: i64,
    pub seen: Option<i64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoreCounts {
    pub envelopes: i64,
    pub envelope_bytes: i64,
    pub devices: i64,
    pub identity_docs: i64,
}

/// How eviction ranks source groups (upstream F-6). See `pick_source`.
#[derive(Debug, Clone, Default)]
pub struct EvictPolicy {
    pub floor: i64,
    pub sender: Option<String>,
    /// The quota the eviction is for: the fair share is quota / number of groups.
    pub quota: Option<i64>,
}

/// Picks the group to evict from, per upstream `pickSource` (F-6):
/// 1. the sending source, but only when its group is over its fair share
///    (more than both `floor` and `quota / groups`);
/// 2. otherwise the largest group among those above `floor`;
/// 3. and only when none is above it, the largest group overall.
/// Candidate order is the caller's; ties keep the earliest candidate
/// (upstream's strict-greater reduce).
pub fn pick_source(
    cands: &[(String, i64)],
    policy: &EvictPolicy,
    groups: i64,
) -> Option<String> {
    let floor = policy.floor;
    if let Some(sender) = &policy.sender {
        if let Some(own) = cands.iter().find(|c| &c.0 == sender) {
            let fair_share = match policy.quota {
                Some(q) if groups > 0 => q / groups,
                _ => 0,
            };
            if own.1 > floor.max(fair_share) {
                return Some(own.0.clone());
            }
        }
    }
    let largest = |xs: &[&(String, i64)]| -> Option<String> {
        xs.iter()
            .fold(None::<&(String, i64)>, |best, x| match best {
                Some(b) if b.1 >= x.1 => Some(b),
                _ => Some(x),
            })
            .map(|b| b.0.clone())
    };
    let all: Vec<&(String, i64)> = cands.iter().collect();
    let above: Vec<&(String, i64)> = cands.iter().filter(|c| c.1 > floor).collect();
    largest(if above.is_empty() { &all } else { &above })
}

/// The running totals an envelope counts toward: (kind, key).
/// Upstream `totalKeys` — keys join on '\n' exactly as upstream.
pub fn total_keys(to: &str, tdid: &str, src: &str) -> [(&'static str, String); 6] {
    [
        ("all", String::new()),
        ("mbox", format!("{to}\n{tdid}")),
        ("rcpt", to.to_string()),
        ("src", src.to_string()),
        ("rsrc", format!("{to}\n{src}")),
        ("smbox", format!("{src}\n{to}\n{tdid}")),
    ]
}

/// Upstream server.ts `evictPolicy(quota, src)`: floor = max(4096, quota/16).
pub fn evict_policy(quota: i64, src: &str) -> EvictPolicy {
    EvictPolicy {
        floor: 4096.max(quota / 16),
        sender: Some(src.to_string()),
        quota: Some(quota),
    }
}

// ---------------------------------------------------------------------------
// Minimal JSON codec for arrays of strings — the only JSON shape the store
// itself must read back (identity `devices`, index `tips`/`allowed`/`cap`).

fn json_escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
}

pub fn encode_string_array(xs: &[String]) -> String {
    let mut out = String::from("[");
    for (i, x) in xs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push('"');
        json_escape(x, &mut out);
        out.push('"');
    }
    out.push(']');
    out
}

pub fn decode_string_array(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'"' {
            i += 1;
            let mut cur = String::new();
            while i < b.len() && b[i] != b'"' {
                if b[i] == b'\\' && i + 1 < b.len() {
                    i += 1;
                    match b[i] {
                        b'n' => cur.push('\n'),
                        b'r' => cur.push('\r'),
                        b't' => cur.push('\t'),
                        b'u' if i + 4 < b.len() => {
                            let hex = std::str::from_utf8(&b[i + 1..i + 5]).unwrap_or("");
                            if let Ok(n) = u32::from_str_radix(hex, 16) {
                                if let Some(c) = char::from_u32(n) {
                                    cur.push(c);
                                }
                            }
                            i += 4;
                        }
                        c => cur.push(c as char),
                    }
                    i += 1;
                } else {
                    // UTF-8 safe: copy the full char.
                    let ch_len = utf8_len(b[i]);
                    cur.push_str(std::str::from_utf8(&b[i..(i + ch_len).min(b.len())]).unwrap_or(""));
                    i += ch_len;
                }
            }
            i += 1; // closing quote
            out.push(cur);
        } else {
            i += 1;
        }
    }
    out
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}

// ---------------------------------------------------------------------------
// The store

/// Routing part of an envelope row: everything before `env`.
#[derive(Debug, Clone)]
struct EnvMeta {
    rid: i64,
    mbox_to: String,
    mbox_did: String,
    src: String,
    size: i64,
}

pub struct RelayStore {
    conn: Connection,
    tx_depth: u32,
    /// Bytes across every invite; kept in memory like upstream, with
    /// in-transaction deltas applied only on commit.
    invite_total: i64,
    invite_delta: i64,
}

impl RelayStore {
    /// Opens (or creates) a file store: WAL, synchronous NORMAL,
    /// secure_delete ON — upstream's pragmas.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let conn = Connection::open(path)?;
        Self::configure(conn)
    }

    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::configure(conn)
    }

    fn configure(conn: Connection) -> Result<Self> {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "secure_delete", "ON")?;
        conn.pragma_update(None, "busy_timeout", 5000)?;
        conn.execute_batch(SCHEMA)?;
        conn.pragma_update(None, "journal_size_limit", 64 * 1024 * 1024)?;
        let invite_total: i64 = conn.query_row(
            "SELECT coalesce(sum(bytes), 0) FROM invite_iss",
            [],
            |r| r.get(0),
        )?;
        let v: Option<String> = conn
            .query_row("SELECT v FROM meta WHERE k = 'schema'", [], |r| r.get(0))
            .optional()?;
        match v {
            None => {
                conn.execute(
                    "INSERT INTO meta (k, v) VALUES ('schema', ?1)",
                    params![SCHEMA_VERSION.to_string()],
                )?;
            }
            Some(v) if v.parse::<i64>().unwrap_or(-1) != SCHEMA_VERSION => {
                return Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_MISMATCH),
                    Some(format!(
                        "relay db schema {v}, this relay understands {SCHEMA_VERSION}"
                    )),
                ));
            }
            _ => {}
        }
        Ok(Self {
            conn,
            tx_depth: 0,
            invite_total,
            invite_delta: 0,
        })
    }

    /// Re-entrant transaction, upstream semantics: an inner call joins the
    /// outer transaction. Rolls back on error or panic.
    pub fn transaction<T>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.tx_depth > 0 {
            self.tx_depth += 1;
            let out = f(self);
            self.tx_depth -= 1;
            return out;
        }
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        self.tx_depth = 1;
        self.invite_delta = 0;
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self)));
        match out {
            Ok(Ok(v)) => {
                self.conn.execute_batch("COMMIT")?;
                self.invite_total += self.invite_delta;
                self.tx_depth = 0;
                self.invite_delta = 0;
                Ok(v)
            }
            Ok(Err(e)) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                self.tx_depth = 0;
                self.invite_delta = 0;
                Err(e)
            }
            Err(p) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                self.tx_depth = 0;
                self.invite_delta = 0;
                std::panic::resume_unwind(p);
            }
        }
    }

    /// Startup rebuild (upstream `init`, N-M1): rebuilds `totals`,
    /// `allowed_devices`, devices' evictable flags and per-userId invite
    /// totals, reading envelopes in 2,000-row keyset chunks. Synchronous
    /// here; upstream's chunking is preserved, its event-loop yields are
    /// a Node-host concern (documented divergence).
    pub fn init(&mut self) -> Result<()> {
        const CHUNK: i64 = 2000;
        self.conn.execute_batch("DELETE FROM meta WHERE k IN ('src_key', 'src_key_at')")?;
        let mut acc: HashMap<(String, String), (i64, i64)> = HashMap::new();
        let mut after: i64 = 0;
        loop {
            let rows: Vec<EnvMeta> = {
                let mut st = self.conn.prepare(
                    "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes WHERE rid > ?1 ORDER BY rid ASC LIMIT ?2",
                )?;
                let mapped = st.query_map(params![after, CHUNK], |r| {
                    Ok(EnvMeta {
                        rid: r.get(0)?,
                        mbox_to: r.get(1)?,
                        mbox_did: r.get(2)?,
                        src: r.get(3)?,
                        size: r.get(4)?,
                    })
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            if rows.is_empty() {
                break;
            }
            for r in &rows {
                for (kind, key) in total_keys(&r.mbox_to, &r.mbox_did, &r.src) {
                    let e = acc.entry((kind.to_string(), key)).or_insert((0, 0));
                    e.0 += r.size;
                    e.1 += 1;
                }
            }
            after = rows[rows.len() - 1].rid;
        }
        let entries: Vec<((String, String), (i64, i64))> = acc.into_iter().collect();
        self.transaction(|s| {
            s.conn.execute_batch("DELETE FROM totals")?;
            Ok(())
        })?;
        for chunk in entries.chunks(CHUNK as usize) {
            let chunk: Vec<((String, String), (i64, i64))> = chunk.to_vec();
            self.transaction(|s| {
                for ((kind, key), (bytes, n)) in &chunk {
                    s.bump(kind, key, *bytes, *n)?;
                }
                Ok(())
            })?;
        }
        // allowed_devices rebuilt from identity_index.
        let index_rows: Vec<(String, String)> = {
            let mut st = self
                .conn
                .prepare("SELECT iss, allowed FROM identity_index")?;
            let mapped = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut v = Vec::new();
            for m in mapped {
                v.push(m?);
            }
            v
        };
        self.transaction(|s| {
            s.conn.execute_batch("DELETE FROM allowed_devices")?;
            for (iss, allowed_json) in &index_rows {
                for did in decode_string_array(allowed_json) {
                    s.conn.execute(
                        "INSERT OR IGNORE INTO allowed_devices (did, iss) VALUES (?1, ?2)",
                        params![did, iss],
                    )?;
                }
            }
            Ok(())
        })?;
        // Evictable flags, in rowid ranges.
        let max_rowid: i64 = self.conn.query_row(
            "SELECT coalesce(max(rowid), 0) FROM devices",
            [],
            |r| r.get(0),
        )?;
        let mut lo = 0;
        while lo < max_rowid {
            let hi = lo + CHUNK;
            self.transaction(|s| {
                s.conn.execute(
                    "UPDATE devices SET evictable = (
                       NOT EXISTS (SELECT 1 FROM totals t WHERE t.kind = 'mbox' AND t.key = devices.iss || char(10) || devices.did)
                       AND NOT EXISTS (SELECT 1 FROM allowed_devices a WHERE a.did = devices.did AND a.iss = devices.iss))
                     WHERE rowid > ?1 AND rowid <= ?2",
                    params![lo, hi],
                )?;
                Ok(())
            })?;
            lo = hi;
        }
        // Per-userId invite totals rebuilt from the invites, in chunks.
        let mut iss_acc: HashMap<String, i64> = HashMap::new();
        let mut inv_after: i64 = 0;
        loop {
            let rows: Vec<(i64, String, i64)> = {
                let mut st = self.conn.prepare(
                    "SELECT rowid AS rid, iss, size FROM invites WHERE rowid > ?1 ORDER BY rowid LIMIT ?2",
                )?;
                let mapped = st.query_map(params![inv_after, CHUNK], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            if rows.is_empty() {
                break;
            }
            for (_, iss, size) in &rows {
                *iss_acc.entry(iss.clone()).or_insert(0) += size;
            }
            inv_after = rows[rows.len() - 1].0;
        }
        let iss_rows: Vec<(String, i64)> = iss_acc.into_iter().collect();
        self.transaction(|s| {
            s.conn.execute_batch("DELETE FROM invite_iss")?;
            for (iss, bytes) in &iss_rows {
                s.iss_add(iss, *bytes)?;
            }
            Ok(())
        })?;
        // transaction() already applied the deltas to invite_total; reset
        // from the rebuilt table to be exact.
        self.invite_total = self
            .conn
            .query_row("SELECT coalesce(sum(bytes), 0) FROM invite_iss", [], |r| {
                r.get(0)
            })?;
        Ok(())
    }

    pub fn get_meta(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT v FROM meta WHERE k = ?1", params![key], |r| {
                r.get(0)
            })
            .optional()
    }

    pub fn set_meta(&mut self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO meta (k, v) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn ping(&self) -> bool {
        self.conn
            .query_row("SELECT 1", [], |r| r.get::<_, i64>(0))
            .map(|v| v == 1)
            .unwrap_or(false)
    }

    // -- totals ------------------------------------------------------------

    fn bump(&self, kind: &str, key: &str, d_bytes: i64, d_n: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO totals (kind, key, bytes, n) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (kind, key) DO UPDATE SET bytes = bytes + excluded.bytes, n = n + excluded.n",
            params![kind, key, d_bytes, d_n],
        )?;
        Ok(())
    }

    fn total(&self, kind: &str, key: &str) -> (i64, i64) {
        self.conn
            .query_row(
                "SELECT bytes, n FROM totals WHERE kind = ?1 AND key = ?2",
                params![kind, key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or((0, 0))
    }

    fn refresh_evictable(&self, did: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE devices SET evictable = (
               NOT EXISTS (SELECT 1 FROM totals t WHERE t.kind = 'mbox' AND t.key = devices.iss || char(10) || devices.did)
               AND NOT EXISTS (SELECT 1 FROM allowed_devices a WHERE a.did = devices.did AND a.iss = devices.iss))
             WHERE did = ?1",
            params![did],
        )?;
        Ok(())
    }

    fn bump_totals(&self, to: &str, tdid: &str, src: &str, size: i64, sign: i64) -> Result<()> {
        for (kind, key) in total_keys(to, tdid, src) {
            self.bump(kind, &key, sign * size, sign)?;
            if sign < 0 {
                self.conn.execute(
                    "DELETE FROM totals WHERE kind = ?1 AND key = ?2 AND n <= 0",
                    params![kind, key],
                )?;
            }
        }
        // R-L2: a mailbox gaining its first or losing its last envelope
        // flips whether its device binding may be evicted.
        let (_, n) = self.total("mbox", &format!("{to}\n{tdid}"));
        if (sign > 0 && n == 1) || (sign < 0 && n == 0) {
            self.refresh_evictable(tdid)?;
        }
        Ok(())
    }

    fn delete_env(&self, m: &EnvMeta) -> Result<i64> {
        self.conn
            .execute("DELETE FROM envelopes WHERE rid = ?1", params![m.rid])?;
        self.bump_totals(&m.mbox_to, &m.mbox_did, &m.src, m.size, -1)?;
        Ok(m.size)
    }

    // -- devices -----------------------------------------------------------

    pub fn device_issuer(&self, did: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT iss FROM devices WHERE did = ?1",
                params![did],
                |r| r.get(0),
            )
            .optional()
    }

    /// Binds did -> iss if unbound (returns true), and refreshes last-seen
    /// when it is bound to iss. A binding to a different iss is untouched
    /// (upstream's ON CONFLICT ... WHERE clause).
    pub fn touch_device(&mut self, did: &str, iss: &str, now: i64) -> Result<bool> {
        let existed = self.device_issuer(did)?.is_some();
        self.conn.execute(
            "INSERT INTO devices (did, iss, last_seen) VALUES (?1, ?2, ?3)
             ON CONFLICT (did) DO UPDATE SET last_seen = excluded.last_seen
             WHERE devices.iss = excluded.iss",
            params![did, iss, now],
        )?;
        if !existed {
            self.refresh_evictable(did)?;
        }
        Ok(!existed)
    }

    /// Bindings that could be evicted, least recently seen first (ties by
    /// did): no stored envelopes and not in any held identity allowlist.
    /// Keyset paging via `after`.
    pub fn evictable_devices(
        &self,
        limit: i64,
        after: Option<(i64, &str)>,
    ) -> Result<Vec<(String, String, i64)>> {
        let (ls, did) = match after {
            Some((ls, did)) => (ls, did.to_string()),
            None => (-1, String::new()),
        };
        let mut st = self.conn.prepare(
            "SELECT did, iss, last_seen FROM devices WHERE evictable = 1
             AND (last_seen > ?1 OR (last_seen = ?1 AND did > ?2))
             ORDER BY last_seen ASC, did ASC LIMIT ?3",
        )?;
        let mapped = st.query_map(params![ls, did, limit], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    pub fn delete_device(&mut self, did: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM devices WHERE did = ?1", params![did])?;
        Ok(())
    }

    // -- envelopes ---------------------------------------------------------

    /// Appends an envelope, then drops the mailbox's oldest until it fits
    /// `caps`. Totals move in the same transaction.
    pub fn put_envelope(
        &mut self,
        e: &NewEnvelope,
        caps: MailboxCaps,
    ) -> Result<(i64, i64, i64)> {
        let e = e.clone();
        self.transaction(|s| {
            s.conn.execute(
                "INSERT INTO envelopes (mbox_to, mbox_did, src, size, received_at, env)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![e.to, e.tdid, e.src, e.size, e.received_at, e.env],
            )?;
            let rid = s.conn.last_insert_rowid();
            s.bump_totals(&e.to, &e.tdid, &e.src, e.size, 1)?;
            let (mut bytes, mut n) = s.total("mbox", &format!("{}\n{}", e.to, e.tdid));
            let mut dropped = 0i64;
            let mut dropped_bytes = 0i64;
            while n > caps.max_envelopes || bytes > caps.max_bytes {
                let rows = s.mbox_oldest(&e.to, &e.tdid, 64)?;
                if rows.is_empty() {
                    break;
                }
                for r in rows {
                    if n <= caps.max_envelopes && bytes <= caps.max_bytes {
                        break;
                    }
                    let size = s.delete_env(&r)?;
                    n -= 1;
                    bytes -= size;
                    dropped += 1;
                    dropped_bytes += size;
                }
            }
            Ok((rid, dropped, dropped_bytes))
        })
    }

    fn mbox_oldest(&self, to: &str, tdid: &str, limit: i64) -> Result<Vec<EnvMeta>> {
        let mut st = self.conn.prepare(
            "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes
             WHERE mbox_to = ?1 AND mbox_did = ?2 ORDER BY rid ASC LIMIT ?3",
        )?;
        let mapped = st.query_map(params![to, tdid, limit], |r| {
            Ok(EnvMeta {
                rid: r.get(0)?,
                mbox_to: r.get(1)?,
                mbox_did: r.get(2)?,
                src: r.get(3)?,
                size: r.get(4)?,
            })
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    /// Envelopes of mailbox (to, tdid) with rid > after_rid received at or
    /// after not_before, oldest first — the pump's page.
    pub fn envelopes_after(
        &self,
        to: &str,
        tdid: &str,
        after_rid: i64,
        not_before: i64,
        limit: i64,
    ) -> Result<Vec<StoredEnvelope>> {
        let mut st = self.conn.prepare(
            "SELECT rid, mbox_to, mbox_did, env, size, received_at FROM envelopes
             WHERE mbox_to = ?1 AND mbox_did = ?2 AND rid > ?3 AND received_at >= ?4
             ORDER BY rid ASC LIMIT ?5",
        )?;
        let mapped = st.query_map(params![to, tdid, after_rid, not_before, limit], |r| {
            Ok(StoredEnvelope {
                rid: r.get(0)?,
                to: r.get(1)?,
                tdid: r.get(2)?,
                env: r.get(3)?,
                size: r.get(4)?,
                received_at: r.get(5)?,
            })
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    /// Deletes the given rids, but only those in mailbox (to, tdid).
    pub fn ack_envelopes(
        &mut self,
        to: &str,
        tdid: &str,
        rids: &[i64],
    ) -> Result<(i64, i64)> {
        if rids.is_empty() {
            return Ok((0, 0));
        }
        let (to, tdid) = (to.to_string(), tdid.to_string());
        let rids = rids.to_vec();
        self.transaction(|s| {
            let mut count = 0i64;
            let mut bytes = 0i64;
            for rid in &rids {
                let m: Option<EnvMeta> = s
                    .conn
                    .query_row(
                        "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes WHERE rid = ?1",
                        params![rid],
                        |r| {
                            Ok(EnvMeta {
                                rid: r.get(0)?,
                                mbox_to: r.get(1)?,
                                mbox_did: r.get(2)?,
                                src: r.get(3)?,
                                size: r.get(4)?,
                            })
                        },
                    )
                    .optional()?;
                if let Some(m) = m {
                    if m.mbox_to == to && m.mbox_did == tdid {
                        bytes += s.delete_env(&m)?;
                        count += 1;
                    }
                }
            }
            Ok((count, bytes))
        })
    }

    /// Stored bytes addressed to `to` (every mailbox of that userId). A
    /// counter read, never an aggregate.
    pub fn bytes_for_recipient(&self, to: &str) -> i64 {
        self.total("rcpt", to).0
    }

    pub fn mailbox_bytes(&self, to: &str, tdid: &str) -> i64 {
        self.total("mbox", &format!("{to}\n{tdid}")).0
    }

    pub fn source_bytes(&self, src: &str) -> i64 {
        self.total("src", src).0
    }

    pub fn envelope_totals(&self) -> (i64, i64) {
        let (bytes, n) = self.total("all", "");
        (n, bytes)
    }

    pub fn counts(&self) -> Result<StoreCounts> {
        let (n, bytes) = self.envelope_totals();
        let devices: i64 =
            self.conn
                .query_row("SELECT count(*) FROM devices", [], |r| r.get(0))?;
        let docs: i64 = self.conn.query_row(
            "SELECT count(*) FROM identity_docs",
            [],
            |r| r.get(0),
        )?;
        Ok(StoreCounts {
            envelopes: n,
            envelope_bytes: bytes,
            devices,
            identity_docs: docs,
        })
    }

    /// Deletes up to `limit` envelopes received before `before`, oldest
    /// first, keeping totals exact.
    pub fn expire_batch(&mut self, before: i64, limit: i64) -> Result<(i64, i64)> {
        self.transaction(|s| {
            let rows: Vec<EnvMeta> = {
                let mut st = s.conn.prepare(
                    "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes
                     WHERE received_at < ?1 ORDER BY received_at ASC LIMIT ?2",
                )?;
                let mapped = st.query_map(params![before, limit], |r| {
                    Ok(EnvMeta {
                        rid: r.get(0)?,
                        mbox_to: r.get(1)?,
                        mbox_did: r.get(2)?,
                        src: r.get(3)?,
                        size: r.get(4)?,
                    })
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            let mut bytes = 0i64;
            for r in &rows {
                bytes += s.delete_env(r)?;
            }
            Ok((rows.len() as i64, bytes))
        })
    }

    // -- eviction (F-6) ------------------------------------------------------

    /// Largest key of `kind` starting with `prefix + '\n'`, by bytes;
    /// returns the part after the prefix.
    fn largest_under(&self, kind: &str, prefix: &str) -> Result<Option<String>> {
        let lo = format!("{prefix}\n");
        let hi = format!("{prefix}\u{b}");
        let key: Option<String> = self
            .conn
            .query_row(
                "SELECT key FROM totals WHERE kind = ?1 AND key > ?2 AND key < ?3
                 ORDER BY bytes DESC LIMIT 1",
                params![kind, lo, hi],
                |r| r.get(0),
            )
            .optional()?;
        Ok(key.map(|k| k[prefix.len() + 1..].to_string()))
    }

    fn src_mailbox_oldest(
        &self,
        src: &str,
        to: &str,
        tdid: &str,
    ) -> Result<Vec<EnvMeta>> {
        let mut st = self.conn.prepare(
            "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes
             WHERE src = ?1 AND mbox_to = ?2 AND mbox_did = ?3 ORDER BY rid ASC LIMIT 64",
        )?;
        let mapped = st.query_map(params![src, to, tdid], |r| {
            Ok(EnvMeta {
                rid: r.get(0)?,
                mbox_to: r.get(1)?,
                mbox_did: r.get(2)?,
                src: r.get(3)?,
                size: r.get(4)?,
            })
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    /// Frees bytes from source `src`'s largest mailbox; 0 when the source
    /// holds nothing. Must be called inside a transaction.
    fn evict_from_source(&self, src: &str, bytes: i64) -> Result<i64> {
        let mbox = match self.largest_under("smbox", src)? {
            Some(m) => m,
            None => return Ok(0),
        };
        let mut parts = mbox.splitn(2, '\n');
        let (to, tdid) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        let mut freed = 0i64;
        for r in self.src_mailbox_oldest(src, to, tdid)? {
            if freed >= bytes {
                break;
            }
            freed += self.delete_env(&r)?;
        }
        Ok(freed)
    }

    /// Frees at least `bytes` of source `src`'s own envelopes, oldest of
    /// its largest mailbox first.
    pub fn evict_source(&mut self, src: &str, bytes: i64) -> Result<i64> {
        let src = src.to_string();
        self.transaction(|s| {
            let mut freed = 0i64;
            while freed < bytes {
                let got = s.evict_from_source(&src, bytes - freed)?;
                if got == 0 {
                    break;
                }
                freed += got;
            }
            Ok(freed)
        })
    }

    /// Frees at least `bytes` from recipient `to`, per F-6: the sender if
    /// over its fair share, else the largest group above the floor, else
    /// the largest. Returns the bytes freed.
    pub fn evict_recipient(
        &mut self,
        to: &str,
        bytes: i64,
        policy: &EvictPolicy,
    ) -> Result<i64> {
        let (to, policy) = (to.to_string(), policy.clone());
        self.transaction(|s| {
            let mut freed = 0i64;
            while freed < bytes {
                let rows: Vec<(String, i64)> = {
                    let lo = format!("{to}\n");
                    let hi = format!("{to}\u{b}");
                    let mut st = s.conn.prepare(
                        "SELECT key, bytes FROM totals WHERE kind = 'rsrc' AND key > ?1 AND key < ?2",
                    )?;
                    let mapped = st.query_map(params![lo, hi], |r| {
                        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                    })?;
                    let mut v = Vec::new();
                    for m in mapped {
                        let (k, b) = m?;
                        v.push((k[to.len() + 1..].to_string(), b));
                    }
                    v
                };
                let groups = rows.len() as i64;
                let src = match pick_source(&rows, &policy, groups) {
                    Some(x) => x,
                    None => break,
                };
                let victims: Vec<EnvMeta> = {
                    let mut st = s.conn.prepare(
                        "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes
                         WHERE mbox_to = ?1 AND src = ?2 ORDER BY rid ASC LIMIT 64",
                    )?;
                    let mapped = st.query_map(params![to, src], |r| {
                        Ok(EnvMeta {
                            rid: r.get(0)?,
                            mbox_to: r.get(1)?,
                            mbox_did: r.get(2)?,
                            src: r.get(3)?,
                            size: r.get(4)?,
                        })
                    })?;
                    let mut v = Vec::new();
                    for m in mapped {
                        v.push(m?);
                    }
                    v
                };
                if victims.is_empty() {
                    break;
                }
                for r in &victims {
                    if freed >= bytes {
                        break;
                    }
                    freed += s.delete_env(r)?;
                }
            }
            Ok(freed)
        })
    }

    fn pick_global_source(&self, policy: &EvictPolicy) -> Result<Option<String>> {
        let mut cands: Vec<(String, i64)> = {
            let mut st = self.conn.prepare(
                "SELECT key, bytes FROM totals WHERE kind = 'src' ORDER BY bytes DESC LIMIT 32",
            )?;
            let mapped = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let mut v = Vec::new();
            for m in mapped {
                v.push(m?);
            }
            v
        };
        if let Some(sender) = &policy.sender {
            if !cands.iter().any(|c| &c.0 == sender) {
                cands.push((sender.clone(), self.total("src", sender).0));
            }
        }
        let groups: i64 = self.conn.query_row(
            "SELECT count(*) FROM totals WHERE kind = 'src'",
            [],
            |r| r.get(0),
        )?;
        Ok(pick_source(&cands, policy, groups))
    }

    /// Frees at least `bytes` store-wide, per F-6.
    pub fn evict_global(&mut self, bytes: i64, policy: &EvictPolicy) -> Result<i64> {
        let policy = policy.clone();
        self.transaction(|s| {
            let mut freed = 0i64;
            while freed < bytes {
                let src = match s.pick_global_source(&policy)? {
                    Some(x) => x,
                    None => break,
                };
                let got = s.evict_from_source(&src, bytes - freed)?;
                if got == 0 {
                    break;
                }
                freed += got;
            }
            Ok(freed)
        })
    }

}

// -- the send cascade (server.ts storeAndDeliver + onSend quota path) --

/// Relay storage quotas, upstream defaults in `RelayLimits::upstream_defaults`.
#[derive(Debug, Clone, Copy)]
pub struct RelayLimits {
    pub source_max_bytes: i64,
    pub recipient_max_bytes: i64,
    pub store_max_bytes: i64,
    pub store_hard_max_bytes: i64,
    pub mailbox_caps: MailboxCaps,
}

/// The single failure code of the capped send path. Every failure a
/// sender could learn something from is this one value, so the relay
/// is not a mailbox-existence oracle (upstream §5.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Undeliverable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverOutcome {
    /// Stored; `evicted_bytes` were freed by the cascade first.
    Stored { rid: i64, evicted_bytes: i64 },
    /// Cap-less send to an unknown mailbox: answered exactly like a
    /// stored send by the caller, nothing stored, no counter moved.
    DroppedSilently,
}

impl RelayStore {
    /// The store-and-forward accept path. Mirrors upstream `onSend`'s
    /// ordering at the store boundary:
    /// 1. the store-wide hard ceiling is checked before any mailbox
    ///    lookup, so known and unknown mailboxes get the same answer;
    /// 2. with a cap, an unknown mailbox is `Undeliverable` — the same
    ///    code as every other capped-path failure;
    /// 3. without a cap, an unknown mailbox is dropped silently;
    /// 4. for a known mailbox, the eviction cascade runs inside one
    ///    transaction, in upstream's order — the source over its share
    ///    loses its own oldest first, then the recipient's groups per
    ///    F-6, then the global groups per F-6 — and the envelope is
    ///    stored under the mailbox caps.
    ///
    /// Signature/cap verification itself is the relay core's job (Agent
    /// 1/2 boundary); `capped` records which upstream path the caller
    /// already authorised.
    pub fn deliver(
        &mut self,
        e: &NewEnvelope,
        limits: &RelayLimits,
        mailbox_known: bool,
        capped: bool,
    ) -> Result<std::result::Result<DeliverOutcome, Undeliverable>> {
        let (_, stored_bytes) = self.envelope_totals();
        if stored_bytes + e.size > limits.store_hard_max_bytes {
            return Ok(Err(Undeliverable));
        }
        if !mailbox_known {
            return Ok(if capped {
                Err(Undeliverable)
            } else {
                Ok(DeliverOutcome::DroppedSilently)
            });
        }
        let e = e.clone();
        let limits = *limits;
        let out = self.transaction(|s| {
            // Upstream's `storedBytes` is the pre-cascade total; the
            // global step is computed from it minus what the cascade
            // already freed.
            let (_, stored_before) = s.envelope_totals();
            let mut evicted = 0i64;
            // N-M2: a source over its stored-bytes share loses its own oldest first.
            let for_source = s.source_bytes(&e.src) + e.size - limits.source_max_bytes;
            if for_source > 0 {
                evicted += s.evict_source_inner(&e.src, for_source)?;
            }
            let for_recipient =
                s.bytes_for_recipient(&e.to) + e.size - limits.recipient_max_bytes;
            if for_recipient > 0 {
                evicted += s.evict_recipient_inner(
                    &e.to,
                    for_recipient,
                    &evict_policy(limits.recipient_max_bytes, &e.src),
                )?;
            }
            let global = stored_before - evicted + e.size - limits.store_max_bytes;
            if global > 0 {
                evicted += s.evict_global_inner(
                    global,
                    &evict_policy(limits.store_max_bytes, &e.src),
                )?;
            }
            let (rid, _, _) = s.put_envelope_inner(&e, limits.mailbox_caps)?;
            Ok((rid, evicted))
        })?;
        Ok(Ok(DeliverOutcome::Stored {
            rid: out.0,
            evicted_bytes: out.1,
        }))
    }

    // Inner (transaction-joining) variants of the public eviction and put
    // operations: the public ones open a transaction; these run inside
    // the caller's, as upstream's store methods compose under
    // storeAndDeliver's single transaction.

    fn put_envelope_inner(
        &mut self,
        e: &NewEnvelope,
        caps: MailboxCaps,
    ) -> Result<(i64, i64, i64)> {
        self.conn.execute(
            "INSERT INTO envelopes (mbox_to, mbox_did, src, size, received_at, env)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![e.to, e.tdid, e.src, e.size, e.received_at, e.env],
        )?;
        let rid = self.conn.last_insert_rowid();
        self.bump_totals(&e.to, &e.tdid, &e.src, e.size, 1)?;
        let (mut bytes, mut n) = self.total("mbox", &format!("{}\n{}", e.to, e.tdid));
        let mut dropped = 0i64;
        let mut dropped_bytes = 0i64;
        while n > caps.max_envelopes || bytes > caps.max_bytes {
            let rows = self.mbox_oldest(&e.to, &e.tdid, 64)?;
            if rows.is_empty() {
                break;
            }
            for r in rows {
                if n <= caps.max_envelopes && bytes <= caps.max_bytes {
                    break;
                }
                let size = self.delete_env(&r)?;
                n -= 1;
                bytes -= size;
                dropped += 1;
                dropped_bytes += size;
            }
        }
        Ok((rid, dropped, dropped_bytes))
    }

    fn evict_source_inner(&self, src: &str, bytes: i64) -> Result<i64> {
        let mut freed = 0i64;
        while freed < bytes {
            let got = self.evict_from_source(src, bytes - freed)?;
            if got == 0 {
                break;
            }
            freed += got;
        }
        Ok(freed)
    }

    fn evict_recipient_inner(
        &self,
        to: &str,
        bytes: i64,
        policy: &EvictPolicy,
    ) -> Result<i64> {
        let mut freed = 0i64;
        while freed < bytes {
            let rows: Vec<(String, i64)> = {
                let lo = format!("{to}\n");
                let hi = format!("{to}\u{b}");
                let mut st = self.conn.prepare(
                    "SELECT key, bytes FROM totals WHERE kind = 'rsrc' AND key > ?1 AND key < ?2",
                )?;
                let mapped = st.query_map(params![lo, hi], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    let (k, b) = m?;
                    v.push((k[to.len() + 1..].to_string(), b));
                }
                v
            };
            let groups = rows.len() as i64;
            let src = match pick_source(&rows, policy, groups) {
                Some(x) => x,
                None => break,
            };
            let victims: Vec<EnvMeta> = {
                let mut st = self.conn.prepare(
                    "SELECT rid, mbox_to, mbox_did, src, size FROM envelopes
                     WHERE mbox_to = ?1 AND src = ?2 ORDER BY rid ASC LIMIT 64",
                )?;
                let mapped = st.query_map(params![to, src], |r| {
                    Ok(EnvMeta {
                        rid: r.get(0)?,
                        mbox_to: r.get(1)?,
                        mbox_did: r.get(2)?,
                        src: r.get(3)?,
                        size: r.get(4)?,
                    })
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            if victims.is_empty() {
                break;
            }
            for r in &victims {
                if freed >= bytes {
                    break;
                }
                freed += self.delete_env(r)?;
            }
        }
        Ok(freed)
    }

    fn evict_global_inner(&self, bytes: i64, policy: &EvictPolicy) -> Result<i64> {
        let mut freed = 0i64;
        while freed < bytes {
            let src = match self.pick_global_source(policy)? {
                Some(x) => x,
                None => break,
            };
            let got = self.evict_from_source(&src, bytes - freed)?;
            if got == 0 {
                break;
            }
            freed += got;
        }
        Ok(freed)
    }

    // -- caps ----------------------------------------------------------------

    pub fn cap_state(&self, key: &str) -> CapState {
        let row: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT revoked, uses FROM caps WHERE key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        match row {
            Some((revoked, uses)) => CapState {
                revoked: revoked == 1,
                uses,
            },
            None => CapState::default(),
        }
    }

    pub fn revoke_cap(&mut self, key: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO caps (key, revoked, uses, updated_at) VALUES (?1, 1, 0, ?2)
             ON CONFLICT (key) DO UPDATE SET revoked = 1, updated_at = excluded.updated_at",
            params![key, now],
        )?;
        Ok(())
    }

    pub fn use_cap(&mut self, key: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO caps (key, revoked, uses, updated_at) VALUES (?1, 0, 1, ?2)
             ON CONFLICT (key) DO UPDATE SET uses = uses + 1, updated_at = excluded.updated_at",
            params![key, now],
        )?;
        Ok(())
    }

    // -- identity ------------------------------------------------------------

    pub fn identity_doc(&self, hash: &str) -> Result<Option<StoredIdentityDoc>> {
        self.conn
            .query_row(
                "SELECT hash, iss, ver, prev, merge, devices, iat, exp, received_at, jws
                 FROM identity_docs WHERE hash = ?1",
                params![hash],
                doc_from_row,
            )
            .optional()
    }

    pub fn identity_docs(&self, iss: &str) -> Result<Vec<StoredIdentityDoc>> {
        let mut st = self.conn.prepare(
            "SELECT hash, iss, ver, prev, merge, devices, iat, exp, received_at, jws
             FROM identity_docs WHERE iss = ?1 ORDER BY ver ASC",
        )?;
        let mapped = st.query_map(params![iss], doc_from_row)?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    /// False when the hash is already stored.
    pub fn put_identity_doc(&mut self, d: &StoredIdentityDoc) -> Result<bool> {
        let n = self.conn.execute(
            "INSERT OR IGNORE INTO identity_docs (hash, iss, ver, prev, merge, devices, iat, exp, received_at, jws)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                d.hash,
                d.iss,
                d.ver,
                d.prev,
                d.merge,
                encode_string_array(&d.devices),
                d.iat,
                d.exp,
                d.received_at,
                d.jws
            ],
        )?;
        Ok(n == 1)
    }

    pub fn delete_identity_docs(&mut self, hashes: &[String]) -> Result<()> {
        if hashes.is_empty() {
            return Ok(());
        }
        let hashes = hashes.to_vec();
        self.transaction(|s| {
            for h in &hashes {
                s.conn.execute(
                    "DELETE FROM identity_docs WHERE hash = ?1",
                    params![h],
                )?;
            }
            Ok(())
        })
    }

    pub fn delete_identity_docs_of(&mut self, iss: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM identity_docs WHERE iss = ?1",
            params![iss],
        )?;
        Ok(())
    }

    pub fn identity_index(&self, iss: &str) -> Result<Option<IdentityIndex>> {
        self.conn
            .query_row(
                "SELECT iss, head, head_ver, head_exp, tips, allowed, cap, left_at
                 FROM identity_index WHERE iss = ?1",
                params![iss],
                |r| {
                    let cap: Option<String> = r.get(6)?;
                    Ok(IdentityIndex {
                        iss: r.get(0)?,
                        head: r.get(1)?,
                        head_ver: r.get(2)?,
                        head_exp: r.get(3)?,
                        tips: decode_string_array(&r.get::<_, String>(4)?),
                        allowed: decode_string_array(&r.get::<_, String>(5)?),
                        cap: cap.map(|c| decode_string_array(&c)),
                        left_at: r.get(7)?,
                    })
                },
            )
            .optional()
    }

    pub fn put_identity_index(&mut self, idx: &IdentityIndex) -> Result<()> {
        let idx = idx.clone();
        self.transaction(|s| {
            let before: Vec<String> = {
                let mut st = s
                    .conn
                    .prepare("SELECT did FROM allowed_devices WHERE iss = ?1")?;
                let mapped = st.query_map(params![idx.iss], |r| r.get::<_, String>(0))?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            s.conn.execute(
                "DELETE FROM allowed_devices WHERE iss = ?1",
                params![idx.iss],
            )?;
            for did in &idx.allowed {
                s.conn.execute(
                    "INSERT OR IGNORE INTO allowed_devices (did, iss) VALUES (?1, ?2)",
                    params![did, idx.iss],
                )?;
            }
            s.conn.execute(
                "INSERT OR REPLACE INTO identity_index (iss, head, head_ver, head_exp, tips, allowed, cap, left_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    idx.iss,
                    idx.head,
                    idx.head_ver,
                    idx.head_exp,
                    encode_string_array(&idx.tips),
                    encode_string_array(&idx.allowed),
                    idx.cap.as_ref().map(|c| encode_string_array(c)),
                    idx.left_at
                ],
            )?;
            let mut all: Vec<String> = before;
            for d in &idx.allowed {
                if !all.contains(d) {
                    all.push(d.clone());
                }
            }
            for did in all {
                s.refresh_evictable(&did)?;
            }
            Ok(())
        })
    }

    pub fn delete_identity(&mut self, iss: &str) -> Result<()> {
        let iss = iss.to_string();
        self.transaction(|s| {
            let before: Vec<String> = {
                let mut st = s
                    .conn
                    .prepare("SELECT did FROM allowed_devices WHERE iss = ?1")?;
                let mapped = st.query_map(params![iss], |r| r.get::<_, String>(0))?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            s.conn.execute(
                "DELETE FROM identity_docs WHERE iss = ?1",
                params![iss],
            )?;
            s.conn.execute(
                "DELETE FROM identity_index WHERE iss = ?1",
                params![iss],
            )?;
            s.conn.execute(
                "DELETE FROM allowed_devices WHERE iss = ?1",
                params![iss],
            )?;
            s.conn.execute(
                "DELETE FROM identity_seen WHERE iss = ?1",
                params![iss],
            )?;
            for did in before {
                s.refresh_evictable(&did)?;
            }
            Ok(())
        })
    }

    // -- seen devices --------------------------------------------------------

    pub fn seen_devices(&self, iss: &str, since_ms: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT did FROM identity_seen WHERE iss = ?1 AND at >= ?2",
        )?;
        let mapped = st.query_map(params![iss, since_ms], |r| r.get::<_, String>(0))?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    pub fn add_seen(&mut self, iss: &str, dids: &[String], at: i64) -> Result<()> {
        if dids.is_empty() {
            return Ok(());
        }
        let (iss, dids) = (iss.to_string(), dids.to_vec());
        self.transaction(|s| {
            for d in &dids {
                s.conn.execute(
                    "INSERT OR REPLACE INTO identity_seen (iss, did, at) VALUES (?1, ?2, ?3)",
                    params![iss, d, at],
                )?;
            }
            s.conn.execute(
                "DELETE FROM identity_seen WHERE iss = ?1 AND did NOT IN
                   (SELECT did FROM identity_seen WHERE iss = ?1 ORDER BY at DESC, did LIMIT ?2)",
                params![iss, MAX_SEEN_PER_ISS],
            )?;
            Ok(())
        })
    }

    pub fn expired_identities(
        &self,
        head_exp_before_sec: i64,
        limit: i64,
    ) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT iss FROM identity_index WHERE left_at IS NULL AND head_exp < ?1 LIMIT ?2",
        )?;
        let mapped = st.query_map(params![head_exp_before_sec, limit], |r| {
            r.get::<_, String>(0)
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    pub fn stale_tombstones(&self, left_before: i64, limit: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT iss FROM identity_index WHERE left_at IS NOT NULL AND left_at < ?1 LIMIT ?2",
        )?;
        let mapped = st.query_map(params![left_before, limit], |r| {
            r.get::<_, String>(0)
        })?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    // -- invites (P4) --------------------------------------------------------

    fn iss_add(&mut self, iss: &str, d: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO invite_iss (iss, bytes) VALUES (?1, ?2)
             ON CONFLICT (iss) DO UPDATE SET bytes = bytes + excluded.bytes",
            params![iss, d],
        )?;
        if self.tx_depth > 0 {
            self.invite_delta += d;
        } else {
            self.invite_total += d;
        }
        if d < 0 {
            self.conn.execute(
                "DELETE FROM invite_iss WHERE iss = ?1 AND bytes <= 0",
                params![iss],
            )?;
        }
        Ok(())
    }

    /// False when `lid` is already held (never overwritten).
    pub fn put_invite(&mut self, i: &StoredInvite) -> Result<bool> {
        let i = i.clone();
        self.transaction(|s| {
            let n = s.conn.execute(
                "INSERT OR IGNORE INTO invites (lid, iss, blob, size, created_at, expires_at, src)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![i.lid, i.iss, i.blob, i.size, i.created_at, i.expires_at, i.src],
            )?;
            let ok = n == 1;
            if ok {
                s.iss_add(&i.iss, i.size)?;
            }
            Ok(ok)
        })
    }

    /// Deletes and returns the live entry for `lid` (single use); expired
    /// entries are deleted and not returned.
    pub fn take_invite(&mut self, lid: &str, now: i64) -> Result<Option<StoredInvite>> {
        let lid = lid.to_string();
        self.transaction(|s| {
            let row: Option<StoredInvite> = s
                .conn
                .query_row(
                    "SELECT lid, iss, blob, size, created_at, expires_at, src FROM invites WHERE lid = ?1",
                    params![lid],
                    |r| {
                        Ok(StoredInvite {
                            lid: r.get(0)?,
                            iss: r.get(1)?,
                            blob: r.get(2)?,
                            size: r.get(3)?,
                            created_at: r.get(4)?,
                            expires_at: r.get(5)?,
                            src: r.get(6)?,
                        })
                    },
                )
                .optional()?;
            let inv = match row {
                Some(x) => x,
                None => return Ok(None),
            };
            s.conn.execute("DELETE FROM invites WHERE lid = ?1", params![lid])?;
            s.iss_add(&inv.iss.clone(), -inv.size)?;
            Ok(if inv.expires_at > now { Some(inv) } else { None })
        })
    }

    /// Deletes `lid` only if `iss` put it; true when something was deleted.
    pub fn delete_invite(&mut self, lid: &str, iss: &str) -> Result<bool> {
        let (lid, iss) = (lid.to_string(), iss.to_string());
        self.transaction(|s| {
            let size: Option<i64> = s
                .conn
                .query_row(
                    "SELECT size FROM invites WHERE lid = ?1 AND iss = ?2",
                    params![lid, iss],
                    |r| r.get(0),
                )
                .optional()?;
            let size = match size {
                Some(x) => x,
                None => return Ok(false),
            };
            s.conn.execute(
                "DELETE FROM invites WHERE lid = ?1 AND iss = ?2",
                params![lid, iss],
            )?;
            s.iss_add(&iss, -size)?;
            Ok(true)
        })
    }

    /// The live lids `iss` holds, oldest first.
    pub fn invites_of(&self, iss: &str, now: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT lid FROM invites WHERE iss = ?1 AND expires_at > ?2 ORDER BY created_at, lid",
        )?;
        let mapped = st.query_map(params![iss, now], |r| r.get::<_, String>(0))?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    pub fn evicted_invites_of(&self, iss: &str, now: i64) -> Result<Vec<String>> {
        let mut st = self.conn.prepare(
            "SELECT lid FROM invite_evicted WHERE iss = ?1 AND expires_at > ?2",
        )?;
        let mapped = st.query_map(params![iss, now], |r| r.get::<_, String>(0))?;
        let mut v = Vec::new();
        for m in mapped {
            v.push(m?);
        }
        Ok(v)
    }

    pub fn invite_bytes_of_iss(&self, iss: &str) -> i64 {
        self.conn
            .query_row(
                "SELECT bytes FROM invite_iss WHERE iss = ?1",
                params![iss],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
            .unwrap_or(0)
    }

    pub fn invite_bytes(&self) -> i64 {
        self.invite_total
    }

    pub fn invite_bytes_of_src(&self, src: &str) -> Result<i64> {
        self.conn.query_row(
            "SELECT coalesce(sum(size), 0) FROM invites WHERE src = ?1",
            params![src],
            |r| r.get(0),
        )
    }

    /// Frees at least `bytes` of invite storage: already-expired invites
    /// first (when `now` is given), then the largest holder's newest,
    /// each leaving an `evicted` tombstone.
    pub fn evict_invites(&mut self, bytes: i64, now: Option<i64>) -> Result<i64> {
        self.transaction(|s| {
            let mut freed = 0i64;
            if let Some(now) = now {
                while freed < bytes {
                    let row: Option<(String, String, i64)> = s
                        .conn
                        .query_row(
                            "SELECT lid, iss, size FROM invites WHERE expires_at <= ?1
                             ORDER BY expires_at, lid LIMIT 1",
                            params![now],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                        )
                        .optional()?;
                    let (lid, iss, size) = match row {
                        Some(x) => x,
                        None => break,
                    };
                    s.conn
                        .execute("DELETE FROM invites WHERE lid = ?1", params![lid])?;
                    s.iss_add(&iss, -size)?;
                    freed += size;
                }
            }
            while freed < bytes {
                let top: Option<String> = s
                    .conn
                    .query_row(
                        "SELECT iss FROM invite_iss ORDER BY bytes DESC, iss LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                let top = match top {
                    Some(t) => t,
                    None => break,
                };
                let newest: Option<(String, i64, i64)> = s
                    .conn
                    .query_row(
                        "SELECT lid, size, expires_at FROM invites WHERE iss = ?1
                         ORDER BY created_at DESC, lid DESC LIMIT 1",
                        params![top],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let (lid, size, expires_at) = match newest {
                    Some(x) => x,
                    None => {
                        // Stale counter: drop it and go on (upstream's guard).
                        let stale = s.invite_bytes_of_iss(&top);
                        s.iss_add(&top, -stale)?;
                        continue;
                    }
                };
                s.conn
                    .execute("DELETE FROM invites WHERE lid = ?1", params![lid])?;
                s.iss_add(&top, -size)?;
                s.conn.execute(
                    "INSERT OR REPLACE INTO invite_evicted (lid, iss, expires_at) VALUES (?1, ?2, ?3)",
                    params![lid, top, expires_at],
                )?;
                freed += size;
            }
            Ok(freed)
        })
    }

    pub fn sweep_invites(&mut self, now: i64, limit: i64) -> Result<(i64, i64)> {
        self.transaction(|s| {
            let rows: Vec<(String, String, i64)> = {
                let mut st = s.conn.prepare(
                    "SELECT lid, iss, size FROM invites WHERE expires_at <= ?1
                     ORDER BY expires_at, lid LIMIT ?2",
                )?;
                let mapped = st.query_map(params![now, limit], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            for (lid, iss, size) in &rows {
                s.conn
                    .execute("DELETE FROM invites WHERE lid = ?1", params![lid])?;
                s.iss_add(iss, -*size)?;
            }
            let evicted = s.conn.execute(
                "DELETE FROM invite_evicted WHERE rowid IN
                   (SELECT rowid FROM invite_evicted WHERE expires_at <= ?1 ORDER BY expires_at LIMIT ?2)",
                params![now, limit],
            )? as i64;
            Ok((rows.len() as i64, evicted))
        })
    }

    // -- sweep ---------------------------------------------------------------

    /// Deletes at most `limit` expired rows from each of caps, identity
    /// versions and devices. Envelopes expire separately (expire_batch).
    pub fn sweep(&mut self, c: SweepCutoffs, limit: i64) -> Result<SweepResult> {
        self.transaction(|s| {
            let caps = s.conn.execute(
                "DELETE FROM caps WHERE rowid IN (SELECT rowid FROM caps WHERE updated_at < ?1 LIMIT ?2)",
                params![c.caps_before, limit],
            )? as i64;
            // Non-tip versions received before the cutoff that are
            // referenced as prev/merge by another held version; their
            // dids outside the allowlist are remembered first (R4-M1).
            let cand: Vec<(String, String, String)> = {
                let mut st = s.conn.prepare(
                    "SELECT d.hash, d.iss, d.devices FROM identity_docs d WHERE d.received_at < ?1 AND (
                       EXISTS (SELECT 1 FROM identity_docs x WHERE x.prev = d.hash)
                       OR EXISTS (SELECT 1 FROM identity_docs x WHERE x.merge = d.hash))
                     LIMIT ?2",
                )?;
                let mapped = st.query_map(params![c.identity_versions_before, limit], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })?;
                let mut v = Vec::new();
                for m in mapped {
                    v.push(m?);
                }
                v
            };
            if let Some(now_ms) = c.now_ms {
                let mut by_iss: HashMap<String, Vec<String>> = HashMap::new();
                for (_, iss, devices_json) in &cand {
                    by_iss
                        .entry(iss.clone())
                        .or_default()
                        .extend(decode_string_array(devices_json));
                }
                for (iss, dids) in by_iss {
                    let allowed: Vec<String> = {
                        let mut st = s
                            .conn
                            .prepare("SELECT did FROM allowed_devices WHERE iss = ?1")?;
                        let mapped =
                            st.query_map(params![iss], |r| r.get::<_, String>(0))?;
                        let mut v = Vec::new();
                        for m in mapped {
                            v.push(m?);
                        }
                        v
                    };
                    let gone: Vec<String> = dids
                        .into_iter()
                        .filter(|d| !allowed.contains(d))
                        .collect();
                    if !gone.is_empty() {
                        s.add_seen(&iss, &gone, now_ms)?;
                    }
                }
            }
            let mut docs_deleted = 0i64;
            for (hash, _, _) in &cand {
                docs_deleted += s.conn.execute(
                    "DELETE FROM identity_docs WHERE hash = ?1",
                    params![hash],
                )? as i64;
            }
            let seen = match c.seen_before {
                Some(before) => Some(
                    s.conn.execute(
                        "DELETE FROM identity_seen WHERE rowid IN (SELECT rowid FROM identity_seen WHERE at < ?1 LIMIT ?2)",
                        params![before, limit],
                    )? as i64,
                ),
                None => None,
            };
            let devices = s.conn.execute(
                "DELETE FROM devices WHERE rowid IN (SELECT rowid FROM devices WHERE last_seen < ?1 LIMIT ?2)",
                params![c.devices_before, limit],
            )? as i64;
            Ok(SweepResult {
                caps,
                identity_docs: docs_deleted,
                devices,
                seen,
            })
        })
    }
}

impl RelayLimits {
    /// Upstream DEFAULT_LIMITS (config.ts): 4 GiB target / 5 GiB hard,
    /// 256 MiB per recipient, 512 MiB per source, mailbox 10,000 / 64 MiB.
    pub fn upstream_defaults() -> Self {
        const MIB: i64 = 1024 * 1024;
        RelayLimits {
            source_max_bytes: 512 * MIB,
            recipient_max_bytes: 256 * MIB,
            store_max_bytes: 4 * 1024 * MIB,
            store_hard_max_bytes: 5 * 1024 * MIB,
            mailbox_caps: MailboxCaps {
                max_envelopes: 10_000,
                max_bytes: 64 * MIB,
            },
        }
    }
}

fn doc_from_row(r: &rusqlite::Row) -> rusqlite::Result<StoredIdentityDoc> {
    Ok(StoredIdentityDoc {
        hash: r.get(0)?,
        iss: r.get(1)?,
        ver: r.get(2)?,
        prev: r.get(3)?,
        merge: r.get(4)?,
        devices: decode_string_array(&r.get::<_, String>(5)?),
        iat: r.get(6)?,
        exp: r.get(7)?,
        received_at: r.get(8)?,
        jws: r.get(9)?,
    })
}
