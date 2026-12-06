//! p2p-docstore — the shared `DocBackend` persistence seam of the
//! Peer2Peer trust stores.
//!
//! Upstream: ix-infrastructure/Peer2Peer @ cddb2472 (Apache-2.0,
//! Copyright 2026 Ix Infrastructure Inc.) — `packages/core/src/docbackend.ts`
//! (29 lines) and `packages/core/src/filebackend.ts` (321 lines). One
//! backend pair serves BOTH the v2 store (`FileTrustStore`, default dir
//! `~/.ix/p2p`) and the v3 store (`FileTrustStoreV3`, default dir
//! `~/.p2p/v3`, reusing the v2 file backend). Ported once, here.
//!
//! The seam stores and locks JSON documents. It does NO cryptography:
//! identity documents are stored as opaque records; signature/chain
//! verification belongs to `p2p-wire` (OPERATION IX layering — the store
//! layer upstream likewise states "the store does no cryptography").
//!
//! ## The lock protocol is behaviour, not detail
//!
//! Cross-process replay admission depends on it (upstream
//! `truststore.test.ts`: two stores on one directory admit a replay
//! exactly once between them), so `FileDocBackend::with_lock` reproduces
//! upstream's semantics exactly:
//!
//! - The lock is a `.lock` file in the store directory holding
//!   `{pid, host, token}` JSON.
//! - The lock **appears with its content**: the body is written to a temp
//!   file that is hard-linked into place (a link never replaces an
//!   existing file), so the lock is never observed empty. On filesystems
//!   without hard links (errno in {EPERM, ENOTSUP, EOPNOTSUPP, ENOSYS,
//!   EXDEV, EMLINK, EISDIR}) it falls back to an exclusive create +
//!   write of the body in the same operation (upstream's COPYFILE_EXCL
//!   path). Created empty and then written, a lock left by an exited
//!   process held every p2p process of the home for LOCK_STALE_MS —
//!   upstream's stated reason for this design.
//! - An NFS retransmit can answer EEXIST for a create that actually
//!   landed: if the lock's content equals our body, the lock is ours.
//! - The holder refreshes the lock's mtime every `refresh_ms`
//!   (upstream 5 s), after checking the token is still ours.
//! - A lock is stale iff: its body parses, its host is this host, and
//!   its pid is dead — OR, when the pid can't be checked (another host,
//!   or unreadable/unparseable content, including an empty lock from an
//!   older client), its mtime is older than `stale_ms` (upstream 30 s).
//! - Breaking is serialised on a second lock (`.lock.break`): the
//!   candidate lock is re-read and re-judged under the break lock before
//!   removal (and only removed if its content is unchanged since the
//!   peek), so a lock acquired after another breaker removed the dead
//!   one is never broken by mistake. A dead breaker's marker is itself
//!   cleared by the staleness rule.
//! - Release removes the lock only if it still carries our token.
//! - Acquisition waits up to `timeout_ms` (upstream 10 s) with
//!   exponential backoff `min(5 * 2^attempt, 50)` ms, then fails.
//!
//! Document writes are atomic: temp file (0600) + fsync + rename +
//! directory fsync, under a 0700 directory; failed writes remove their
//! temp file. Reads return `None` on ENOENT only.
//!
//! ## Divergences (host concerns, named)
//!
//! - Upstream is async (Node promises); this port is synchronous. The
//!   lock refresh runs on a dedicated thread instead of `setInterval`.
//!   Semantics (cadence, judgements, ordering) are unchanged.
//! - Upstream's `onLock` / `onLockWait` diagnostic callbacks are not
//!   ported; nothing upstream depends on them for correctness.
//! - Pid liveness: upstream is `kill(pid, 0)` with EPERM counting as
//!   alive. This port checks `/proc/<pid>` existence, which on Linux
//!   gives the same answer for the same cases (a live process owned by
//!   another user still has a `/proc` entry, just as it answers EPERM).
//! - The lock is not re-entrant, exactly as upstream (a nested
//!   `with_lock` on the same directory waits and times out).
//! - The crate has **zero external dependencies** (the JSON layer is
//!   `crate::json`): no build scripts, nothing to break under it.

pub mod json;

pub use json::Value;

use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub type Result<T> = io::Result<T>;

