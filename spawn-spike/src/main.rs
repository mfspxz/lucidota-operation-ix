// OPERATION IX — Agent 2, Phase 2 spike.
//
// Question: does a Rust process that opens a rusqlite database lose the
// ability to spawn child processes afterwards (the factory-engine
// spawn-denial fault family, SPAWN-DENIAL-FINDING-2026-11-27)?
//
// Scope decision, deliberate: this spike opens ONLY fresh databases it
// creates itself (file+WAL, in-memory, read-only file) — exactly the opens
// the peer2peer-rs relay store will perform. It does NOT open the factory
// queue.sqlite or any copy of it: the finding proves that DB's content is
// the trigger and warns that binaries which open it become unexecutable;
// contaminating test binaries to re-prove a content-specific trigger would
// tell us nothing about the relay store's own opens.
//
// Every spawn attempt prints one line: CASE <name> SPAWN <target> -> OK |
// FAIL os-error=<n> <msg>. Exit code is always 0; the lines are the data.

use std::process::Command;
use std::time::Duration;

fn attempt(case: &str, prog: &str, args: &[&str]) {
    match Command::new(prog).args(args).output() {
        Ok(out) => println!(
            "CASE {case} SPAWN {prog} -> OK status={}",
            out.status
        ),
        Err(e) => println!(
            "CASE {case} SPAWN {prog} -> FAIL os-error={:?} {e}",
            e.raw_os_error()
        ),
    }
}

fn attempt_all(case: &str) {
    // ELF binary, the git wrapper script (bash script via /usr/bin/git —
    // the exact class the engine could not spawn), and a shell that itself
    // spawns (grandchild exec).
    attempt(case, "/bin/true", &[]);
    attempt(case, "/usr/bin/git", &["--version"]);
    attempt(case, "/bin/sh", &["-c", "/bin/true"]);
}

fn main() {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/spawn-spike".to_string());
    std::fs::create_dir_all(&dir).expect("mkdir");
    let db_path = format!("{dir}/fresh.db");
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_file(format!("{db_path}-wal"));
    let _ = std::fs::remove_file(format!("{db_path}-shm"));

    println!("== baseline: before any rusqlite open ==");
    attempt_all("baseline");

    println!("== case 1: fresh file DB, WAL, write + read ==");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("open fresh db");
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.pragma_update(None, "synchronous", "NORMAL").unwrap();
        conn.pragma_update(None, "secure_delete", "ON").unwrap();
        conn.execute_batch(
            "CREATE TABLE t (id INTEGER PRIMARY KEY AUTOINCREMENT, body TEXT NOT NULL);
             INSERT INTO t (body) VALUES ('x'), ('y');",
        )
        .unwrap();
        let n: i64 = conn
            .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
            .unwrap();
        println!("fresh db rows={n}");
        attempt_all("after-fresh-wal-open");
        // Spawn from another thread while the connection is open.
        let h = std::thread::spawn(|| {
            match Command::new("/usr/bin/git").arg("--version").output() {
                Ok(_) => println!("CASE after-fresh-wal-open-thread SPAWN /usr/bin/git -> OK"),
                Err(e) => println!(
                    "CASE after-fresh-wal-open-thread SPAWN /usr/bin/git -> FAIL os-error={:?} {e}",
                    e.raw_os_error()
                ),
            }
        });
        let _ = h.join();
        drop(conn);
    }

    println!("== case 2: after drop (latch test, finding says sanction latches) ==");
    attempt_all("after-drop");
    std::thread::sleep(Duration::from_secs(2));
    attempt_all("after-drop-plus-2s");

    println!("== case 3: in-memory DB ==");
    {
        let conn = rusqlite::Connection::open_in_memory().expect("open memory db");
        conn.execute_batch("CREATE TABLE t (x); INSERT INTO t VALUES (1);")
            .unwrap();
        attempt_all("after-inmemory-open");
    }

    println!("== case 4: fresh file DB reopened read-only ==");
    {
        let conn = rusqlite::Connection::open_with_flags(
            &db_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .expect("open ro");
        let n: i64 = conn
            .query_row("SELECT count(*) FROM t", [], |r| r.get(0))
            .unwrap();
        println!("ro db rows={n}");
        attempt_all("after-readonly-open");
    }

    println!("== case 5: sustained spawns after all opens ==");
    let mut ok = 0;
    let mut fail = 0;
    for _ in 0..50 {
        match Command::new("/bin/true").output() {
            Ok(_) => ok += 1,
            Err(_) => fail += 1,
        }
    }
    println!("CASE sustained SPAWN /bin/true x50 -> ok={ok} fail={fail}");
    println!("SPIKE DONE");
}
