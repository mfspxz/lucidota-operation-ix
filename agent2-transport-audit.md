# OPERATION IX — Agent 2 Audit: Peer2Peer Transport, Persistence & Factory Integration

- **Agent:** 2 of 4 (Peer2Peer transport, persistence, factory integration)
- **Upstream:** `ix-infrastructure/Peer2Peer` @ `cddb24722a94211ff2e091a6a885961cbcd89ffd` ("feat(p2p): OS keychain backend for identity and device keys (#8) (#103)")
- **Source read from:** `~/workspace/operation-ix/peer2peer-transport/` (own clone, pinned commit, detached HEAD)
- **Date:** 2026-11-27
- **Verdict key:** PROVEN = read in source/spec at the cited location · DISPROVEN = source contradicts the claim · UNKNOWN = not established by what was read. No benchmarks were run or invented; upstream's own published measurements are labelled as upstream claims, not verified here.

## Read manifest (done-means-read accounting)

Read in full: `docs/architecture.md`, `docs/concepts.md`, `packages/relay/src/server.ts` (entire, ~2,100 lines, two paged reads), `packages/relay/src/sqlite-store.ts` (entire), `packages/relay/src/config.ts` (entire), `packages/p2p/src/relay-client.ts` (entire), `packages/p2p/src/outbox.ts` (entire), `packages/p2p/src/sync.ts` (entire), `docs/future/public-relay.md` (entire).