/// Upstream LOCK_TIMEOUT_MS.
pub const LOCK_TIMEOUT_MS: u64 = 10_000;
/// Upstream LOCK_STALE_MS.
pub const LOCK_STALE_MS: u64 = 30_000;
/// Upstream LOCK_REFRESH_MS.
pub const LOCK_REFRESH_MS: u64 = 5_000;
/// Upstream DIR_MODE.
pub const DIR_MODE: u32 = 0o700;
/// Upstream FILE_MODE.
pub const FILE_MODE: u32 = 0o600;

// Linux errno values used by the lock protocol (x86_64/aarch64 generic).
const EPERM: i32 = 1;
const EEXIST: i32 = 17;
const EXDEV: i32 = 18;
const EISDIR: i32 = 21;
const EMLINK: i32 = 31;
const ENOSYS: i32 = 38;
const EOPNOTSUPP: i32 = 95;
#[allow(dead_code)]
const ENOTSUP: i32 = EOPNOTSUPP; // identical value on Linux

// ---------------------------------------------------------------------------
// The seam

/// A key/value backend of JSON documents (upstream `DocBackend`).
///
/// `with_lock` runs the closure holding a lock shared with other
/// processes using the same store, if the backend has one; the default
/// (upstream: the method is optional) just runs the closure.
pub trait DocBackend {
    fn read(&self, name: &str) -> Result<Option<Value>>;
    fn write(&self, name: &str, value: &Value) -> Result<()>;
    /// Deletes a document (nothing when it doesn't exist).
    fn remove(&self, name: &str) -> Result<()>;
    /// Runs `f` holding the cross-process lock, if any.
    fn with_lock<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        f()
    }
    /// Read-modify-write under the lock — the shape of every upstream
    /// store `mutate`: the read and the write happen inside one locked
    /// section, so two processes can never interleave a mutation.
    fn mutate<T>(
        &self,
        name: &str,
        f: impl FnOnce(Option<Value>) -> Result<(Option<Value>, T)>,
    ) -> Result<T> {
        self.with_lock(|| {
            let cur = self.read(name)?;
            let (next, out) = f(cur)?;
            if let Some(v) = next {
                self.write(name, &v)?;
            }
            Ok(out)
        })
    }
}

/// In-memory backend: deep-copies through JSON so callers can't alias
/// state (upstream `MemoryDocBackend`).
#[derive(Default)]
pub struct MemoryDocBackend {
    docs: Mutex<HashMap<String, String>>,
}

impl MemoryDocBackend {
    pub fn new() -> Self {
        Self::default()
    }
}

