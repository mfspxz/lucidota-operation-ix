//! Behaviour tests for the DocBackend seam, porting the properties
//! upstream's `truststore.test.ts` / file-backend suite proves:
//!
//! - two stores on one directory admit a replay exactly once
//!   (in-process instances AND separate OS processes);
//! - concurrent writers serialise, no lost updates;
//! - a stale lock from a crashed process is broken (dead-pid rule);
//! - a live holder whose lock merely *looks* old is NOT broken
//!   (mtime refresh works);
//! - an unreadable lock is judged by age alone;
//! - 8 waiters racing to break a dead holder's lock proceed one at
//!   a time (serialised breaking, max concurrency 1);
//! - a lock never exists empty — including across a holder killed
//!   mid-section (crash recovery);
//! - writes leave no temp files; dir 0700 / files 0600.
//!
//! Two tests double as child processes: when the env vars below are
//! set, `child_entry` performs the child role instead of testing.

use p2p_docstore::{
    parse_lock, DocBackend, FileDocBackend, IdentityDocRecord, IdentityDocStore, LockOptions,
    MemoryDocBackend, ReplayAdmission, Value,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

fn fast_opts() -> LockOptions {
    LockOptions {
        timeout_ms: 10_000,
        stale_ms: 300,
        refresh_ms: 50,
    }
}

fn test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "p2p-docstore-test-{}-{}-{}",
        tag,
        std::process::id(),
        p2p_docstore::rand_token(6)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn plant_lock(dir: &Path, pid: u32, token: &str) {
    let body = Value::Object(vec![
        ("pid".to_string(), Value::Int(pid as i64)),
        ("host".to_string(), Value::Str(p2p_docstore::hostname())),
        ("token".to_string(), Value::Str(token.to_string())),
    ])
    .to_json_string();
    fs::write(dir.join(".lock"), body).unwrap();
}

fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("/bin/true")
        .spawn()
        .unwrap();
    let pid = child.id();
    child.wait().unwrap();
    pid
}

