# OPERATION IX — Agent 1, Phase 1b: Coverage Completion

**Status: COMPLETE read coverage.** Every file on the Phase 1 §7 unread list has now been read in full, as static text only. Nothing in `~/workspace/operation-ix/peer2peer-upstream` was executed; no git command was run in that tree. All verdicts are ternary (PROVEN / DISPROVEN / UNKNOWN) and rest on source + test evidence only.

**Copyright/attribution note:** upstream core is Apache-2.0, Copyright 2026 Ix Infrastructure Inc. (unchanged from Phase 1).

---

## 1. Clone pin — PROVEN

- `.git/HEAD` (text read): `ref: refs/heads/main`
- `.git/refs/heads/main` (text read): `cddb24722a94211ff2e091a6a885961cbcd89ffd`
- `.git/packed-refs` (text read): same hash for `refs/remotes/origin/main`

**Verdict: PROVEN** — the clone sits exactly on the pin `cddb24722a94211ff2e091a6a885961cbcd89ffd`. This supersedes Phase 1's UNVERIFIED pin status.

---

## 2. Per-file deltas vs Phase 1

### 2.1 `docs/protocol.md` tail (lines 656–908 of 908)

Extends Phase 1; nothing contradicts it.

- **Rotation terminal-version rules**: a final identity version admits no child, merge, or gap jump (corroborated by `rotation.test.ts`, §2.16).
- **P4 short-code invites, exact wire facts** (also §2.8): 100-bit secret in 13 bytes; `lid = b32(SHA-256("p2p/v3/invite-id|"‖s))[:26]`; bundle sealed with **ChaCha20-Poly1305 RFC 8439 (plain, not XChaCha)**, key `HKDF-SHA256(s, info "p2p/v3/invite-key")`, aad `"p2p/v3/invite|"‖lid`; relay-admit key `HKDF-SHA256(s, info "p2p/v3/relay-admit")`.
- Private-relay opt-in rules, invite mailbox budgets/eviction, delivery receipts `receipts.v1`, status `caps`/`agents` amendments, extension state kinds.
- Web links moved to `https://ix-infra.com/p2p/i#…` and `/p2p/c#…`; `peer2peer.dev` forms deprecated but still parsed.
- Review log runs through draft-3 rev 7.

### 2.2 `docs/security/threat-model.md` tail (lines 208–288 of 288)

Extends Phase 1's security-boundary findings: agent sandboxing limits, the hold rule, turn caps, person token, history-store caveats. No execution authority is granted by the protocol layer — consistent with Phase 1 and with the OPERATION IX constraint that peer messages terminate at the Diogenes governor boundary.

### 2.3 `packages/p2p/src/keystore.ts` tail (lines 1052–1076 of 1076)

Keychain move/forget cleanup only. **Nothing contradicts Phase 1 §A.7.**

### 2.4 `packages/core/src/v3/identitydoc.ts` tail (lines 1053–1681)

Extends Phase 1 §A: IdentityChain add / gap-jump / L5 replacement / no-return / strays / pruning mechanics, and `detectUnpublishedVersion` compromise detection. The Phase 1 rules (merges never add, revocation by omission + no-return, fail closed >60 days past exp) stand unchanged.

### 2.5 `packages/core/src/v3/circles.ts` body (lines 121–1364) — circles semantics, full

- Single owner `ik` signs **every** version; genesis/link rules as in Phase 1.
- Transfer accept object: `p2p-circle-accept+jws`. Sibling settlement by **lowest jwsHash**, with transfer-finality; equivocation freeze applies only at the transfers' parent or during bootstrap.
- Membership statements `p2p-join+jws` ordered by `n`; **leave wins ties**. Standing requires member consent **and** viewer joined.
- Admin proposals `p2p-circle-op+jws` are applied by the owner (proposals do not self-apply).
- Open-circle auto-join carries a **14-day join-cap TTL** and a removed-member hold.
- Circle links: `p2p://circle/` and `https://ix-infra.com/p2p/c#`.