impl DocBackend for MemoryDocBackend {
    fn read(&self, name: &str) -> Result<Option<Value>> {
        let docs = self.docs.lock().unwrap();
        match docs.get(name) {
            None => Ok(None),
            Some(s) => Ok(Some(
                Value::from_json_str(s).expect("stored JSON always parses"),
            )),
        }
    }
    fn write(&self, name: &str, value: &Value) -> Result<()> {
        self.docs
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_json_string());
        Ok(())
    }
    fn remove(&self, name: &str) -> Result<()> {
        self.docs.lock().unwrap().remove(name);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// FileDocBackend

#[derive(Debug, Clone, Copy)]
pub struct LockOptions {
    /// How long to wait for the lock before failing.
    pub timeout_ms: u64,
    /// Age after which a lock whose holder can't be checked is broken.
    pub stale_ms: u64,
    /// How often a holder refreshes the lock's mtime.
    pub refresh_ms: u64,
}

impl Default for LockOptions {
    fn default() -> Self {
        Self {
            timeout_ms: LOCK_TIMEOUT_MS,
            stale_ms: LOCK_STALE_MS,
            refresh_ms: LOCK_REFRESH_MS,
        }
    }
}

/// One `<name>.json` per document under `dir` (upstream `FileDocBackend`).
pub struct FileDocBackend {
    dir: PathBuf,
    lock_opts: LockOptions,
    ready: Mutex<bool>,
}

impl FileDocBackend {
    pub fn new(dir: impl AsRef<Path>) -> Self {
        Self::with_lock_options(dir, LockOptions::default())
    }

    pub fn with_lock_options(dir: impl AsRef<Path>, lock_opts: LockOptions) -> Self {
        Self {
            dir: dir.as_ref().to_path_buf(),
            lock_opts,
            ready: Mutex::new(false),
        }
    }

    /// Upstream `defaultTrustDir()`: `~/.ix/p2p` (the v2 default; the v3
    /// store passes `~/.p2p/v3` explicitly).
    pub fn default_trust_dir() -> PathBuf {
        home_dir().join(".ix").join("p2p")
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn ensure_dir(&self) -> Result<()> {
        let mut ready = self.ready.lock().unwrap();
        if *ready {
            return Ok(());
        }
        fs::create_dir_all(&self.dir)?;
        // Created 0700, and tightened to 0700 if it already existed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.dir, fs::Permissions::from_mode(DIR_MODE))?;
        }
        *ready = true;
        Ok(())
    }

    fn doc_path(&self, name: &str) -> PathBuf {
        self.dir.join(format!("{name}.json"))
    }

    /// Is the lock whose content is `raw` and mtime `mtime` held by
    /// someone gone? (Upstream `isStale`, verbatim rule.)
    fn is_stale(&self, raw: &str, mtime: SystemTime) -> bool {
        if let Some(held) = parse_lock(raw) {
            if held.host == hostname() {
                return !pid_alive(held.pid);
            }
        }
        let age_ms = SystemTime::now()
            .duration_since(mtime)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        age_ms > self.lock_opts.stale_ms
    }

    /// Breaks `lock` if its holder is gone; true when the caller should
    /// retry at once. Breakers serialise on `.lock.break` and re-check
    /// the lock under it before removal.
    fn break_if_stale(&self, lock: &Path) -> Result<bool> {
        let peek = match stat_read(lock) {
            Some(p) => p,
            None => return Ok(true), // released meanwhile
        };
        if !self.is_stale(&peek.0, peek.1) {
            return Ok(false);
        }
        let breaker = breaker_path(lock);
        let body = lock_body_json(std::process::id(), "break");
        let mut creator = LockCreator::new(&breaker, body);
        if let Err(e) = creator.create() {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(e);
            }
            // Another breaker is at work. If it died mid-break, clear
            // its marker.
            if let Some(b) = stat_read(&breaker) {
                if self.is_stale(&b.0, b.1) {
                    let _ = fs::remove_file(&breaker);
                }
            }
            return Ok(false);
        }
        let out = (|| -> Result<bool> {
            if let Some(now) = stat_read(lock) {
                if now.0 == peek.0 && self.is_stale(&now.0, now.1) {
                    let _ = fs::remove_file(lock);
                }
            }
            Ok(true)
        })();
        let _ = fs::remove_file(&breaker);
        out
    }

    fn acquire(&self, lock: &Path, body: &str) -> Result<String> {
        let token = parse_lock(body)
            .map(|b| b.token)
            .expect("our own lock body parses");
        let start = std::time::Instant::now();
        let deadline = start + Duration::from_millis(self.lock_opts.timeout_ms);
        let mut attempt: u32 = 0;
        let mut creator = LockCreator::new(lock, body.to_string());
        loop {
            match creator.create() {
                Ok(()) => return Ok(token),
                Err(e) => {
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                    if self.break_if_stale(lock)? {
                        continue;
                    }
                    if std::time::Instant::now() > deadline {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            format!("trust store {} is locked", self.dir.display()),
                        ));
                    }
                    let wait = (5u64 << attempt.min(10)).min(50);
                    std::thread::sleep(Duration::from_millis(wait));
                    attempt += 1;
                }
            }
        }
    }
}

impl DocBackend for FileDocBackend {
    fn read(&self, name: &str) -> Result<Option<Value>> {
        let text = match fs::read_to_string(self.doc_path(name)) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let v = Value::from_json_str(&text)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        Ok(Some(v))
    }