fn counter_increment(b: &FileDocBackend) {
    b.mutate("counter", |cur| {
        let n = cur
            .as_ref()
            .and_then(|v| v.get("n"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let mut doc = Value::object();
        doc.insert("n", Value::from(n + 1));
        Ok((Some(doc), ()))
    })
    .unwrap();
}

// ---------------------------------------------------------------------
// Child-process entry points

const CHILD_DIR: &str = "P2P_DOCSTORE_CHILD_DIR";
const CHILD_MODE: &str = "P2P_DOCSTORE_CHILD_MODE";

#[test]
fn child_entry() {
    let Ok(dir) = std::env::var(CHILD_DIR) else {
        return; // not a child: nothing to do in the parent run
    };
    let mode = std::env::var(CHILD_MODE).unwrap();
    let dir = PathBuf::from(dir);
    match mode.as_str() {
        // Race the parent (and siblings) admitting the same replay key;
        // write our admitted count to <dir>/result-<pid>.
        "admit" => {
            let b = FileDocBackend::with_lock_options(&dir, fast_opts());
            let adm = ReplayAdmission::new(&b);
            let mut n = 0;
            for _ in 0..25 {
                if adm.admit("d_sender", "sess|1|nonce").unwrap() {
                    n += 1;
                }
            }
            fs::write(dir.join(format!("result-{}", std::process::id())), n.to_string()).unwrap();
        }
        // Acquire the lock, signal, then sleep until killed: the crash
        // case. The lock file must be observed with content, then be
        // breakable by the dead-pid rule.
        "hold" => {
            let b = FileDocBackend::with_lock_options(&dir, fast_opts());
            b.with_lock(|| {
                fs::write(dir.join("locked"), "x").unwrap();
                std::thread::sleep(Duration::from_secs(60));
                Ok(())
            })
            .unwrap();
        }
        _ => panic!("unknown child mode {mode}"),
    }
}

fn spawn_child(mode: &str, dir: &Path) -> std::process::Child {
    let exe = std::env::current_exe().unwrap();
    std::process::Command::new(exe)
        .args(["child_entry", "--exact", "--nocapture"])
        .env(CHILD_DIR, dir)
        .env(CHILD_MODE, mode)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap()
}

// ---------------------------------------------------------------------
// The replay property

#[test]
fn two_instances_one_directory_replay_admitted_exactly_once() {
    let dir = test_dir("replay2inst");
    let b1 = Arc::new(FileDocBackend::with_lock_options(&dir, fast_opts()));
    let b2 = Arc::new(FileDocBackend::with_lock_options(&dir, fast_opts()));
    let admitted = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for b in [b1, b2] {
        let admitted = Arc::clone(&admitted);
        handles.push(std::thread::spawn(move || {
            let adm = ReplayAdmission::new(&*b);
            for _ in 0..50 {
                if adm.admit("d_sender", "sess|7|nonce-abc").unwrap() {
                    admitted.fetch_add(1, Ordering::SeqCst);
                }
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(
        admitted.load(Ordering::SeqCst),
        1,
        "a replay must be admitted exactly once across instances"
    );
    let b3 = FileDocBackend::with_lock_options(&dir, fast_opts());
    assert!(ReplayAdmission::new(&b3)
        .admitted("d_sender", "sess|7|nonce-abc")
        .unwrap());
    // A different key still admits.
    assert!(ReplayAdmission::new(&b3)
        .admit("d_sender", "sess|8|nonce-def")
        .unwrap());
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn two_processes_one_directory_replay_admitted_exactly_once() {
    let dir = test_dir("replay2proc");
    let mut children = vec![spawn_child("admit", &dir), spawn_child("admit", &dir)];
    for c in &mut children {
        let status = c.wait().unwrap();
        assert!(status.success(), "child failed: {status}");
    }
    let mut total = 0usize;
    let mut results = 0;
    for e in fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with("result-") {
            results += 1;
            total += fs::read_to_string(e.path())
                .unwrap()
                .trim()
                .parse::<usize>()
                .unwrap();
        }
    }
    assert_eq!(results, 2, "both children must report");
    assert_eq!(
        total, 1,
        "a replay must be admitted exactly once across processes"
    );
    fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------
// Serialisation

#[test]
fn concurrent_writers_serialize_no_lost_updates() {
    let dir = test_dir("writers");
    let mut handles = Vec::new();
    for _ in 0..2 {
        let dir = dir.clone();
        handles.push(std::thread::spawn(move || {
            let b = FileDocBackend::with_lock_options(&dir, fast_opts());
            for _ in 0..100 {
                counter_increment(&b);
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let b = FileDocBackend::with_lock_options(&dir, fast_opts());
    let doc = b.read("counter").unwrap().unwrap();
    assert_eq!(doc.get("n").and_then(|v| v.as_u64()), Some(200));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn waiters_racing_to_break_a_dead_lock_proceed_one_at_a_time() {
    let dir = test_dir("breakrace");
    plant_lock(&dir, dead_pid(), "dead-holder");
    let inside = Arc::new(AtomicUsize::new(0));
    let max_inside = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    for _ in 0..8 {
        let dir = dir.clone();
        let inside = Arc::clone(&inside);
        let max_inside = Arc::clone(&max_inside);
        handles.push(std::thread::spawn(move || {
            let b = FileDocBackend::with_lock_options(&dir, fast_opts());
            b.with_lock(|| {
                let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                max_inside.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(30));
                inside.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            })
            .unwrap();
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(
        max_inside.load(Ordering::SeqCst),
        1,
        "the lock must admit exactly one holder at a time"
    );
    assert!(!dir.join(".lock").exists(), "lock released at the end");
    fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------
// Staleness and breaking

#[test]
fn stale_lock_from_dead_pid_is_broken_immediately() {
    let dir = test_dir("deadpid");
    plant_lock(&dir, dead_pid(), "crashed");
    // The planted lock has a FRESH mtime: only the dead-pid rule can
    // break it (the age rule needs 300 ms +).
    let b = FileDocBackend::with_lock_options(&dir, fast_opts());
    let t0 = Instant::now();
    b.with_lock(|| Ok(())).unwrap();
    assert!(
        t0.elapsed() < Duration::from_millis(300),
        "dead-pid lock must break at once, took {:?}",
        t0.elapsed()
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn live_holder_with_old_looking_lock_is_not_broken() {
    let dir = test_dir("livehold");
    let holder_dir = dir.clone();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let holder = std::thread::spawn(move || {
        let b = FileDocBackend::with_lock_options(&holder_dir, fast_opts());
        b.with_lock(|| {
            tx.send(()).unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            Ok(())
        })
        .unwrap();
    });
    rx.recv().unwrap(); // holder is inside
    // The lock's mtime will pass the 300 ms staleness age many times
    // over during the 1.5 s hold; refresh (50 ms) must keep it young,
    // and the waiter must only enter after release.
    let b = FileDocBackend::with_lock_options(
        &dir,
        LockOptions {
            timeout_ms: 10_000,
            stale_ms: 300,
            refresh_ms: 50,
        },
    );
    let t0 = Instant::now();
    b.with_lock(|| Ok(())).unwrap();
    let waited = t0.elapsed();
    holder.join().unwrap();
    assert!(
        waited >= Duration::from_millis(1200),
        "waiter entered early after {waited:?} — the live lock was broken"
    );
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn unreadable_lock_is_judged_by_age() {
    let dir = test_dir("garbage");
    fs::write(dir.join(".lock"), "not json at all").unwrap();
    // Young garbage lock: cannot be judged dead, waiter times out.
    // (stale_ms is kept far above the timeout so the lock cannot age
    // into staleness mid-wait — the two rules must not race.)
    let b = FileDocBackend::with_lock_options(
        &dir,
        LockOptions {
            timeout_ms: 250,
            stale_ms: 5_000,
            refresh_ms: 50,
        },
    );
    assert!(b.with_lock(|| Ok(())).is_err(), "young garbage lock must hold");
    // Age it past stale_ms: now it breaks.
    let f = fs::OpenOptions::new()
        .write(true)
        .open(dir.join(".lock"))
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(10))
        .unwrap();
    drop(f);
    b.with_lock(|| Ok(())).unwrap();
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn empty_lock_is_judged_by_age_not_broken_young() {
    // An empty lock (only an older client makes one) is judged like
    // any unreadable one: by LOCK_STALE_MS (upstream M-B).
    let dir = test_dir("empty");
    fs::write(dir.join(".lock"), "").unwrap();
    let b = FileDocBackend::with_lock_options(
        &dir,
        LockOptions {
            timeout_ms: 250,
            stale_ms: 5_000,
            refresh_ms: 50,
        },
    );
    assert!(b.with_lock(|| Ok(())).is_err());
    let f = fs::OpenOptions::new()
        .write(true)
        .open(dir.join(".lock"))
        .unwrap();
    f.set_modified(SystemTime::now() - Duration::from_secs(10))
        .unwrap();
    drop(f);
    b.with_lock(|| Ok(())).unwrap();
    fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------
// Crash recovery + never-empty

#[test]
fn killed_holder_lock_has_content_and_breaks_by_dead_pid() {
    let dir = test_dir("crash");
    let mut child = spawn_child("hold", &dir);
    // Wait for the child to be inside its locked section.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !dir.join("locked").exists() {
        assert!(Instant::now() < deadline, "child never locked");
        std::thread::sleep(Duration::from_millis(10));
    }
    // The lock exists WITH content while held.
    let raw = fs::read_to_string(dir.join(".lock")).unwrap();
    assert!(!raw.is_empty(), "lock observed empty while held");
    let body = parse_lock(&raw).expect("held lock must parse");
    assert_eq!(body.pid, child.id());
    // Kill mid-section: the lock file remains, with content.
    child.kill().unwrap();
    child.wait().unwrap();
    let raw = fs::read_to_string(dir.join(".lock")).unwrap();
    assert!(!raw.is_empty(), "lock observed empty after kill");
    assert!(parse_lock(&raw).is_some());
    // Recovery: a fresh instance breaks the dead holder's lock at once
    // (dead pid; the mtime is fresh, so the age rule cannot be it).
    let b = FileDocBackend::with_lock_options(&dir, fast_opts());
    let t0 = Instant::now();
    b.with_lock(|| Ok(())).unwrap();
    assert!(t0.elapsed() < Duration::from_millis(300));
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn lock_never_observed_empty_under_contention() {
    let dir = test_dir("neverempty");
    let stop = Arc::new(AtomicUsize::new(0));
    let empties = Arc::new(AtomicUsize::new(0));
    let observed = Arc::new(AtomicUsize::new(0));
    let observer = {
        let dir = dir.clone();
        let stop = Arc::clone(&stop);
        let empties = Arc::clone(&empties);
        let observed = Arc::clone(&observed);
        std::thread::spawn(move || {
            let lock = dir.join(".lock");
            while stop.load(Ordering::SeqCst) == 0 {
                if let Ok(raw) = fs::read_to_string(&lock) {
                    observed.fetch_add(1, Ordering::SeqCst);
                    if raw.is_empty() || parse_lock(&raw).is_none() {
                        empties.fetch_add(1, Ordering::SeqCst);
                    }
                }
            }
        })
    };
    let mut handles = Vec::new();
    for _ in 0..4 {
        let dir = dir.clone();
        handles.push(std::thread::spawn(move || {
            let b = FileDocBackend::with_lock_options(&dir, fast_opts());
            for _ in 0..25 {
                b.with_lock(|| Ok(())).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    stop.store(1, Ordering::SeqCst);
    observer.join().unwrap();
    assert!(observed.load(Ordering::SeqCst) > 0, "observer never saw the lock");
    assert_eq!(
        empties.load(Ordering::SeqCst),
        0,
        "the lock was observed empty or unparseable"
    );
    fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------
// Documents: atomic writes, modes, no temp litter

#[test]
fn documents_round_trip_with_modes_and_no_temp_files() {
    let dir = test_dir("docs");
    let b = FileDocBackend::new(&dir);
    assert_eq!(b.read("missing").unwrap(), None);
    let mut doc = Value::object();
    doc.insert("hello", Value::Str("wörld ✓".to_string()));
    doc.insert("n", Value::from(42u64));
    b.write("greeting", &doc).unwrap();
    assert_eq!(b.read("greeting").unwrap(), Some(doc));
    b.remove("greeting").unwrap();
    assert_eq!(b.read("greeting").unwrap(), None);
    b.remove("greeting").unwrap(); // remove is idempotent

    b.write("a", &Value::Str("1".to_string())).unwrap();
    b.write("b", &Value::Str("2".to_string())).unwrap();
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    assert_eq!(names, vec!["a.json", "b.json"], "no temp/lock litter");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let dmode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700, "store dir must be 0700");
        let fmode = fs::metadata(dir.join("a.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(fmode, 0o600, "documents must be 0600");
    }
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn memory_backend_deep_copies_through_json() {
    let b = MemoryDocBackend::new();
    let mut doc = Value::object();
    doc.insert("n", Value::from(1u64));
    b.write("x", &doc).unwrap();
    // Mutating the caller's copy must not alias stored state.
    doc.insert("n", Value::from(2u64));
    let read = b.read("x").unwrap().unwrap();
    assert_eq!(read.get("n").and_then(|v| v.as_u64()), Some(1));
    b.remove("x").unwrap();
    assert_eq!(b.read("x").unwrap(), None);
}

// ---------------------------------------------------------------------
// Identity documents at the seam level

#[test]
fn identity_docs_put_get_and_index_maintenance() {
    let dir = test_dir("identity");
    let b = FileDocBackend::with_lock_options(&dir, fast_opts());
    let store = IdentityDocStore::new(&b);
    let v1 = IdentityDocRecord {
        hash: "h1".into(),
        iss: "p2p:user".into(),
        ver: 1,
        prev: None,
        merge: None,
        devices: vec!["d_a".into()],
        jws: "jws-1".into(),
    };
    let v2 = IdentityDocRecord {
        hash: "h2".into(),
        iss: "p2p:user".into(),
        ver: 2,
        prev: Some("h1".into()),
        merge: None,
        devices: vec!["d_a".into(), "d_b".into()],
        jws: "jws-2".into(),
    };
    // A fork tip: builds on v1, not on v2.
    let v2fork = IdentityDocRecord {
        hash: "h2f".into(),
        ver: 2,
        prev: Some("h1".into()),
        jws: "jws-2f".into(),
        ..v2.clone()
    };
    store.put(&v1).unwrap();
    store.put(&v2).unwrap();
    store.put(&v2).unwrap(); // idempotent by hash
    store.put(&v2fork).unwrap();

    assert_eq!(store.list("p2p:user").unwrap().len(), 3);
    assert_eq!(store.get("h1").unwrap(), Some(v1.clone()));
    assert_eq!(store.get("nope").unwrap(), None);

    let idx = store.index("p2p:user").unwrap().unwrap();
    assert_eq!(idx.head_ver, 2);
    assert!(
        idx.tips.contains(&"h2".to_string()) && idx.tips.contains(&"h2f".to_string()),
        "both fork tips listed: {:?}",
        idx.tips
    );
    assert_eq!(idx.allowed, vec!["d_a".to_string(), "d_b".to_string()]);

    // A second instance on the same directory sees the same seam state.
    let b2 = FileDocBackend::with_lock_options(&dir, fast_opts());
    let store2 = IdentityDocStore::new(&b2);
    assert_eq!(store2.list("p2p:user").unwrap().len(), 3);
    assert_eq!(store2.index("p2p:user").unwrap(), Some(idx));
    fs::remove_dir_all(&dir).ok();
}