**Port consequence:** circle state is owner-signed and totally ordered by the owner's chain; a Rust port must reproduce the jwsHash sibling-settlement and leave-wins-ties rules exactly, or two honest nodes diverge on membership.

### 2.6 `packages/core/src/v3/incoming.ts` body (lines 131–540)

Pipeline is exactly as Phase 1 described, plus: future-kind handling (verified and replay-recorded, never parsed — see §2.16 compat tests); owner-only kinds `status`/`idle`/`roster` are rejected from non-owners; provisional bundled docs never enter the stored view.

### 2.7 `packages/p2p/src/codes.ts` (1,141 lines, full)

Issue/redeem/revoke/remove flows implementing protocol P4 end to end: preview-then-one-yes join; code-join circle re-verification runs against the **preview snapshot**, not live state. Consistent with §2.1/§2.8.

### 2.8 `packages/p2p/src/shortcode.ts` (473 lines, full)

Note: this file lives in `packages/p2p`, not `packages/core` as Phase 1 §7 implied — a §7 correction, not a findings change.

- Secret: 100 bits in 13 bytes, top 4 bits zero (`s[0] &= 0x0f`); 20 Crockford-base32 chars grouped 4-4-4-4, case-insensitive, O→0, I/L→1.
- `inviteLid(s) = b32(sha256("p2p/v3/invite-id|"‖s))[:26]`.
- Bundle key `HKDF-SHA256(ikm=s, salt=empty, info="p2p/v3/invite-key", 32)`; seal = **ChaCha20-Poly1305 RFC 8439 (plain, 12-byte nonce — NOT XChaCha)**; aad `"p2p/v3/invite|"‖lid`; blob = b64u(nonce‖ct‖tag).
- `inviteAdmitKey` info `"p2p/v3/relay-admit"`; `inviteAdmitHash = b64u(sha256(b64uDecode(key,32)))`.
- Constants: CODE_MAX_TTL_SEC 7 d; INVITE_BLOB_MAX 32 KiB; CODE_MAX_CIRCLES 5.
- Web form `https://ix-infra.com/p2p/invite#<relay part>/<CODE>` parsed strictly (exact host/path, no query/userinfo/port, raw-text path check, fragment regex).
- **Private-relay guard (new emphasis):** codes/links naming loopback/private/link-local/multicast/reserved hosts are refused unless `--allow-private-relay` / `P2P_ALLOW_PRIVATE_RELAY=1` / own relay; the guard's range tables cover v4+v6 incl. Teredo/NAT64/6to4/IPv4-mapped forms. `privateGuardLookup` resolves once and dials the checked address (anti-DNS-rebinding).
- Bundle v1 = `{invite, circle?, circles?}`; extra circles are heads-only; older clients ignoring `circles` is an accepted downgrade (field not critical).

**Port consequence:** the invite seal is the one place the codebase uses plain ChaCha20-Poly1305 instead of XChaCha20-Poly1305 — a Rust port that uniformly uses XChaCha will fail invite interop silently. Flagged for the `p2p-envelope` crate plan.

### 2.9 `packages/core/src/v3/store.ts` (716 lines, full) — bearing on Agent 2's transport port

- `TrustStoreV3` over the `DocBackend` interface, `v3-`-prefixed documents.
- Replay claim/commit with REPLAY_MAX_ATTEMPTS 3 / REPLAY_MAX_ABANDONS 10 / claim TTL 120 s.
- Provisional-doc cache: 256 entries / 24 h TTL. Publish log maintained in-store.

**Bearing on Agent 2:** v3 persistence is backend-agnostic — the store never touches the filesystem directly. The transport port should preserve the DocBackend seam (see §2.12) rather than binding TrustStoreV3 to a concrete file layout.

### 2.10 `packages/core/src/v3/node.ts` (27 lines) and `index.ts` (55 lines)

- `FileTrustStoreV3` reuses the **v2** `FileDocBackend`; default dir `~/.p2p/v3`.
- `index.ts` is the v3 export surface only.

**Bearing on Agent 2:** there is one file backend shared by v2 and v3. Port it once (`ref` discipline: the existing file-backend organelle pattern), and both stores come with it.