    fn write(&self, name: &str, value: &Value) -> Result<()> {
        self.ensure_dir()?;
        let target = self.doc_path(name);
        let tmp = self.dir.join(format!(
            ".{name}.json.{}.{}.tmp",
            std::process::id(),
            rand_token(6)
        ));
        let body = value.to_json_string();
        let write_tmp = (|| -> Result<()> {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(FILE_MODE);
            }
            let mut fh = opts.open(&tmp)?;
            fh.write_all(body.as_bytes())?;
            fh.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_tmp {
            // A failed write must not leave its temp file behind.
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        if let Err(e) = fs::rename(&tmp, &target) {
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        // Make the rename itself durable. Some platforms can't fsync a
        // directory; the data file itself is synced.
        if let Ok(dh) = File::open(&self.dir) {
            let _ = dh.sync_all();
        }
        Ok(())
    }

    fn remove(&self, name: &str) -> Result<()> {
        match fs::remove_file(self.doc_path(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn with_lock<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<T> {
        self.ensure_dir()?;
        let lock = self.dir.join(".lock");
        let token = rand_token(16);
        let body = lock_body_json_with_token(std::process::id(), &token);
        let token = self.acquire(&lock, &body)?;

        // Holder refresh: every refresh_ms, if the lock still carries
        // our token, refresh its mtime so a live holder's lock never
        // looks old.
        let stop = Arc::new(AtomicBool::new(false));
        let refresher = {
            let stop = Arc::clone(&stop);
            let lock = lock.clone();
            let token = token.clone();
            let refresh = Duration::from_millis(self.lock_opts.refresh_ms.max(1));
            std::thread::spawn(move || {
                while !stop.load(Ordering::SeqCst) {
                    std::thread::sleep(refresh);
                    if stop.load(Ordering::SeqCst) {
                        break;
                    }
                    if read_lock(&lock).map(|b| b.token == token).unwrap_or(false) {
                        if let Ok(fh) = OpenOptions::new().write(true).open(&lock) {
                            let _ = fh.set_modified(SystemTime::now());
                        }
                    }
                }
            })
        };

        let out = f();

        stop.store(true, Ordering::SeqCst);
        let _ = refresher.join();
        // Release removes the lock only if it still carries our token.
        if read_lock(&lock).map(|b| b.token == token).unwrap_or(false) {
            let _ = fs::remove_file(&lock);
        }
        out
    }
}

// ---------------------------------------------------------------------------
// Lock creation: the lock appears with its content.

/// Link errors that mean "no hard links here" (some network
/// filesystems; FAT and exFAT, where Windows reports EISDIR): copy the
/// lock into place instead. Upstream `NO_LINKS`, by errno.
fn no_links(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(EPERM) | Some(EOPNOTSUPP) | Some(ENOSYS) | Some(EXDEV) | Some(EMLINK)
            | Some(EISDIR)
    )
}

fn is_eexist(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists || e.raw_os_error() == Some(EEXIST)
}

/// Creates `lock` holding `body`, or fails with AlreadyExists
/// (upstream `LockCreator`).
struct LockCreator {
    lock: PathBuf,
    body: String,
    links: bool,
}

impl LockCreator {
    fn new(lock: &Path, body: String) -> Self {
        Self {
            lock: lock.to_path_buf(),
            body,
            links: true,
        }
    }

    /// The lock holds our body (our token): on NFS a retransmitted link
    /// or create can succeed on the server and still answer EEXIST, and
    /// then the lock is ours.
    fn ours(&self) -> bool {
        fs::read_to_string(&self.lock)
            .map(|s| s == self.body)
            .unwrap_or(false)
    }

    fn create(&mut self) -> Result<()> {
        if self.links {
            // Held (the usual case while waiting): EEXIST without
            // touching the disk.
            if self.lock.symlink_metadata().is_ok() {
                return Err(io::Error::from(io::ErrorKind::AlreadyExists));
            }
            let tmp = tmp_path_for(&self.lock);
            let attempt = (|| -> Result<()> {
                write_new_file(&tmp, &self.body)?;
                fs::hard_link(&tmp, &self.lock).map_err(|e| {
                    if is_eexist(&e) {
                        io::Error::from(io::ErrorKind::AlreadyExists)
                    } else {
                        e
                    }
                })
            })();
            let _ = fs::remove_file(&tmp);
            match attempt {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if e.kind() == io::ErrorKind::AlreadyExists && self.ours() {
                        return Ok(());
                    }
                    if !no_links(&e) {
                        return Err(e);
                    }
                    self.links = false;
                }
            }
        }
        // No hard links: the body is still in place when the lock
        // appears. An exclusive create writes the body in the same
        // operation (upstream COPYFILE_EXCL path).
        let tmp = tmp_path_for(&self.lock);
        let attempt = (|| -> Result<()> {
            write_new_file(&tmp, &self.body)?;
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(FILE_MODE);
            }
            let mut fh = opts.open(&self.lock)?;
            fh.write_all(self.body.as_bytes())?;
            Ok(())
        })();
        let _ = fs::remove_file(&tmp);
        match attempt {
            Ok(()) => Ok(()),
            Err(e) => {
                if is_eexist(&e) && self.ours() {
                    return Ok(());
                }
                if is_eexist(&e) {
                    return Err(io::Error::from(io::ErrorKind::AlreadyExists));
                }
                Err(e)
            }
        }
    }
}

fn write_new_file(path: &Path, body: &str) -> Result<()> {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(FILE_MODE);
    }
    let mut fh = opts.open(path)?;
    fh.write_all(body.as_bytes())?;
    Ok(())
}

fn tmp_path_for(lock: &Path) -> PathBuf {
    let mut s = lock.as_os_str().to_owned();
    s.push(format!(".{}.{}.tmp", std::process::id(), rand_token(6)));
    PathBuf::from(s)
}

fn breaker_path(lock: &Path) -> PathBuf {
    let mut s = lock.as_os_str().to_owned();
    s.push(".break");
    PathBuf::from(s)
}

// ---------------------------------------------------------------------------
// Lock body helpers

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockBody {
    pub pid: u32,
    pub host: String,
    pub token: String,
}

fn lock_body_json(pid: u32, token: &str) -> String {
    Value::Object(vec![
        ("pid".to_string(), Value::Int(pid as i64)),
        ("host".to_string(), Value::Str(hostname())),
        ("token".to_string(), Value::Str(token.to_string())),
    ])
    .to_json_string()
}

fn lock_body_json_with_token(pid: u32, token: &str) -> String {
    lock_body_json(pid, token)
}

/// Upstream `parseLock`: all three fields, correctly typed, or nothing.
pub fn parse_lock(raw: &str) -> Option<LockBody> {
    let v = Value::from_json_str(raw).ok()?;
    let pid = v.get("pid")?.as_u64()?;
    let host = v.get("host")?.as_str()?;
    let token = v.get("token")?.as_str()?;
    Some(LockBody {
        pid: pid as u32,
        host: host.to_string(),
        token: token.to_string(),
    })
}

pub fn read_lock(lock: &Path) -> Option<LockBody> {
    parse_lock(&fs::read_to_string(lock).ok()?)
}

/// (content, mtime) or nothing when the file can't be read/stated.
fn stat_read(path: &Path) -> Option<(String, SystemTime)> {
    let raw = fs::read_to_string(path).ok()?;
    let mtime = fs::metadata(path).ok()?.modified().ok()?;
    Some((raw, mtime))
}

/// Upstream `pidAlive` (`kill(pid, 0)`, EPERM = alive), answered on
/// Linux by `/proc/<pid>` existence — see the crate-level divergence
/// note.
pub fn pid_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

pub fn hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.is_empty() {
            return h;
        }
    }
    if let Ok(mut f) = File::open("/proc/sys/kernel/hostname") {
        let mut s = String::new();
        if f.read_to_string(&mut s).is_ok() {
            let s = s.trim().to_string();
            if !s.is_empty() {
                return s;
            }
        }
    }
    "unknown".to_string()
}

