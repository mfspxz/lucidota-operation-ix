//! Behavioural tests for the relay store core, derived from upstream
//! semantics (store.ts / sqlite-store.ts / server.ts storeAndDeliver):
//! rid ordering, mailbox-cap eviction, the F-6 eviction cascade order
//! (source pays first, then recipient, then global), the oracle-free
//! undeliverable behaviour, and the totals-in-transaction invariant.

use p2p_relay_store::{
    pick_source, DeliverOutcome, EvictPolicy, MailboxCaps, NewEnvelope, RelayLimits,
    RelayStore, Undeliverable,
};

fn env(to: &str, tdid: &str, src: &str, size: i64, at: i64) -> NewEnvelope {
    NewEnvelope {
        to: to.to_string(),
        tdid: tdid.to_string(),
        env: format!("env-{to}-{tdid}-{src}-{at}"),
        size,
        received_at: at,
        src: src.to_string(),
    }
}

fn generous_caps() -> MailboxCaps {
    MailboxCaps {
        max_envelopes: 100_000,
        max_bytes: 1 << 40,
    }
}

fn limits(
    source: i64,
    recipient: i64,
    store: i64,
    hard: i64,
) -> RelayLimits {
    RelayLimits {
        source_max_bytes: source,
        recipient_max_bytes: recipient,
        store_max_bytes: store,
        store_hard_max_bytes: hard,
        mailbox_caps: generous_caps(),
    }
}

fn mem() -> RelayStore {
    let mut s = RelayStore::open_in_memory().unwrap();
    s.init().unwrap();
    s
}

/// Test-only full scan: the totals table must equal an aggregate over
/// `envelopes` after every operation — the invariant upstream maintains
/// by updating totals in the same transaction.
fn assert_totals_match_scan(s: &RelayStore) {
    let (n, bytes) = s.envelope_totals();
    assert_eq!(s.counts().unwrap().envelopes, n);
    assert_eq!(s.counts().unwrap().envelope_bytes, bytes);
    // Per-mailbox and per-source counters against the paged contents.
    for (to, tdid) in [("alice", "d1"), ("bob", "d2"), ("carol", "d3")] {
        let rows = s.envelopes_after(to, tdid, 0, 0, 100_000).unwrap();
        let sum: i64 = rows.iter().map(|r| r.size).sum();
        assert_eq!(s.mailbox_bytes(to, tdid), sum, "mbox {to}/{tdid}");
    }
}

#[test]
fn rid_ordering_and_paging() {
    let mut s = mem();
    let caps = generous_caps();
    // Interleave two mailboxes; rids must be globally monotonic in
    // arrival order and each mailbox must page in rid order.
    let mut last = 0;
    for i in 0..5 {
        let (r1, _, _) = s
            .put_envelope(&env("alice", "d1", "s1", 10, 100 + i), caps)
            .unwrap();
        let (r2, _, _) = s
            .put_envelope(&env("bob", "d2", "s2", 10, 100 + i), caps)
            .unwrap();
        assert!(r1 > last && r2 > r1);
        last = r2;
    }
    let page = s.envelopes_after("alice", "d1", 0, 0, 3).unwrap();
    assert_eq!(page.len(), 3);
    assert!(page.windows(2).all(|w| w[0].rid < w[1].rid));
    let rest = s
        .envelopes_after("alice", "d1", page[2].rid, 0, 10)
        .unwrap();
    assert_eq!(rest.len(), 2);
    assert!(rest[0].rid > page[2].rid);
    // not_before filters by received_at.
    let recent = s.envelopes_after("alice", "d1", 0, 103, 10).unwrap();
    assert_eq!(recent.len(), 2);
    assert_totals_match_scan(&s);
}