### 2.11 `packages/core/src/v3/sanitize.ts` (75 lines), `redact.ts` (120 lines), `state.ts` (1,696 lines)

- `redactSecrets` lives in `redact.ts` (sanitize.ts also surfaces it); URL-userinfo redaction is linear-time (ReDoS-tested, §2.16).
- `state.ts`: `refreshIdentity` performs a bounded, per-relay-quota chain walk; pending-head narrowing; gap jumps only over unanchored history; reverify-for-approval branding. Consistent with the farbehind/gapjump/walkgaps tests (§2.16).

### 2.12 v2 internals — `packages/core/src/` (all read in full)

- `index.ts` (18 lines): header states the v2 client crypto core is **frozen, deleted in Phase 4**; v3 core is the `@peer2peer/core/v3` subpath; v2 wire formats live in `docs/protocol-v2.md`. **Port consequence:** v2 is a compat target, not a growth surface — port for interop, do not extend.
- `docbackend.ts` (29 lines): `DocBackend` interface (read/write/remove?/withLock?); `MemoryDocBackend` deep-copies through JSON.
- `errors.ts` (122 lines): full `RejectReason` union shared by v2+v3, incl. v3 identity/circle/cap reasons and `provisional`; `P2PError`/`fail`.
- `authz.ts` (133 lines): v2 two-sided `mayExchange`/`authorizeExchange` — rules owner / workspace / participant-friend / participant-workspace. **D9:** roster.org confers nothing unless the roster OWNER is attested in it (`ownerInOrg`). **H1:** sender-presented friendships count for the sender's side only; the viewer's side uses only the viewer's stored friendships; unfriends apply to both sides.
- `objects.ts` (632 lines): TYP registry incl. `p2p-devreg+jws`. TTLs: v2 device cert max 30 d, workspace attestation 24 h, invite 14 d, skew 300 s. Kartr-signed objects carry `iss:"kartr"`, typ checked before key lookup. `verifyDeviceSigned` verifies cert-first, then JWS vs cert `spk`, `kid == did`. `inviteHash = b64u(sha256(utf8(inviteJws)))`. `verifyFriendship` accept-window `[invite.iat − skew, invite.exp)`. `unfriendApplies` implements H1. Devreg proof-of-possession runs strong-key checks **before** signature verify (same ordering discipline as v3 device certs in Phase 1).
- `verify.ts` (478 lines): v2 `verifyIncoming` pipeline — decode → addressed-to-this-device → replay pre-check → revocation freshness (**fail closed >24 h stale, warn >1 h**; `REVOCATION_MAX_AGE_MS`/`REVOCATION_WARN_AGE_MS`) → sender cert from outer `fcert` → envelope signature → **atomic** `admitReplay` → open → proofs → two-sided mayExchange → commit. A per-(store,fdid) async lock serializes same-sender calls. D8: contact envelopes carry exactly one object and store nothing. `recordFriendship` is the ONLY way friendships enter the store and refuses unfriend-killed ones. `updateRevocations` stores only newer-by-iat lists.
- `truststore.ts` (276 lines): `DocTrustStore` over any DocBackend; mutations serialized in-process + backend `withLock`. Roster keeps highest ver per (iss,sid); same-ver different-JWS = conflict. `putRevocations` newer-iat only; same-iat refreshes `fetchedAt`. Replay merge = union of nonces / max seq, never overwrite. `putDeviceCert` keeps the longer-lived cert. `FileTrustStore` default dir `~/.ix/p2p`.
- `jwks.ts` (134 lines): `kartrKeyId(name) = b64u(sha256(utf8(name)))[:16]`; `parseJwks` skips non-OKP/Ed25519/non-sig keys, duplicate kid is an error; `JwksCache` 1 h TTL, refetch on unknown kid rate-limited to 30 s, **keeps verifying with stale keys when Kartr is unreachable**.
- `filebackend.ts` (321 lines): one `<name>.json` per doc; atomic write = temp file + fsync + rename + directory fsync; dir 0700 / files 0600. Cross-process `.lock` file holding `{pid, host, token}`; holder refreshes mtime every 5 s; stale = same-host dead pid or >30 s unchecked; breaking is serialized on `.lock.break` with re-judgement; the lock is created **with content** via hard-link (COPYFILE_EXCL fallback) so it is never observed empty. LOCK_TIMEOUT_MS 10,000 / LOCK_STALE_MS 30,000 / LOCK_REFRESH_MS 5,000.