pub fn home_dir() -> PathBuf {
    std::env::var("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("/"))
}

/// Random token, base64url without padding (upstream `b64uEncode`
/// over random bytes), sourced from the OS CSPRNG.
pub fn rand_token(nbytes: usize) -> String {
    let mut buf = vec![0u8; nbytes];
    fill_random(&mut buf);
    b64u_encode(&buf)
}

fn fill_random(buf: &mut [u8]) {
    if let Ok(mut f) = File::open("/dev/urandom") {
        if f.read_exact(buf).is_ok() {
            return;
        }
    }
    // Last resort (never expected): time/pid mixing. Only ever used
    // for temp-file suffixes if the CSPRNG is unreachable.
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
        ^ ((std::process::id() as u128) << 64);
    for (i, b) in buf.iter_mut().enumerate() {
        *b = (seed >> ((i % 16) * 8)) as u8 ^ (i as u8).wrapping_mul(0x9e);
    }
}

const B64U: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64u_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64U[(n >> 18) as usize & 63] as char);
        out.push(B64U[(n >> 12) as usize & 63] as char);
        if chunk.len() > 1 {
            out.push(B64U[(n >> 6) as usize & 63] as char);
        }
        if chunk.len() > 2 {
            out.push(B64U[n as usize & 63] as char);
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Seam-level stores: identity documents + replay admission.
//
// These carry the storage behaviours of the trust stores at the seam
// level only: documents are opaque JSON records, index maintenance is
// bookkeeping over stored fields, and NO cryptographic verification
// happens here (that is p2p-wire's layer, exactly as upstream's stores
// store only what was verified before it was written).

/// Document name of the v3 identity-document collection. The `v3-`
/// prefix lets a v3 store share a directory with a v2 one (upstream).
pub const IDENTITIES_DOC: &str = "v3-identities";
/// Document name of the seam-maintained identity index.
pub const IDENTITY_INDEX_DOC: &str = "v3-identity-index";
/// Document name of the replay-admission record.
pub const REPLAY_DOC: &str = "v3-replay";

/// One stored identity-document version, as an opaque record. `jws` is
/// the signed document; `hash` its jwsHash; `prev`/`merge` its chain
/// links; `devices` the device ids the document lists. All fields are
/// carried, never interpreted cryptographically, by this layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityDocRecord {
    pub hash: String,
    pub iss: String,
    pub ver: u64,
    pub prev: Option<String>,
    pub merge: Option<String>,
    pub devices: Vec<String>,
    pub jws: String,
}