Read partially (head sections + headers, enough for this layer's interfaces; remainder declared unread):
- `docs/protocol.md` — read from the start through the §5 relay sections, §6–§8, and the Draft-3 additions P1/P2 and most of P3 (three paged reads, offsets 0 / ~392 / ~655 boundary). **Unread tail:** the end of the P3 implementation-readings (rotation readings continuation) and the closing roadmap/open-questions material. Rotation is Agent 1's layer; the transport-relevant P3 readings (provisional documents, refresh bounds, restricted connections) were in the read span.
- `packages/p2p/src/state.ts` lines 1–220 (the header inventory names every stored document; the rest is type definitions).
- `packages/p2p/src/watch.ts` lines 1–180, `packages/p2p/src/history.ts` lines 1–90, `packages/p2p/src/receipts.ts` lines 1–90, `packages/relay/src/members.ts` lines 1–120, `packages/relay/src/links.ts` lines 1–80, `packages/relay/src/identity.ts` lines 1–110, `packages/relay/src/store.ts` lines 1–110, `packages/core/src/v3/store.ts` lines 1–110, `packages/ext-ix/src/conflicts.ts` lines 1–120, `packages/ext-ix/src/overlap.ts` lines 1–100.

Not read (out of this layer or Agent 1/3/4 territory, declared so nobody mistakes coverage): `docs/protocol-v2.md` (v2 was never enabled), core crypto/envelope internals (`packages/core/src/crypto.ts`, `envelope.ts`, `v3/envelope.ts` — Agent 1), `packages/codex-bridge/**`, `mods/claude/**` internals, all test bodies (listings only), Ix backend anything (Agents 3/4).

**Process note:** the clone tripped a platform execution-risk flag on the exec result that delivered it. Per the ruling, nothing from the clone was executed, built, installed, or run through git again; every line below comes from plain file reads only. Upstream's tests were therefore NOT run by this agent — compatibility-test harvesting is a Phase-2 task, not a claim here.

---

## (a) Transport topology and relay protocol, as implemented

### Topology: there is no relay-to-relay federation protocol — PROVEN

The single most important structural fact for the port: **relays never talk to each other.** There is no inter-relay frame, no gossip, no forwarding, no shared state. The frame set a relay answers is closed and client-only (`packages/relay/src/server.ts`, `RELAY_FRAMES`):

```
auth, link-put, link-get, invite-get, send, ack, revoke, identity,
link-open, invite-put, invite-del, invite-list, circle-put
```

"Federation" in Peer2Peer is a **client-side** construction, in four parts:

1. **Multi-relay fan-out.** Each user lists 1–5 relays in their identity document (protocol §5.8). Receivers hold connections to *all* of their relays (`RelayPool`, `packages/p2p/src/relay-client.ts`). A sender delivers each envelope to **up to 3 of the recipient's relays** (`MAX_SEND_RELAYS = 3`, relay-client.ts; protocol §5.8). Duplicate copies arriving via different relays are deduplicated by the receiver's replay window, so fan-out is idempotent.
2. **Identity documents as the federated directory.** The hash-chained identity document (§2.5) is published to every listed relay and fetched back over HTTP from *every* listed relay (`fetchTips`/`fetchChain`, relay-client.ts; §5.6 API below). Forks are first-class: clients keep both branches and authorise against the **intersection** of their device lists.
3. **Invite-carried bootstrap.** Invite links and short codes carry the inviter's identity document and relay list (§3.1, P4), so a new peer learns the federation entry points from the invite itself. There is no built-in or public relay (architecture.md; `docs/future/public-relay.md` is explicitly "not planned for launch").
4. **Members-only relays following a circle.** A relay can be configured with `RELAY_ALLOW_CIRCLE`; members push circle versions to it with `circle-put` frames and the relay verifies the chain itself (core `CircleChain`) and admits exactly the circle's current members (`packages/relay/src/members.ts`, `onCirclePut` in server.ts). This is the only relay-side group state that exists.

### The relay process

One Node process, one SQLite file, WebSocket + HTTP on one listener, optional separate localhost metrics listener (`packages/relay/src/bin.ts`, `server.ts`). Deployment shape upstream: Caddy (TLS, automatic certs) in front, relay on a private network, hardened Docker compose or a single Fly machine with `--ha=false` — **single writer by design** (`deploy/relay/`, `docs/future/public-relay.md`). Configuration is defaults → optional `small` preset → JSON file → env vars (`config.ts`); the members-only allowlist reloads on SIGHUP / allow-file change without restart (bin.ts).

### Connection and authentication (§5.2, server.ts `onConnection`/`onAuth`)

- Transport: `wss://<host>/v3` (canonical URL form, §5.1), JSON text frames, one object per frame, max 96 KiB (`frameBytes`).
- Relay sends `{"t":"hello","relay","nonce","pow","limits"}`. The client **must** verify `hello.relay` equals the canonical URL it dialled (review H5; `checkHelloRelay` in relay-client.ts) and replies `{"t":"auth","cert","sig"}` where `sig = Ed25519_spk("p2p/v3/relay-auth|" + relay + "|" + nonce)`.
- Relay verifies the device certificate (§2.3 rules 1–5, plus rule 6 when it holds the issuer's document), then binds the connection to mailbox `(iss, did)`. `did` is derived from `spk`, so only the key holder can claim it; a relay rejects a second `iss` for a known `did` (`deviceIssuer` binding in the store).
- **Restricted connections:** a certificate valid under rules 1–5 for a device the held document does *not* list gets `{"t":"ok","restricted":true}` — no mailbox, only `identity` frames accepted, 60 s upgrade deadline (`restrictedTimeoutSec`). This is the §2.7 backup-restore path: the restoring device publishes the version that lists it, and `promoteRestricted` upgrades the connection. A device a held version *did* list and no longer does is refused outright (revoked, §(b)).
- Every connection dies at its certificate's expiry (close code 4003, re-armed timers in `armCertExpiry`); auth failure is 4001; unauthenticated connections are timed out (`unauthTimeoutSec`, default 15 s) and capped separately so link/invite pollers can't crowd out authenticated clients.
- Connection-pool fairness is heavily engineered: per-IP caps (IPv6 by /64, higher IPv4 NAT allowance), a global cap with a victim-selection policy that only evicts from over-quota address buckets (`poolVictim`), per-userId caps (16), and ~28 named rate limiters (`LimiterName` in server.ts; defaults in `DEFAULT_LIMITS`, config.ts).

### Send path (§5.4, server.ts `onSend`) — check order matters

1. Envelope parses, ≤ 64 KiB, `env.to == to`, `env.tdid == tdid`.
2. **Relay policy beyond the spec:** the connection may only send its *own* device's envelopes (`env.from == auth.iss && env.fdid == auth.did`) — a captured envelope can't be replayed into this relay by someone else.
3. Members-only relays refuse mail for non-admitted recipients; sender rule-6 allowlist is re-checked from the cached identity index (a sender revoked mid-connection is kicked).
4. Rate limits *before* any signature work: 120 sends/min per `env.from`, byte budgets per connection (8 MiB/min) and per IP (32 MiB/min).
5. `fcert` verified (§2.3 rules 1–5; byte-identical to the auth cert is reused) and the envelope signature verified under `fcert.spk`.
6. **With a cap:** cap verified (`verifyCapForSend`: `cap.iss == to`, `cap.sub ∈ {from, "*"}`, relay listed, kind allowed, unexpired), then store state checked — revoked flag and `uses` counter, keyed by `sha256("p2p/relay/cap|" + iss + "|" + capid)` so the store never holds a readable cap. Signer device must still be in the issuer's allowlist.
7. **Without a cap:** only `kind == "contact"`; rate-limited per sender (60/h), per (sender, recipient) pair (3/h) and per source IP (120/h); proof-of-work when `hello.pow > 0` (`H(env_bytes || pow)` leading zero bits).
8. Quotas are checked *before* the mailbox lookup, and every failure in steps 6–7 returns the **single code `undeliverable`** — a cap-less contact to an unknown mailbox is answered `sent` and silently dropped (server.ts `onSend` tail), so the relay is not a mailbox-existence oracle. Metrics are likewise aggregated so outcomes a sender can't distinguish on the wire aren't distinguishable in `/metrics` either.

### Store-and-forward and delivery (§5.4, server.ts `storeAndDeliver`/`pump`/`onAck`)

- Envelopes are stored per mailbox `(to, tdid)` until acked or **7 days** (`retentionSec`), mailbox caps 10,000 envelopes / 64 MiB, oldest dropped first (`putEnvelope`).
- Before storing, an eviction cascade runs inside one store transaction (see §(b) fairness).
- Delivery: on auth and on each store, `pump()` pages the mailbox in rid order (page 64) with a 1 MiB buffered-amount high-water mark. The wire `rid` is the internal rid **AES-128-ECB-encrypted under a per-process key** (`wireRid`), so rids are opaque, stable across redelivery, and meaningless after restart.
- Client acks with `{"t":"ack","rids":[...]}` (≤ 1024); the store deletes only rows belonging to that connection's own mailbox. Un-acked envelopes are redelivered on reconnect; the receiver's replay window drops duplicates.
- Once the backlog present at auth time has been sent, the relay sends `{"t":"caught-up"}` once per connection. It carries no authority — it only lets short-lived clients stop waiting (relay-client.ts `drain()` ends the backlog wait on it, with a quiet-period fallback for older relays).

### HTTP surface (§5.6, server.ts `onHttp`/`identityRoute`)

- `GET /healthz` (store ping), `GET /.well-known/p2p-relay.json` (protocol minor, frames, features, limits, pow, operator contact, `access: open|members`), `GET /metrics` only with a bearer token (otherwise on the separate localhost listener).
- `GET <path>/identity/<userId>` → head document; `/tips` → every branch tip; `/chain?to=<jwsHash>&n=<≤64>` → walk back along `prev`/`merge`. A relay serves only documents whose `relays` list includes its own canonical URL. On members-only relays, non-members' documents 404 exactly like unknown ones.

### Link and invite mailboxes (§5.7, P4)

- **Link mailboxes** (`links.ts`): in-memory only, 10-minute TTL, one `req` slot (≤ 4 entries) + one `resp` slot, entries ≤ 16 KiB. Opened by an authenticated device (`link-open`); `link-put`/`link-get` are **unauthenticated** and per-IP rate-limited — knowledge of `lid` (derived from the 16-byte link secret) is the only access control, and contents are MAC'd/sealed end-to-end (§2.4). Byte budget is *reserved at open* so puts into an open mailbox are never refused for space.
- **Invite mailboxes** (P4, server.ts `onInvitePut/Get/Del/List`): an authenticated device stores a sealed blob under a `lid` (hash of the code secret); anyone may **take it once** — there is deliberately no non-consuming read, so an intercepted code is noticeable. Misses are rate-limited much harder than gets. On members-only relays an invite can carry an `admit` grant: redeeming the code provisionally admits the redeemer for `inviteAdmitSec` (default 7 days) unless the sponsor stops being a full member (`members.ts`: grants and provisionals persist in the store's `meta` table as JSON, bounded per sponsor and in total).

### Members-only mode (`members.ts`)

Admission = allowlist ∪ current members of the followed circle ∪ provisional invite redeemers, minus a deny list that overrides everything. If the followed circle's head turns `policy: "open"`, the circle admits **nobody** until it is invite-only again (an open circle would admit the public) and the relay raises `attention: true` in its info document. Any admission change runs `enforceMembers()`, closing live connections of userIds no longer admitted.

---

## (b) Storage schema/format and conflict model

### Relay store (`packages/relay/src/store.ts`, `sqlite-store.ts`)

Two implementations of one `Store` interface: `SqliteStore` (production) and `MemoryStore` (tests/ephemeral). SqliteStore uses **`node:sqlite`** (built into Node ≥ 22.13 — no native dependency), WAL mode, `secure_delete = ON` (acked/expired envelopes are overwritten, not left in free pages), `synchronous = NORMAL`, schema version 1:

| Table | Contents |
|---|---|
| `devices` | `did` PK, `iss`, `last_seen`, `evictable` flag (partial index on evictable rows) |
| `envelopes` | `rid` INTEGER PK AUTOINCREMENT, `mbox_to`, `mbox_did`, `src`, `size`, `received_at`, `env` — the 64 KiB `env` column is **last**, so routing queries never touch overflow pages; indexes on `(mbox_to, mbox_did, rid)`, `(received_at)`, `(src, mbox_to, mbox_did, rid)`, `(mbox_to, src, rid)` |
| `totals` | `(kind, key, bytes, n)` counters — kinds `all`, `mbox`, `rcpt`, `src`, `rsrc`, `smbox` — maintained **in the same transaction** as every insert/delete, so no hot path ever aggregates over `envelopes`; rebuilt only in `init()`, in yielding chunks |
| `caps` | `key` = hash of (iss, capid), `revoked`, `uses`, `updated_at` — the store never holds a cap or the friend graph in readable form |
| `identity_docs` | `hash` PK, `iss`, `ver`, `prev`, `merge`, `devices` (JSON), `iat`, `exp`, `received_at`, `jws` |
| `identity_index` | per-userId derived state: head hash/ver/exp, tips (JSON), allowed devices (JSON), allowlist cap, tombstone `left_at` |
| `allowed_devices` | `(did, iss)` — the rule-6 allowlist, materialised from the index |
| `identity_seen` | `(iss, did, at)` — dids of discarded history, kept 91 days (longer than any cert) so a discarded/replaced history can't re-admit a revoked device |
| `invites`, `invite_iss`, `invite_evicted` | P4 blobs, per-issuer byte counters, eviction tombstones (so an inviter can tell "evicted" from "taken") |
| `meta` | schema version; members-only state (circle chain, grants, provisionals) as JSON |

`src` is a **keyed hash of the sender's IP bucket under a key held only in process memory** (`srcTag`, server.ts). After a restart the key is gone; old tags become anonymous groups that still group one sender's rows, so source-first eviction stays fair across restarts (store.ts header, R-M1). Nothing on disk links an envelope to a network.

WAL management is a design point of its own: checkpoints run on a **dedicated worker thread** (PASSIVE checkpoints, so commits never stall on checkpoint I/O), with a watchdog that re-enables SQLite autocheckpoint and restarts the worker on stall or WAL > 256 MiB, and a backup-marker protocol so a running backup's snapshot doesn't trip the watchdog (sqlite-store.ts). Startup `init()` rebuilds totals/allowlist/evictable flags in 2,000-row chunks that yield to the event loop.

**Sweeps** (server.ts `sweep()`/`expire()`, on `sweepIntervalSec`, default 300 s): expired envelopes in adaptive batches (~10 ms of work per step), cap state after 91 days, non-tip identity versions after 90 days / 128 per userId, device bindings after 90 days unseen, link mailboxes on TTL, identity tombstoning (below).

### Client store (protocol §6; `packages/core/src/v3/store.ts`, `packages/p2p/src/state.ts`)

`P2P_HOME` (mode 0700, files 0600, atomic writes, **one cross-process lock** — v2's C7/C14 FileTrustStore rules — so `p2p watch` and short commands coexist):

- **Core trust store** in `<home>/v3` (FileDocBackend JSON documents; everything stored was verified before being written; the store does no cryptography): identity chains per user (every branch), friendships, unfriends, blocks, **circles** (chain, membership statements per member, applied proposal nonces, `joinedByMe`, removed-member records), rosters, caps issued and held, **replay windows** (kept ≥ 7 d 10 m after last admit), petnames, outgoing invites, device-cert cache, the owner's publish log.
- **CLI documents** in `<home>/cli` (state.ts header inventory): `keys` (device secrets; OS-keychain backend keeps only the public part in the file — the pinned HEAD commit), `self`, `sessions`, `seq` (per-`(own, sid)` envelope sequence counters), `peers` (latest status per session), `held`, `events` (bounded accepted-event log that watch prints from), `outbox`, `receipts`, `projects` + `sessionProjects`, `xstate` (+ per-sender docs), `codes`/`redeemed`/`admits`, rotation state, and message history.
- **Sender outbox** (`outbox.ts`): stores the **sealed envelope itself, never the intent** — a retry sends identical bytes, so a copy a relay did store (whose answer was lost) is dropped by the recipient's replay window; no retry can double-deliver. `<home>/cli/outbox.json`, id = SHA-256 of the envelope, 7-day TTL matching the envelope age limit, caps 200 items / 4 MiB total with a per-recipient fair share (1/10 items, 1/8 bytes; halved when crowded), backoff 15 s doubling to 30 min, retried by `p2p watch` and by any send. **Re-authorisation before every retry** (`stillAllowed`): recipient blocked / friendship or co-membership ended / roster changed / device left the current identity document / identity rotated / session's project audience narrowed → dropped as `refused`, with fresh caps taken at retry time, never the sealed ones. A queued envelope the session's seq has outrun by more than `REPLAY_WINDOW − 64` is refused at queue time and expired at flush time.
- **Message history** (`history.ts`, concepts.md): local only, never synced or relayed. Index + segments (≤ 256 KiB) sealed with ChaCha20-Poly1305 under a dedicated key (`<home>/cli/history.key`, 0600; the document name is bound as AAD so segments can't be swapped). Default retention 30 days / 8 MiB, pruned on every write, oldest first. Copy-on-write segment replacement; a segment that fails to open is set aside as `history.bad-*`, never silently dropped. Read access is person-gated; a session reads only its own records since its current binding.

### Conflict model

There is no single "merge" — each replicated object has its own deterministic rule, and all of them are designed so every honest client converges from the same set of signed objects:

1. **Identity document forks** (§2.5): two validly `ik`-signed versions with the same `(iss, ver)` are a fork, *not* treated as compromise. Clients keep both branches; the effective allowlist is the **intersection** of the tips' `devices` (and `keyholders`), so a revocation in either branch applies. Resolution is a **merge version**: `ver = max(tips)+1`, `prev` = higher tip, `merge` = other tip; a merge may never add or re-add a device (its devices must be ⊆ the intersection), and clients accept it only when both parents verify. Relay side (`identity.ts`): every branch is kept (≤ 4 tips, ≤ 128 versions); an unanchored history (no ver-1 root held) may be replaced by a higher non-chaining version, but the new root's allowlist is **capped by intersection with the previous allowlist** until something chains onto it, so replaying an old document can't re-admit a revoked device. A document that drops the relay itself (chaining from the head or merging all tips) is the owner *leaving*: documents are deleted but a **tombstone** keeps the last allowlist and head version (91 days), so deletion never re-opens auth.
2. **Circle chain forks** (§3.3): a sibling version can replace the client's branch only if signed by the *current head's* owner, and only for versions after the latest transfer — everything at or before a transfer is final. A sibling carrying a `transfer` beats one without, whatever the hashes; two different transfer siblings = owner equivocation → the circle **freezes** at their parent and the user is alerted. Between ordinary siblings, every client picks the **lowest `jwsHash`** — same inputs, same chain, no coordination.
3. **Membership statements** (§3.3): per `(member, cid)`, highest `n` is current; ties break `leave` > `join`, then lowest `jwsHash`. Devices keep `n` in step via `sync`.
4. **Replay/sequence conflicts** (§4.4): per-`(fdid, own, sid)` 512-entry sliding seq window with atomic check-and-record. The reference client *claims* an envelope atomically before applying it; concurrent copies (another relay, another process) wait on the claim rather than double-applying; a dead holder's claim is taken over by redelivery; after 3 attempts an envelope is recorded as given up (acked, never applied) so a poison envelope can't loop for the whole 7-day retention.
5. **Storage pressure conflicts** (relay): deterministic fairness, not first-come-first-served. Eviction order (server.ts `storeAndDeliver`, `EvictPolicy` F-6): a source over its stored-bytes share loses **its own oldest first**; then the recipient's oldest past `recipientMaxBytes` (256 MiB), choosing the source group that is over its fair share (`floor = max(4096, quota/16)`, else the largest); then globally past `storeMaxBytes` (4 GiB target, 5 GiB hard ceiling → `undeliverable`). Invite storage evicts expired first, then the newest invites of the largest holders. Filling the relay churns the biggest mailboxes instead of refusing everyone.
6. **File conflicts — detection only, no merge machinery.** Peer2Peer transports **no file content** (PROVEN: no file-transfer kind exists in the §4.3 kinds table). "Conflict" here means *awareness*: core compares the `files` lists in `status` envelopes — two sessions changing the same file are flagged. The Ix extension adds (i) **semantic conflicts** (`ext-ix/src/conflicts.ts`): for each file I'm changing, the *local* Ix graph (`ix around <file>`) says who calls/uses/tests/imports it; where that neighbourhood meets a file a peer's session reports changing, flag in both directions — only the local graph is asked, nothing is sent; (ii) **footprint overlap** (`ext-ix/src/overlap.ts`): the `x:ix.footprint` state kind (§(c)) carries per-actor changed symbols/files plus ring-1/ring-2 dependencies, compared locally in tiers T1 same-symbol (high) → T2 depends (medium) → T3 same-file (medium) → T4 same-area (low) → T5 transitive (low), with names compared as HMAC tokens under a repository-derived key so a hashed peer body never has to be revealed. The output is a notification line for the user/agent — explicitly "information, never an authorisation decision" (conflicts.ts header). Any actual merge resolution is the users' own tools' problem, by design.

---

## (c) Presence and discovery mechanism

**There is no server-side presence** (v3 change V6). A relay knows only connection state and mailbox ids; it cannot see who is "online" in any richer sense, and its metrics are aggregated to avoid becoming a presence oracle (server.ts `registerMetrics` comment).

Presence is an **envelope kind**: `status` (§4.3), end-to-end encrypted to exactly the session roster's audience (§4.2), plaintext `{status: {state: "busy"|"idle", label, repo?, branch?, mode?, summary?, files?, summaryAt?, caps?, agents?}}`.

- **Cadence/liveness:** a sender emits `status` on state change and otherwise **every 60 s** while running; a session counts as **live for 150 s after the `ts` of its last status** — judged by the envelope timestamp, not arrival, so a relay that holds a status back cannot make a dead session look live.
- **Only the session's owner may send its `status`/`idle`/`roster`** (`from == own`; anything else is rejected `not-session-owner`). Participants may send `msg` and extension event kinds only.
- **Discovery of people** is the identity layer, not a directory service: userIds are self-certifying (`p2p:` + fingerprint); you learn someone's relays and devices from their identity document, which you first obtain from an invite (link, short code, or a friend's `sync`/`contact`) and thereafter refresh from their relays over the §5.6 HTTP API. Clients refresh friends' and circle-mates' documents **at least every 10 minutes from every listed relay** (§2.5) — that refresh is also what spreads revocations.
- **Discovery of sessions** is roster + status: a session is visible exactly to its roster audience (its project's policy intersection, §6/concepts "Projects"). The client keeps the latest status per `(own, sid)` in the `peers` document (state.ts).
- **Capability discovery:** `status.caps` (≤ 16 entries, strict charset) advertises what a session understands — `proto.3.<minor>`, `receipts.v1`, `xstate.v1`, `agents.v1`, extension caps like `x:ix.footprint.v1` — and the identity document's `dinfo` does the same per device. A sender sends anything defined after protocol 3.0 **only on positive evidence** (live status, `dinfo`, or every live session of the user). A cap is a hint about what to send, never authorisation (§4.3).
- **Extension state kinds** (`xstate.v1`) are presence-adjacent: a declared state kind (e.g. `x:ix.footprint`, ttl default 600 s) is latest-value-per-`(sender, session, kind)`, sent to the status audience only, never logged, never toasted, never shown to a model; dropped when the session stops being live or the ttl passes. Hard receiver caps: ≤ 8 kinds/session, ≤ 64 values and 64 KiB per sender, ≤ 512 values total, per-(sender, session) rate windows — with eviction charged to the sender holding the most, so one sender can't push out everyone else's state.
- **Idle notification:** the `idle` kind plus local notify-when-idle subscriptions (`subs` document; `p2p watch` runs `expireSubs` on a 60 s tick).
- **The long-lived client process** is `p2p watch` (watch.ts): it holds the RelayPool with reconnect backoff 1 s → 30 s (relay-client.ts `BACKOFF_MS`), handles deliveries serially through one handler queue (an envelope is acked on the connection it arrived on, only after handling; a "keep" verdict is retried on the same connection with doubling backoff up to 10 times), flushes the outbox on its retry tick, re-publishes the identity document before expiry, renews open-circle join caps, and prints accepted events as JSONL from the shared event log with a per-session cursor file that advances only after the line reaches stdout.
- **Subagents are presence too:** `agents` in a status (cap `agents.v1`) lists up to 8 subagents `{id, parent?, type, task, state, files?, wt?, branch?, at}` — flattened to depth 2, no prompts/transcripts/runtime ids/absolute paths — and is included for a recipient only when every live session of that user advertises `agents.v1`; otherwise the working agents are folded into the summary as `(+N agents)`.

---

## (d) Directive §3 feature list: implemented vs stub vs absent

| Directive §3 feature | Verdict | Evidence |
|---|---|---|
| Identity and device authorization | **IMPLEMENTED** (protocol/crypto detail is Agent 1's audit; transport side read here) | Cert-bound relay auth (§5.2), rule-6 allowlist enforcement at auth/send/delivery time, restricted restore connections, live-connection kicks on revocation (server.ts `onAuth`, `enforceAllowlist`) |
| Cryptographic envelopes | **IMPLEMENTED** | §4.1 format; sealing/AAD/KDF are core (Agent 1). Transport treats envelopes as opaque JWS ≤ 64 KiB |
| Encrypted messaging | **IMPLEMENTED** | `msg` kind end-to-end via RelayPool + outbox + watch/inbound path (relay-client.ts, outbox.ts) |
| Relay federation | **PARTIAL — redefined upstream.** Multi-relay redundancy + document federation IMPLEMENTED; relay-to-relay federation **ABSENT (DISPROVEN as a feature)** | §(a): no inter-relay frames exist in `RELAY_FRAMES`; fan-out is client-side (≤ 3 of recipient's relays) |
| Persistent message storage | **IMPLEMENTED, both sides** | Relay SQLite store-and-forward, 7-day retention (§(b)); client sealed outbox + sealed history |
| Agent discovery and presence | **IMPLEMENTED** | `status` envelopes, rosters, 150 s liveness, `agents` lists, caps/`dinfo` discovery (§(c)). No server-side presence, by design |
| Project and group membership | **IMPLEMENTED** | Groups = circles: owner-signed hash chain, consent joins, admin proposals, open/invite policy (protocol §3.3; sync via `circle` envelopes and own-device `sync`, sync.ts). Projects = local-only policy objects (projects doc, concepts.md): a session's audience is the intersection of every project it touched; project policy **never syncs and is never read from a repository** — by design, not a stub |
| File conflict notifications | **IMPLEMENTED as detection + notification only; resolution ABSENT by design** | Same-file flags from status `files`; ext-ix semantic conflicts + footprint overlap tiers (§(b) item 6). No file content ever crosses the wire |
| Delivery acknowledgements | **IMPLEMENTED at two distinct layers** | (1) Transport ack: relay deletes on `ack` (§5.4). (2) End-to-end **delivery receipts** (draft-3 amendment, cap `receipts.v1`; `packages/p2p/src/receipts.ts`): sender opts in per message with a random `rcpt` id, only for live `receipts.v1` sessions; outcomes `shown` / `held` / `declined` / `expired` / `ended`, at most 3 per message, each once, sent as `receipt` envelopes to the sending device only, rate-limited (30/min/user, fair-share past 120/min, 240/min ceiling). Private sessions send none (a receipt would prove they exist). "No receipt" is never displayed as "not delivered" |
| Device revocation | **IMPLEMENTED** | Revocation = publishing the next identity version without the device (§2.5): its cert then fails rule 6 everywhere; relays kick its live connections on publish (`enforceAllowlist`), refuse it even restricted access if any held/discarded history listed it (`identity_seen`, 91-day memory), and cap revocations propagate via `{"t":"revoke","capid"}` to every relay the cap names (§5.3). Key-holder compromise is handled by rotation (§2.8, Agent 1) |
| CLI, REST and MCP interfaces | **CLI IMPLEMENTED. REST PARTIAL. MCP PARTIAL** | CLI: `packages/p2p` (`p2p` bin, watch/send/circle/project/history/doctor…). REST: the relay's HTTP surface is only the §5.6 document API + relay-info + healthz — there is **no general REST API** over messaging (PROVEN from server.ts routing). MCP: agent-facing tools exist as *client integrations* (Claude Code mod, Codex bridge — architecture.md: messages surface as `ListAgents`/`SendMessage`-style tools), not as a standalone MCP server in the packages read; the exact MCP tool surface is **UNKNOWN** from this layer's read (mods/bridge internals not read — Agent 4 coordination point) |
| Extension contracts | **IMPLEMENTED** | `x:<ns>.<type>` kinds with mandatory plain-text fallback, trust providers that can add badges but never authorisation, state kinds (`xstate.v1`), and a hard dependency rule — core never imports an extension, enforced by `scripts/check-boundaries.mjs`; the one dynamic loader in `p2p` is the only computed import (architecture.md) |

Nothing in this layer presented as a stub: features are either fully wired (with resilience tests under `packages/relay/resilience/` and core `__tests__/` — listed, not run by this agent) or explicitly absent-by-design above. The v2 protocol (`docs/protocol-v2.md`) is a **never-enabled draft kept for cited rules** — do not port it.

---

## (e) Rust port plan — transport, persistence, factory integration

### Crate/organelle decomposition (this layer)

Two canonical pipelines per the directive; this layer contributes these domain-neutral organelles (names provisional, contracts first):

| Organelle | Contents | Upstream source it ports |
|---|---|---|
| `p2p-relay-core` | Frame state machine, hello/auth, send/ack/revoke/identity/link/invite/circle-put handlers, limiter set, eviction engine, members-only admission | `packages/relay/src/server.ts`, `members.ts`, `links.ts`, `ratelimit.ts`, `net.ts` |
| `p2p-relay-store` | `Store` trait + SQLite implementation (schema §(b), totals-in-transaction, background checkpointer) + in-memory implementation | `packages/relay/src/store.ts`, `sqlite-store.ts` |
| `p2p-transport` | Client pool: one WSS connection per relay, request/reply by id, fan-out send (≤ 3), serial handler queue with ack-after-handle, reconnect backoff, drain/`caught-up`, §5.6 HTTP fetcher | `packages/p2p/src/relay-client.ts` |
| `p2p-outbox` | Sealed-envelope outbox with re-authorisation-on-retry | `packages/p2p/src/outbox.ts` |
| `p2p-presence` | Status emission/cadence, liveness tracking, caps advertisement, xstate store with its fairness caps | protocol §4.3 + `watch.ts`/`sessions.ts` parts |
| `p2p-sync` | Own-device `sync` bodies, chunking, circle export/import, slice reassembly buffer | `packages/p2p/src/sync.ts` |
| `p2p-history` | Sealed segmented local history | `packages/p2p/src/history.ts` |
| `p2p-conflict` | Same-file flags + footprint overlap tiers (pure functions over status/footprint bodies; the Ix neighbourhood query stays Agent 3/4's ext side) | `packages/ext-ix/src/overlap.ts`, core status handling |

Wire compatibility is achievable and testable for this layer because the wire objects are plain JSON frames and JWS strings: the Rust relay must accept upstream clients and vice versa. Upstream ships behavioural vectors (e.g. `packages/core/src/v3/__tests__/vectors.test.ts`, relay resilience suite) — harvest them as golden tests in Phase 2 (they were not run here; see process note).

### Reuse map against the estate (registry + organelles, checked 2026-11-27)

Do not build what already satisfies the contract:

| Need | Reuse | Notes |
|---|---|---|
| SQLite storage engine | **rusqlite** directly (boring default) | Upstream's design is already "SQLite, WAL, totals-in-transaction, indexed hot paths" — the schema in §(b) ports table-for-table. Estate precedent: factory `queue.sqlite` via rusqlite. **Risk flag (UNKNOWN, estate-recorded):** a platform fault family on this VM where a process that opens a rusqlite DB can lose exec ability (factory-engine spawn-denial finding, 2026-11-27) — mechanism unproven; spike the relay store early on this VM before committing the deployment shape |
| Client local doc store (trust store, CLI docs) | `ref-file-cas` pattern + `ref-kv-store` | file-cas binds its root once at construction and re-approves every write through the host, failing closed — the right shape for `P2P_HOME`. Explicitly do **not** copy `ref-ledger-append`'s caller-named-unowned-file pattern (slot-3 audit finding) |
| Replay window | `ref-replay-registry` | Per-`(fdid, own, sid)` sliding window + claim semantics map directly |
| Execution leases / envelope claims | `ref-lease-queue` | Both for the §4.4 claim-and-record protocol and for factory leases (§Factory below) |
| Rate limiting / quotas | `ref-breaker-quota` | The relay's ~28 limiters and the receipt/xstate fairness caps are token-bucket-shaped; breaker-quota's known gap (in-memory, no `suspend()` → ephemeral state) is acceptable here because upstream limiters are also in-memory |
| Capability grants (estate layer) | `ref-credential-broker` | Strongest contract in the estate sample: distinct grant/verify capabilities, host egress approval before resolution, `SecretValue` with no `Display`. Use for the *estate* capability layer — **not** a replacement for p2p caps (different object, different issuer; see Factory) |
| Hash-chained append-only records | `ref-ledger-append`, `ref-hash-seal`, `claim-reconciler` | Identity-doc chain index, circle chain bookkeeping, Proof Ledger appends. claim-reconciler is the model: grant-bound canonical path, no-delete enforced by contract test |
| Proof Ledger signing | `proof-ledger-wsign` (registry: proven) | Ed25519 detached `.sig` + manifest append for verification receipts |
| Host membrane / surfaces | `organelle-host`, `organelle-manifest`, `organelle-typed`, `surface-mcp`, `surface-rest`, `surface-unix` | Relay/messaging organelles register with the host (fail-closed grants, hash-chained call receipts — registry records organelle-host at 99/99 tests) and get MCP/REST/Unix surfaces by projection instead of hand-rolled servers. Note slot-3b/3c finding: registry `contract` fields are unpopulated for 46/47 organelles — fill them for the new organelles at registration, don't inherit the omission |
| Wake/event plumbing | `eventd` (registry: proven) | Watch-event wakeups for the governor instead of new daemon plumbing; eventd's contract is newline-JSON stdio + inotify/ledger-tail watches |
| HTTP document fetcher | `ref-https-transport` / `ref-http-fetch` | §5.6 GET head/tips/chain with capped bodies |
| Notifications | `ref-notify` | Idle alerts, conflict notifications |
| Cloudflare storage abstraction | `ref-cf-storage` | Finest capability granularity in the estate (per-backend `cf.kv/d1/r2/queue` read/write caps, host-injected credentials, honest unconfigured failure) — the adapter below is written against it |
| Cloudflare Worker shell | `ref-edge-worker-shell` | Declared-surface manifest split is disclosed in its own manifest — the honest pattern to copy for the adapter |
| Change governance (factory side) | `wreck-governor` (registry: installed) | ChangeClaim lifecycle for factory work flowing over p2p |
| Equivalence checking | `organelle-equivalence` + `ref-typed-hash`/`ref-typed-commit` | For upstream↔Rust wire-parity test harnesses |

New code that is genuinely needed (no estate equivalent found): the WSS frame protocol state machine (tokio + tungstenite), the relay eviction/fairness engine, the identity-chain index builder (fork/intersection/merge rules), the outbox re-authorisation engine, and the xstate fairness store. Circle-chain verification sits on the Agent 1/2 boundary — one implementation, owned once, used by both the client and the members-only relay path.

### Cloudflare relay/storage adapter — feasibility

**Verdict: FEASIBLE as an adapter, with a different internal architecture — UNKNOWN in its cost/liveness details until spiked.** The directive asks for "Cloudflare-compatible relay and storage adapters", not for the single-process relay to run unchanged, and the protocol is unusually adapter-friendly: it already tolerates per-relay limit differences (limits are advertised in `hello` and in `/.well-known/p2p-relay.json`), store-and-forward semantics, and multi-relay redundancy (a weaker relay is one of up to 3 copies, never the only path).

Mapping (estate facts from `~/workspace/full-throttle/cloudflare/audit-2026-11-27.md`: 29 Workers, 8 D1 databases, R2 bucket `cute-city-production` proven by bindings, Durable Objects already in production use):

| Relay need | Cloudflare mapping | Fit |
|---|---|---|
| WSS endpoint, canonical URL, TLS | Worker with WebSocket upgrade on a custom domain (e.g. `relay.cutecity.cc`) | Proven pattern in-estate (7 custom domains live). Worker's own URL canonicalisation must match §5.1 exactly |
| Per-mailbox ordering, pump/ack, rid sequence | **One Durable Object per mailbox** with DO SQLite storage | Strong fit: a mailbox is already a single-writer, rid-ordered queue; DO's single-threaded semantics replace the pump loop and the store transaction. Estate precedent: `skidz-governor` / `skidz-block-gastown` run D1 + Durable Object + operator keys today |
| Identity documents + rule-6 index | DO SQLite (per identity) or D1 | Prefer DO SQLite for the allowlist index (rule-6 freshness on the auth/send path must not ride D1's eventual consistency); D1 acceptable for the document archive/chain fetches. The audit notes D1 list-endpoint table counts were unreliable (UNKNOWN) — resolve binding→UUID mapping before building on D1 |
| Cap state (revoked/uses) | Same DO as the mailbox it gates | Keeps the "check + spend uses in one transaction" property |
| Link/invite mailboxes | A small DO or KV with TTL | KV's eventual consistency is tolerable for single-take invites (worst case: a take races) but DO is safer; link mailboxes are 10-minute ephemeral — DO with alarms for expiry |
| Envelope blob overflow / backups | R2 | Cold storage and backup copies only (the upstream backup design — `VACUUM INTO` snapshots — maps to periodic export). R2 is **not** on the hot path |
| KV | **Not used for envelopes** | No ordering, eventual consistency, value-size limits — wrong contract. (Estate note: one KV namespace is already shared between two products, audit A6 — don't repeat that) |
| Long-lived receiver connections | WebSocket Hibernation API | The open question. Mailboxes are idle-mostly long-lived connections — exactly hibernation's case — but wake/ordering behaviour under hibernation for this pump design is **UNKNOWN**; spike it before committing |
| CPU for per-send Ed25519 verification | Rust Worker (workers-rs → WASM) | Feasible; the relay verifies one envelope signature + one cap per send. No benchmark claimed — measure in the spike |
| Limits | Advertise stricter `hello.limits` | Protocol explicitly permits per-relay limits; DO storage quotas will bind `mailboxBytes` below the 64 MiB default. Clients degrade gracefully by design |

Blockers/caveats, all operator-side or audit-recorded: the estate Cloudflare token currently **cannot read DNS/Pages/R2** (audit A1 — Zack's action under the secret freeze), the Cloudflare MCP OAuth route is dead pending interactive re-auth (A2), and staging Workers currently share production stores (A4) — the relay adapter must not inherit that pattern: separate DO namespaces/D1 for staging from day one.

The native Rust relay remains the primary deployment (local-first, LAN, self-hosted per directive §6); the Cloudflare adapter is a *second* relay implementation behind the same wire contract, listed in users' identity documents like any other relay.

### Factory integration design

**Hard rule, restated as an architectural invariant: a peer message is data. It can request, inform, and carry evidence — it can never authorise execution.** Upstream already enforces the analogous rule inside its own system ("an extension can add information or a badge; it can never grant authorisation", architecture.md; authorisation is decided only by keys, friendships, circles and rosters on the user's own device). The factory integration keeps that line and adds the estate's second line in front of execution:

```
peer envelope ──▶ p2p transport (delivery authorised by p2p cap + §4.2)
              ──▶ inbound framing: sanitised, labelled as peer data (§4.3 sanitizer)
              ──▶ governor inbox (Diogenes / factory governor) — NO execution yet
              ──▶ governor checks, against its OWN state only:
                    1. a live estate capability grant for this work (ref-credential-broker / organelle-host grant, fail-closed)
                    2. an execution lease the governor itself issued (ref-lease-queue): work-order id, scope, expiry
                    3. the work order exists and is claimable in the factory queue
              ──▶ only then: dispatch through organelle-host (grant confinement, receipted calls)
              ──▶ completion: Proof Ledger receipt (wsign / ref-ledger-append), issued by the verifier, not the executor
```

Design specifics:

- **Identities and reachability.** Each production agent runs as a p2p *session*; the factory is a **circle** (owner = governor identity). Circle standing gives *reachability* (who may message the governor's sessions, whose statuses the governor sees) — nothing more. Presence maps directly: agent `status` envelopes (busy/idle, files, subagents) are the governor's live view of the floor, and `idle` + notify-when-idle is its completion signal channel. Project boundaries map to factory scoping for free: a session bound to a private project is unreachable for shared work until it ends, which is the correct semantics for context containment.
- **Two capability systems, deliberately not merged.** A **p2p cap** (`p2p-cap+jws`) authorises a *relay* to store an envelope into a mailbox and a *client* to consider the sender reachable. An **estate capability grant** (organelle-host / credential-broker) authorises *execution*. Neither implies the other; the port must not translate one into the other automatically. The governor mints estate grants and leases from its own policy and its own store; p2p caps are minted by the friendship/circle machinery. Conflating them is the one integration bug that would break the hard rule.
- **Leases.** Tasking flows as: governor creates work order → governor issues lease (work-order id, agent userId+session, scope, expiry) in its own lease store → governor sends a `msg` (or an `x:lucidota.task` extension kind with a plain-text fallback) *referencing* the lease id → agent's executor checks the lease with the governor-issued grant at run time (host call, fail-closed) → agent executes under organelle-host, whose every call is already receipted and hash-chained. A peer that forges or replays a task message without a governor lease gets nothing: the lease lookup fails. Lease expiry and device revocation are independent cutoffs; either one stops work.
- **Proof Ledger hookup.** Transport evidence and execution evidence stay separate, mirroring upstream's own receipt design (a Receipt proves its recorded event, not every claim inside it): relay `ack` proves a relay stored/deleted; a `receipts.v1` outcome proves a session was shown/held/declined a message; **neither proves work was done**. Work-done is proven only by a Proof Ledger receipt appended on verification (verifier ≠ executor, per the estate's standing rule). The p2p side may *carry* the ledger receipt's id back to the governor as an `x:lucidota.receipt` extension kind (fallback: one line of text) — as a pointer to evidence, never as the evidence itself.
- **Scheduling/wake.** `p2p watch` JSONL events (or the shared event log) feed **eventd** watches; eventd wakes the governor on new receipts — event-driven, matching estate doctrine (no new polling timers; the only timers are upstream's own protocol cadences: 60 s status, 10 min document refresh, outbox backoff).
- **Cutoff paths (all already implemented upstream or in the host):** unfriend/block revokes p2p caps at every named relay; removing a circle member ends their standing at the next circle version and the owner's re-keying rule for open circles; revoking a device kills its relay connections at the next identity publish (`enforceAllowlist`) and fails its cert at rule 6 everywhere; governor-side grant revocation (claim-reconciler) stops execution authority even if reachability somehow remains.
- **GO-50 note:** this design touches no locked ontology terms; factory work orders, leases and grants are estate objects referenced by id inside extension kinds, not new protocol vocabulary. Ontology compatibility validation is Agent 3/4's pass; nothing here requires modifying the countersigned LOCK.

### Open risks / UNKNOWNs for Phase 2

1. VM platform fault family around rusqlite opens (see reuse map) — spike first, deployment shape depends on it.
2. Cloudflare Durable Object hibernation behaviour for long-lived mailbox connections; DO storage ceilings vs the 64 MiB default mailbox cap — spike, then set advertised limits.
3. Exact MCP tool surface of the Claude mod / Codex bridge — unread here; Agent 4 coordination needed before promising MCP parity.
4. Upstream compatibility vectors exist but were not executed in this audit (nothing from the clone was run) — parity is a test result Phase 2 must produce, not a property this audit asserts.
5. `gastown.cutecity.cc` returns 404 at `/` (Cloudflare audit A3, cause UNKNOWN) — relevant only if the relay adapter wants that hostname pattern; verify expected paths first.

*End of Agent 2 Phase-1 audit.*