**Bearing on Agent 2 (transport/persistence port):** the `DocBackend` + `FileDocBackend` pair is the single shared persistence seam for both v2 and v3 stores. Its lock protocol (content-bearing lock creation, mtime refresh, dead-pid/age staleness, serialized breaking) is behaviour, not implementation detail — cross-process replay admission depends on it (proven by test, §2.17). A Rust port must reproduce these semantics or run one process per store directory.

### 2.13 `docs/architecture.md` (48 lines) and `docs/concepts.md` (148 lines)

- Architecture: core never imports an extension; extensions add information or badges, **never authorization**; v2 never enabled alongside v3. This matches the OPERATION IX authority constraint exactly — the upstream layering already enforces the Diogenes-boundary rule.
- Concepts: plain-language tour incl. project boundaries, person-only command gates, graph targets, graph memory, message history. No wire facts; nothing contradicts Phase 1.

### 2.14 `packages/ext-ix/SPEC.md` (785 lines, full) — conflict tiers

- Kinds: `x:ix.note`, `x:ix.subgraph`, `x:ix.impact`; state kind `x:ix.footprint` with ttl 600 s.
- **§9 conflict tiers (exact):**
  - same symbol = **high**
  - depends (mine↔theirs via ring 1) = **medium**; **high** when the relation is `call` and risk is high/critical
  - same file = **medium**
  - same area = **low**
  - transitive via ring 2 = **low**
- §8.6 hashed names: `K = sha256("p2p/ix-footprint/v1|" + remote + "|" + rootCommit)`; tokens are `h:` + first 22 chars of b64u(HMAC-SHA256(K, m)), with `m` = `"f|"…` / `"s|"…` / `"c|"…` per kind. Names are hashed **by default**; plain names are opt-in via a MAC-signed local setting.
- Consent: received content is never auto-imported or auto-resolved.

**Port consequence (Agent 3/4 boundary):** the footprint token derivation is a wire format — Agent 1's `p2p-crypto` must expose HMAC-SHA256 + the exact `K` schedule so the Ix-RS structural side computes identical tokens.

### 2.15 `packages/core/src/v3/__tests__/` (all read in full)