#[test]
fn mailbox_cap_evicts_oldest_first() {
    let mut s = mem();
    let caps = MailboxCaps {
        max_envelopes: 3,
        max_bytes: 1 << 40,
    };
    let mut rids = Vec::new();
    for i in 0..5 {
        let (rid, _, _) = s
            .put_envelope(&env("alice", "d1", "s1", 10, i), caps)
            .unwrap();
        rids.push(rid);
    }
    let rows = s.envelopes_after("alice", "d1", 0, 0, 10).unwrap();
    let kept: Vec<i64> = rows.iter().map(|r| r.rid).collect();
    assert_eq!(kept, rids[2..].to_vec(), "oldest two dropped");
    assert_eq!(s.envelope_totals(), (3, 30));
    assert_totals_match_scan(&s);

    // Byte cap behaves the same way.
    let caps = MailboxCaps {
        max_envelopes: 100,
        max_bytes: 25,
    };
    let mut s2 = mem();
    for i in 0..4 {
        s2.put_envelope(&env("alice", "d1", "s1", 10, i), caps)
            .unwrap();
    }
    assert_eq!(s2.envelope_totals(), (2, 20));
    assert_totals_match_scan(&s2);
}

#[test]
fn ack_only_deletes_own_mailbox() {
    let mut s = mem();
    let caps = generous_caps();
    let (ra, _, _) = s
        .put_envelope(&env("alice", "d1", "s1", 10, 0), caps)
        .unwrap();
    let (rb, _, _) = s
        .put_envelope(&env("bob", "d2", "s1", 10, 0), caps)
        .unwrap();
    // Acking alice's rid against bob's mailbox deletes nothing.
    let (n, b) = s.ack_envelopes("bob", "d2", &[ra]).unwrap();
    assert_eq!((n, b), (0, 0));
    let (n, b) = s.ack_envelopes("alice", "d1", &[ra]).unwrap();
    assert_eq!((n, b), (1, 10));
    // Bob's envelope is untouched; unknown rids are ignored.
    let (n, _) = s.ack_envelopes("bob", "d2", &[999_999]).unwrap();
    assert_eq!(n, 0);
    assert_eq!(s.envelope_totals(), (1, 10));
    let _ = rb;
    assert_totals_match_scan(&s);
}

#[test]
fn pick_source_sender_pays_first_only_when_over_fair_share() {
    // quota 8000, 2 groups -> fair share 4000, floor 4096 (policy floor).
    // Sender A holds 5000 (> max(4096, 4000)) so A pays first even
    // though B holds more.
    let cands = vec![("a".to_string(), 5000), ("b".to_string(), 7000)];
    let pol = EvictPolicy {
        floor: 4096,
        sender: Some("a".to_string()),
        quota: Some(8000),
    };
    assert_eq!(pick_source(&cands, &pol, 2).as_deref(), Some("a"));
    // An honest sender under its share does not evict its own mail:
    // A holds 3000, B holds 7000 -> largest above floor wins (B).
    let cands = vec![("a".to_string(), 3000), ("b".to_string(), 7000)];
    assert_eq!(pick_source(&cands, &pol, 2).as_deref(), Some("b"));
    // Nobody above the floor -> largest overall.
    let pol2 = EvictPolicy {
        floor: 10_000,
        sender: None,
        quota: None,
    };
    let cands = vec![("a".to_string(), 300), ("b".to_string(), 700)];
    assert_eq!(pick_source(&cands, &pol2, 2).as_deref(), Some("b"));
    // Empty candidate set -> None.
    assert_eq!(pick_source(&[], &pol2, 0), None);
}