impl IdentityDocRecord {
    fn to_json(&self) -> Value {
        let opt = |o: &Option<String>| match o {
            Some(s) => Value::Str(s.clone()),
            None => Value::Null,
        };
        Value::Object(vec![
            ("hash".to_string(), Value::Str(self.hash.clone())),
            ("iss".to_string(), Value::Str(self.iss.clone())),
            ("ver".to_string(), Value::from(self.ver)),
            ("prev".to_string(), opt(&self.prev)),
            ("merge".to_string(), opt(&self.merge)),
            ("devices".to_string(), Value::from(self.devices.clone())),
            ("jws".to_string(), Value::Str(self.jws.clone())),
        ])
    }
    fn from_json(v: &Value) -> Option<Self> {
        Some(Self {
            hash: v.get("hash")?.as_str()?.to_string(),
            iss: v.get("iss")?.as_str()?.to_string(),
            ver: v.get("ver")?.as_u64()?,
            prev: v.get("prev").and_then(|x| x.as_str()).map(str::to_string),
            merge: v.get("merge").and_then(|x| x.as_str()).map(str::to_string),
            devices: v
                .get("devices")?
                .as_array()?
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            jws: v.get("jws")?.as_str()?.to_string(),
        })
    }
}

/// The maintained index entry for one issuer: head (highest version),
/// tips (hashes no other stored version builds on), and the allowed
/// device set (the head's listed devices — upstream derives the
/// allowlist from the evaluated chain in p2p-wire's layer; the seam
/// records the head's set as the index's bookkeeping value).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityIndexEntry {
    pub head: String,
    pub head_ver: u64,
    pub tips: Vec<String>,
    pub allowed: Vec<String>,
}

/// Identity-document storage over any `DocBackend`. Every mutation is
/// a locked read-modify-write, so two processes sharing a directory
/// maintain one consistent collection + index.
pub struct IdentityDocStore<'a, B: DocBackend> {
    backend: &'a B,
}

impl<'a, B: DocBackend> IdentityDocStore<'a, B> {
    pub fn new(backend: &'a B) -> Self {
        Self { backend }
    }