Suites: fixtures, admission (T1 per-relay quotas; T2 foreign-key junk filtered pre-curve-work), compat (crit rule; future kinds verified+replay-recorded, never parsed), circles, device, fairness (S1–S4), farbehind (#67 chain walk, walk anchors, unconnectedRelays attribution), firstcontact (#79 L5 replacement held back when a newer head adds a device over unanchored history; heldBackBy/heldBackFor/heldBackHead reporting), friends (H1 end-to-end), gapjump (N6–N9: jumps never adopt rejected versions; reverify branding 10-min window; provisional cache holds relays only), genesisreplay (#74 stray genesis), hardening (M1–M4/L1–L9), identity, identitydoc, incoming, link, lows (freshness requires a **majority of listed relays**; hash-first admission), pendingrelays (#78), proofs, prunedreplay (#81), receipts (outcomes exactly {shown, held, declined, expired, ended}; `msg.rcpt` id shape), redact + redact-redos (linear-time redaction), refreshdos (R1/R2: jump carries a revocation denylist; refresh work linear-bounded), relay, rereview (N1–N5), rotation (terminal version: no child/merge/jump, `identity-rotated`), sanitize-store (FileTrustStoreV3 0700/0600 round-trip), status-agents (agents.v1 caps: ≤8 agents, ≤10 files, 80-char task, depth flattened to 2), status-compat, storedthief (#92 addForkRoot proof conditions), walkgaps (#35/#65 pending-head narrowing), xstate (extension state ttl bounds; `extensionKindCap` = `<kind>.v<n>`).

**Corroboration (load-bearing for §3):** the tests assert the Phase 1 wire strings literally —
- `incoming.test.ts`: AAD `p2p/v3|${from}|${fdid}|${to}|${tdid}|${own}|s1|${seq}|${ts}|msg`; KDF info `p2p/v3/msg|${fdid}|${tdid}`.
- `relay.test.ts`: relay-auth message `p2p/v3/relay-auth|${RELAY}|${nonce}`.
- `identity.test.ts`: `userId = "p2p:" + b32(sha256(ik))`; `did = "d_" + b32(sha256(spk))[:26]`; BIP-39 all-zero-entropy phrase ("abandon"×23 + "art").

### 2.16 `packages/core/src/__tests__/` v2 suites (all read in full)

- fixtures (FakeKartr authority), authz, crypto (RFC 8032 / RFC 7748 / RFC 5869 known answers; **a torsioned-R signature is accepted by noble with zip215:false but rejected by core's ed25519Verify — direct test evidence for the strict-verify claim**; verify memo caches successes only), encoding (b64u/b32 canonical strictness vs RFC 4648), contact (D8), envelope (v2 AAD asserted as `p2p/v1|from|fdid|to|tdid|own|sid|seq|ts|kind`; replay window checked against a reference-set model), jws (verify over exact received bytes incl. non-canonical JSON), keys (v2 keystore service `ix-p2p`; secret = signing‖agreement 64 bytes b64u), objects (`kartrKeyId` known answer), roster-org (D9 Mallory attack end-to-end).
- `security.test.ts` (331 lines): H1 regression suite — a re-signed accept for a burned invite is rejected (`viewer-unfriended`); a `*` invite issued before an unfriend cannot re-friend on either side; unfriend/sync/failed carrier envelopes store nothing; a genuinely new invite after an unfriend re-friends. M1: concurrent duplicate delivery accepted exactly once; replay check-and-record is atomic; the store merges replay records instead of overwriting. D7: sliding window end-to-end, incl. survival across a FileTrustStore restart and cross-instance merge. L4: revocation freshness fail-closed at 24 h / warn at 1 h (test-level confirmation of §2.12); a stored friendship dies when a signer's cert expires. L6: size caps enforced (16 KiB non-envelope JWS, 64 KiB envelope). Small-order keys: device certs and devreg proofs with identity-point/low-order keys rejected — including a forged devreg proof (R = identity, S = 0) that a bare cofactored check would pass.
- `truststore.test.ts` (283 lines): the §2.12 store semantics against both Memory and File backends — roster highest-ver/conflict, `*` invite binds once, revocations newer-only with same-iat `fetchedAt` refresh, replay merge-never-overwrite, cert longest-lived wins, 20-way concurrent writers serialized. File backend: two stores on one directory lose no updates and admit a replay exactly once between them; stale lock from a crashed process is broken; dir 0700 / files 0600 / no temp files left. Lockfile suite: failed writes leave no temp file; a slow live holder whose lock looks old is NOT broken (mtime refresh works); 8 waiters racing to break a dead holder's lock proceed one at a time; a lock never exists empty (incl. EPERM/EISDIR no-hard-link filesystems via exclusive copy); an NFS-retransmit EEXIST bearing our own token is treated as ours; release removes only our own lock. Default dir confirmed `~/.ix/p2p`.
- `verify.test.ts` (373 lines): the full `verifyIncoming` rejection matrix (forged Kartr signature, expired cert, revoked device, revoked inviter ending a stored friendship, kid mismatch, typ confusion both directions, not-participant, unfriended, workspace-mismatch, replayed seq/nonce, D6 late-delivery window — future >10 min rejected, age >24 h 10 m rejected, stale roster, roster-owner mismatch, wrong recipient, fcert mismatches, no-roster, invite-already-bound) plus the invariant **rejections leave no state behind**, and the two-user cross-org scenario run end to end (invite → accept → share → chat both ways → unfriend → both directions rejected, `viewer-unfriended` on the return path).

**No test file contradicts any Phase 1 wire-compat claim.**

---

## 3. Wire-compat verdicts after the complete read

| Phase 1 claim | Verdict | Basis |
|---|---|---|
| ID derivations (`userId = "p2p:" + b32(SHA-256(ik_pub))`; `did = "d_" + b32(SHA-256(spk))[:26]`) | **PROVEN** (unchanged) | Source (Phase 1) + literal assertions in `identity.test.ts` (§2.15) |
| Envelope key schedule / AAD / KDF strings (X25519 static-ephemeral IKM, HKDF-SHA256 salt=nonce, info `"p2p/v3/msg|" + fdid + "|" + tdid`, XChaCha20-Poly1305, AAD `"p2p/v3|" + from\|fdid\|to\|tdid\|own\|sid\|seq\|ts\|kind`) | **PROVEN** (unchanged) | Source (Phase 1) + literal assertions in `incoming.test.ts` (§2.15); v2 analogue `p2p/v1|…` AAD asserted in v2 `envelope.test.ts` (§2.16) |
| JWS profile (EdDSA, typ checked before key lookup, `crit` rejected, verify over received bytes, 16 KiB / 64 KiB caps, `jwsHash = b64u(SHA-256(utf8(j)))`) | **PROVEN** (unchanged) | Source (Phase 1) + `jws.test.ts`, `compat.test.ts`, L6 cap tests in `security.test.ts` (§2.15–2.16) |
| Relay-auth format (`Ed25519_spk("p2p/v3/relay-auth|" + canonicalRelayUrl + "|" + nonce)`) | **PROVEN** (unchanged) | Source (Phase 1) + literal assertion in `relay.test.ts` (§2.15) |
| Live interop with upstream nodes | **UNKNOWN** | Nothing was executed (task constraint); requires the Phase 2 compat harness run |
| ed25519-dalek strict-verify equivalence with core's noble-based strict verify (zip215:false + R torsion check) | **UNKNOWN** | Test evidence shows the *behaviour* required (§2.16 crypto tests); dalek-side equivalence requires execution |

### New wire facts added by Phase 1b (not in Phase 1, all PROVEN from source)

1. **P4 invite seal uses plain ChaCha20-Poly1305 (RFC 8439), not XChaCha** — `shortcode.ts`, §2.8. Plus the full invite string set: `"p2p/v3/invite-id|"`, `"p2p/v3/invite-key"`, `"p2p/v3/invite|"`, `"p2p/v3/relay-admit"`.
2. **ext-ix footprint token schedule** — `K = sha256("p2p/ix-footprint/v1|" + remote + "|" + rootCommit)`, `h:` + b64u(HMAC-SHA256(K, m))[:22] — SPEC.md §8.6, §2.14.
3. **v2 `kartrKeyId(name) = b64u(sha256(utf8(name)))[:16]`** — `jwks.ts`, with a known-answer test (§2.16).
4. **v2 envelope AAD prefix is `p2p/v1|…`** (v3 is `p2p/v3|…`) — v2 `envelope.test.ts`, §2.16.

### Corrections to Phase 1 (minor, non-substantive)

- `shortcode.ts` lives in `packages/p2p/src/`, not `packages/core/src/` as §7 implied (§2.8).
- Phase 1's pin status UNVERIFIED → **PROVEN** (§1).
- No Phase 1 finding was contradicted by any file read in Phase 1b.

---

## 4. Coverage statement

Phase 1 §7's unread list is now fully read: protocol.md tail, threat-model tail, identitydoc.ts tail, circles.ts body, keystore.ts tail, v3 state/store/node/index/sanitize/redact bodies, codes.ts, shortcode.ts, all v2 internals, docs/architecture.md + concepts.md, ext-ix SPEC.md, and the complete v2+v3 test suites beyond the vector harness (the vector harnesses and data files were read in Phase 1 and are excluded from the unread list by the task definition). Read coverage for Agent 1's Phase 1 scope: **COMPLETE**. Execution-based claims (live interop, dalek parity, benchmark figures) remain UNKNOWN by design and belong to Phase 2.