#[test]
fn eviction_cascade_order_source_then_recipient_then_global() {
    let mut s = mem();
    let caps = generous_caps();
    // Flooder F parks 3 x 100B in carol's mailbox and 1 x 60B in alice's
    // (360B total). Honest H parks 2 x 100B in alice's. Store holds 560B.
    for i in 0..3 {
        s.put_envelope(&env("carol", "d3", "flood", 100, i), caps)
            .unwrap();
    }
    let (flood_alice, _, _) = s
        .put_envelope(&env("alice", "d1", "flood", 60, 10), caps)
        .unwrap();
    let mut honest = Vec::new();
    for i in 0..2 {
        let (r, _, _) = s
            .put_envelope(&env("alice", "d1", "honest", 100, 20 + i), caps)
            .unwrap();
        honest.push(r);
    }
    // New envelope of 100B from "flood" to alice. Limits: source 400,
    // recipient 250, global 550.
    // - Source step: flood holds 360, +100-400 = 60 must go. Only the
    //   source step can touch carol's mailbox, and flood's largest
    //   mailbox is carol's: its oldest envelope (100B) is evicted.
    // - Recipient step: alice holds 260, +100-250 = 110 must go. F-6
    //   with floor max(4096, 250/16) = 4096: sender flood (60B) is not
    //   over its fair share, no group is above the floor, so the
    //   largest group overall — honest (200B) — pays, oldest first,
    //   both envelopes (100B each, 200 freed >= 110).
    // - Global step: 560 - 300 evicted + 100 - 550 < 0, does not bind.
    // (Group sizes are chosen unequal throughout: upstream's own
    // candidate queries have no ORDER BY, so exact ties in pick_source
    // are storage-ordered there too and are not part of the contract.)
    let lim = limits(400, 250, 550, 100_000);
    let out = s
        .deliver(&env("alice", "d1", "flood", 100, 99), &lim, true, true)
        .unwrap()
        .expect("known mailbox stores");
    let DeliverOutcome::Stored { rid: new_rid, .. } = out else {
        panic!("expected Stored");
    };
    // Source step ran first and hit the sender's own mail in another
    // mailbox: carol lost exactly its oldest envelope.
    let carol = s.envelopes_after("carol", "d3", 0, 0, 10).unwrap();
    assert_eq!(carol.len(), 2, "source step evicted flood's own oldest");
    // Recipient step took the largest group (honest), not the sender's
    // under-share mail: flood's alice envelope and the new one survive,
    // both honest envelopes are gone.
    let alice = s.envelopes_after("alice", "d1", 0, 0, 10).unwrap();
    let alice_rids: Vec<i64> = alice.iter().map(|r| r.rid).collect();
    assert!(alice_rids.contains(&flood_alice), "sender's under-share mail survives");
    assert!(alice_rids.contains(&new_rid), "new envelope stored");
    for r in &honest {
        assert!(!alice_rids.contains(r), "largest group paid the recipient step");
    }
    assert_eq!(s.mailbox_bytes("alice", "d1"), 160);
    assert_totals_match_scan(&s);
}

#[test]
fn deliver_global_step_evicts_largest_source_group() {
    let mut s = mem();
    let caps = generous_caps();
    // big: 300B in alice + 200B in carol. small: 200B in bob. Total 700B.
    for i in 0..3 {
        s.put_envelope(&env("alice", "d1", "big", 100, i), caps)
            .unwrap();
    }
    for i in 0..2 {
        s.put_envelope(&env("carol", "d3", "big", 100, i), caps)
            .unwrap();
        s.put_envelope(&env("bob", "d2", "small", 100, i), caps)
            .unwrap();
    }
    // Only the global quota binds (500B): 700+100-500 = 300 must be
    // freed. F-6 global policy (quota 500, sender small): floor 4096,
    // small is not over fair share, nobody above floor -> largest
    // overall = big; within big, its largest mailbox (alice, 300B)
    // loses its oldest until 300B is freed: all three.
    let lim = limits(1 << 30, 1 << 30, 500, 100_000);
    let out = s
        .deliver(&env("bob", "d2", "small", 100, 99), &lim, true, true)
        .unwrap()
        .expect("known mailbox stores");
    let DeliverOutcome::Stored { evicted_bytes, .. } = out else {
        panic!("expected Stored");
    };
    assert_eq!(evicted_bytes, 300);
    assert_eq!(s.envelopes_after("alice", "d1", 0, 0, 10).unwrap().len(), 0);
    assert_eq!(s.mailbox_bytes("carol", "d3"), 200, "carol untouched");
    assert_eq!(s.envelope_totals(), (5, 500));
    assert_totals_match_scan(&s);
}