    fn records_of(cur: &Option<Value>, iss: &str) -> Vec<IdentityDocRecord> {
        cur.as_ref()
            .and_then(|v| v.get(iss))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(IdentityDocRecord::from_json).collect())
            .unwrap_or_default()
    }

    fn index_entry(records: &[IdentityDocRecord]) -> Option<IdentityIndexEntry> {
        let head = records.iter().max_by_key(|r| r.ver)?;
        let mut referenced: Vec<&str> = Vec::new();
        for r in records {
            if let Some(p) = &r.prev {
                referenced.push(p);
            }
            if let Some(m) = &r.merge {
                referenced.push(m);
            }
        }
        let mut tips: Vec<String> = records
            .iter()
            .filter(|r| !referenced.contains(&r.hash.as_str()))
            .map(|r| r.hash.clone())
            .collect();
        tips.sort();
        Some(IdentityIndexEntry {
            head: head.hash.clone(),
            head_ver: head.ver,
            tips,
            allowed: head.devices.clone(),
        })
    }

    /// Stores a document version (idempotent by hash: re-putting the
    /// same hash changes nothing) and maintains the index in the same
    /// locked section.
    pub fn put(&self, rec: &IdentityDocRecord) -> Result<()> {
        let rec = rec.clone();
        self.backend.with_lock(|| {
            let mut docs = self
                .backend
                .read(IDENTITIES_DOC)?
                .unwrap_or_else(Value::object);
            let mut records = Self::records_of(&Some(docs.clone()), &rec.iss);
            if !records.iter().any(|r| r.hash == rec.hash) {
                records.push(rec.clone());
                records.sort_by_key(|r| r.ver);
                docs.insert(
                    &rec.iss,
                    Value::Array(records.iter().map(|r| r.to_json()).collect()),
                );
                self.backend.write(IDENTITIES_DOC, &docs)?;
            }
            // Index maintenance over the (possibly unchanged) records.
            let records = Self::records_of(&Some(docs), &rec.iss);
            if let Some(entry) = Self::index_entry(&records) {
                let mut index = self
                    .backend
                    .read(IDENTITY_INDEX_DOC)?
                    .unwrap_or_else(Value::object);
                index.insert(
                    &rec.iss,
                    Value::Object(vec![
                        ("head".to_string(), Value::Str(entry.head)),
                        ("head_ver".to_string(), Value::from(entry.head_ver)),
                        ("tips".to_string(), Value::from(entry.tips)),
                        ("allowed".to_string(), Value::from(entry.allowed)),
                    ]),
                );
                self.backend.write(IDENTITY_INDEX_DOC, &index)?;
            }
            Ok(())
        })
    }

    pub fn get(&self, hash: &str) -> Result<Option<IdentityDocRecord>> {
        let docs = self.backend.read(IDENTITIES_DOC)?;
        if let Some(Value::Object(pairs)) = &docs {
            for (_iss, arr) in pairs {
                if let Some(a) = arr.as_array() {
                    for v in a {
                        if let Some(r) = IdentityDocRecord::from_json(v) {
                            if r.hash == hash {
                                return Ok(Some(r));
                            }
                        }
                    }
                }
            }
        }
        Ok(None)
    }

    pub fn list(&self, iss: &str) -> Result<Vec<IdentityDocRecord>> {
        let docs = self.backend.read(IDENTITIES_DOC)?;
        Ok(Self::records_of(&docs, iss))
    }

    pub fn index(&self, iss: &str) -> Result<Option<IdentityIndexEntry>> {
        let index = self.backend.read(IDENTITY_INDEX_DOC)?;
        let v = match index.as_ref().and_then(|i| i.get(iss)) {
            Some(v) => v,
            None => return Ok(None),
        };
        let strings = |v: &Value, key: &str| -> Vec<String> {
            v.get(key)
                .and_then(|a| a.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        Ok(Some(IdentityIndexEntry {
            head: v
                .get("head")
                .and_then(|h| h.as_str())
                .unwrap_or_default()
                .to_string(),
            head_ver: v.get("head_ver").and_then(|h| h.as_u64()).unwrap_or(0),
            tips: strings(v, "tips"),
            allowed: strings(v, "allowed"),
        }))
    }
}

/// Replay admission at the seam level: the atomic check-and-record the
/// trust stores build on (upstream `admitReplay`'s storage core, and
/// the property `truststore.test.ts` proves across two stores on one
/// directory). The full replay *window* logic (sequence windows,
/// timestamps, verdicts) is p2p-wire's; this layer guarantees only
/// that a given key is admitted **exactly once** across every process
/// sharing the backend, because check and record happen inside one
/// locked read-modify-write.
pub struct ReplayAdmission<'a, B: DocBackend> {
    backend: &'a B,
}

impl<'a, B: DocBackend> ReplayAdmission<'a, B> {
    pub fn new(backend: &'a B) -> Self {
        Self { backend }
    }

    /// Returns true iff this call admitted the key (first time, across
    /// all processes); false when it was already recorded.
    pub fn admit(&self, fdid: &str, key: &str) -> Result<bool> {
        let fdid = fdid.to_string();
        let key = key.to_string();
        self.backend.mutate(REPLAY_DOC, |cur| {
            let mut doc = cur.unwrap_or_else(Value::object);
            let keys = doc.entry_array(&fdid);
            if keys.iter().any(|k| k.as_str() == Some(key.as_str())) {
                return Ok((None, false));
            }
            keys.push(Value::Str(key));
            Ok((Some(doc), true))
        })
    }

    pub fn admitted(&self, fdid: &str, key: &str) -> Result<bool> {
        let doc = self.backend.read(REPLAY_DOC)?;
        Ok(doc
            .as_ref()
            .and_then(|d| d.get(fdid))
            .and_then(|a| a.as_array())
            .map(|a| a.iter().any(|k| k.as_str() == Some(key)))
            .unwrap_or(false))
    }
}