#[test]
fn evict_global_uses_sender_first_then_largest() {
    let mut s = mem();
    let caps = generous_caps();
    // Two sources park mail in different mailboxes.
    for i in 0..3 {
        s.put_envelope(&env("alice", "d1", "big", 100, i), caps)
            .unwrap();
    }
    for i in 0..2 {
        s.put_envelope(&env("bob", "d2", "small", 100, i), caps)
            .unwrap();
    }
    // Policy: sender "small", quota 400 -> groups=2, fair share 200,
    // floor max(4096, 25) = 4096: small (200) is not over max(4096, 200)
    // so sender-first does not trigger; nobody is above the floor, so
    // the largest overall (big, 300) pays.
    let pol = p2p_relay_store::evict_policy(400, "small");
    let freed = s.evict_global(100, &pol).unwrap();
    assert_eq!(freed, 100);
    assert_eq!(s.source_bytes("big"), 200);
    assert_eq!(s.source_bytes("small"), 200);
    assert_totals_match_scan(&s);
}

#[test]
fn oracle_free_undeliverable() {
    let mut s = mem();
    let lim = limits(1 << 30, 1 << 30, 1 << 30, 1 << 30);
    let e = env("ghost", "d9", "s1", 100, 0);
    // Capped path, unknown mailbox: the single Undeliverable code.
    let capped = s.deliver(&e, &lim, false, true).unwrap();
    assert_eq!(capped, Err(Undeliverable));
    // Cap-less path, unknown mailbox: silently dropped — same outward
    // behaviour as a stored send, nothing stored, no counter moved.
    let capless = s.deliver(&e, &lim, false, false).unwrap();
    assert_eq!(capless, Ok(DeliverOutcome::DroppedSilently));
    assert_eq!(s.envelope_totals(), (0, 0));
    assert_eq!(s.counts().unwrap().envelopes, 0);
    assert_eq!(s.bytes_for_recipient("ghost"), 0);
    // Hard ceiling: known and unknown mailboxes get the identical error.
    let tight = limits(1 << 30, 1 << 30, 1 << 30, 50);
    let known = s.deliver(&e, &tight, true, true).unwrap();
    let unknown = s.deliver(&e, &tight, false, true).unwrap();
    assert_eq!(known, Err(Undeliverable));
    assert_eq!(known, unknown, "no existence signal in the error");
    // And a known mailbox under normal limits stores fine.
    let ok = s.deliver(&e, &lim, true, true).unwrap();
    assert!(matches!(ok, Ok(DeliverOutcome::Stored { .. })));
    assert_eq!(s.envelope_totals(), (1, 100));
    assert_totals_match_scan(&s);
}

#[test]
fn expire_batch_keeps_totals_exact() {
    let mut s = mem();
    let caps = generous_caps();
    for i in 0..5 {
        s.put_envelope(&env("alice", "d1", "s1", 10, i * 1000), caps)
            .unwrap();
    }
    let (n, b) = s.expire_batch(2500, 10).unwrap();
    assert_eq!((n, b), (3, 30));
    assert_eq!(s.envelope_totals(), (2, 20));
    assert_totals_match_scan(&s);
}

#[test]
fn caps_state_roundtrip() {
    let mut s = mem();
    assert_eq!(s.cap_state("k1"), Default::default());
    s.use_cap("k1", 100).unwrap();
    s.use_cap("k1", 101).unwrap();
    assert_eq!(s.cap_state("k1").uses, 2);
    assert!(!s.cap_state("k1").revoked);
    s.revoke_cap("k1", 102).unwrap();
    assert!(s.cap_state("k1").revoked);
    assert_eq!(s.cap_state("k1").uses, 2, "revoke keeps the use count");
}

#[test]
fn file_store_reopens_with_totals_intact() {
    let dir = std::env::temp_dir().join(format!(
        "p2p-relay-store-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("relay.db");
    {
        let mut s = RelayStore::open(&path).unwrap();
        s.init().unwrap();
        s.put_envelope(&env("alice", "d1", "s1", 42, 7), generous_caps())
            .unwrap();
    }
    {
        let mut s = RelayStore::open(&path).unwrap();
        s.init().unwrap();
        assert_eq!(s.envelope_totals(), (1, 42));
        let rows = s.envelopes_after("alice", "d1", 0, 0, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].size, 42);
    }
    let _ = std::fs::remove_dir_all(&dir);
}
