# OPERATION IX — Agent 1 Audit: Peer2Peer Protocol, Cryptography, Identity

- **Scope:** Agent 1 layer only — protocol, cryptography, identity — of
  Peer2Peer (upstream `ix-infrastructure/Peer2Peer`, fork
  `tissuethotkaliyuga/Peer2Peer`), per `~/workspace/operation-ix/DIRECTIVE.md`.
  Transport/persistence (Agent 2), Ix (Agents 3–4) are out of scope except
  where they touch this layer.
- **Method:** static reading of the cloned tree at
  `~/workspace/operation-ix/peer2peer-upstream` (522 files, ~12 MB excl.
  `.git`). **Nothing was executed** — no build, no tests, no imports, no git
  commands inside the tree (a platform execution-risk notice attached to the
  clone; the tree was treated as read-only text thereafter). Every verdict
  below rests on source and test-vector evidence, not on a live run. Where a
  claim would require execution, it is marked UNKNOWN.
- **Pin status:** upstream pin `cddb24722a94211ff2e091a6a885961cbcd89ffd` is
  **UNVERIFIED** against this clone (verifying needs git inside the tree).
  The clone is the fork's default HEAD as served 2026-11-28 ~04:07 UTC.
- **Coverage (DONE-MEANS-READ):** this audit is **PARTIAL** at whole-repo
  scale and complete for the core protocol files listed in §7. The unread /
  partially-read list is in §7 and is part of the deliverable, not a footnote.
- **License:** upstream is Apache-2.0, Copyright 2026 Ix Infrastructure Inc.
  (repo-root `LICENSE`; `packages/core/package.json` confirms Apache-2.0).
  Attribution must be preserved in any port.

Ternary verdicts are used throughout: PROVEN (source evidence in hand),
DISPROVEN, UNKNOWN.

---

## (a) Identity model and device authorization flow — as implemented

### A.1 Identity key and userId — PROVEN
- One Ed25519 identity key `ik` per person, from a 32-byte seed
  (`packages/core/src/v3/identity.ts`, `packages/core/src/crypto.ts`).
- `userId = "p2p:" + b32(SHA-256(ik_pub))` — 52 base32 chars of the SHA-256
  of the identity public key. Display address is `<name>@<fp>` where `fp`
  is the first 16 base32 chars (80 bits) grouped by 4; names match
  `[a-z0-9._-]{1,32}` and are non-unique (`docs/protocol.md` §2,
  `src/v3/identity.ts`, `src/v3/base.ts`).
- Backup is the 24-word BIP-39 mnemonic of the ik seed (`@scure/bip39`);
  the vector phrase for seed 0x01×32 is in the v3 vectors (see §(e)).
- Identity rotation is a pair of `p2p-rotate+jws` statements `{from, to,
  ik, iat}` signed by old and new keys respectively; one rotation per old
  key — multiple rotations from one old id are a conflict and none is
  applied automatically (`src/v3/identity.ts`, protocol §2.8).

### A.2 Devices and the six-rule certificate check — PROVEN
- Each device has its own Ed25519 signing key `spk` and X25519 agreement
  key `kpk`. `did = "d_" + b32(SHA-256(spk))[:26]` — derived from the
  signing key, therefore unclaimable (`src/v3/device.ts`).
- Device certificate: `p2p-device+jws`, header `kid: "ik"`, signed by ik.
- Verification (`verifyDeviceCertV3`, `src/v3/device.ts`) applies six
  rules: (1) `iss` equals the fingerprint-derived userId of the embedded
  `ik`; (2) the JWS verifies under `ik`; (3) `did` recomputes from `spk`;
  (4) strong-key checks on `ik`, `spk`, `kpk` run **before** signature
  verification (small-order / low-order rejection); (5) unexpired, TTL
  ≤ 90 days; (6) `did` is listed in the current identity document's
  `devices` — the document is an allowlist, and while the document chain
  is forked, rule 6 runs against the **intersection** of branch tips.
- Renewal keeps `did`/`spk`/`kpk` (same keys, new cert).

### A.3 The identity document — the authorization root — PROVEN
- `p2p-identity+jws` (`src/v3/identitydoc.ts`), hash-chained:
  `ver = prev.ver + 1`, `prev = jwsHash(previous JWS)`. Limits: ≤ 5
  relays, ≤ 10 devices; `keyholders ⊆ devices`; the publisher `by` must
  be a keyholder; TTL ≤ 30 days.
- **Merges never add:** a merge version has `ver = max(tips) + 1` and its
  `devices`/`keyholders` must be subsets of the intersection of both
  parents. Forks are treated as honest divergence, not compromise.
- **Revocation is omission plus a no-return rule:** publishing a version
  without a `did` revokes it, and a revoked `did` never returns — checked
  along the whole chain, including across history-gap jumps via a denylist
  carried over gaps.
- **Freshness:** warn past `exp`; fail closed at > 60 days past `exp`
  (exception: the user's own `sync`). Single writer: the lowest `did`
  among keyholders.
- Protocol 3.1 additions carried in the document: optional `profile`,
  per-device `dinfo` capability advertisement, and a terminal `rotation`
  form (devices/keyholders empty) (`docs/compatibility.md`, protocol §2).

### A.4 Device linking (adding a device) — PROVEN
`src/v3/link.ts`, protocol §2.4:
- A 16-byte link secret `s` is shown as `p2p-link:<b32(s)>@<relay>` by an
  existing device. `lid = b32(H("p2p/v3/link-id|"‖s))[:26]`.
- The new device posts a request `{did, spk, kpk, x, label, mac}` where
  `x` is an ephemeral X25519 public key and
  `mac = HMAC-SHA256(HKDF(s, info "p2p/v3/link-mac"), lp(did)‖lp(spk)‖lp(kpk)‖lp(x)‖lp(label))`,
  `lp` = 4-byte big-endian length prefix; HKDF salt empty.
- The human compares an 8-char compare code
  `b32(H("p2p/v3/link-cmp|"‖s‖"|"‖did))[:8]` on both devices. More than
  one valid request aborts the flow. The response (the new device's
  certificate) is sealed to `x` with the shared box construction using
  extra IKM `HKDF(s, info "p2p/v3/link-key")`, info `"p2p/v3/link"`,
  AAD `"p2p/v3/link|" + lid + "|" + did`.
- The secret expires in 10 minutes and is single-use.

### A.5 Proofs of external identity — PROVEN, display-only
`src/v3/proofs.ts`, protocol §2.6: `p2p-proof+jws` signed by `ik`.
Built-in kinds: `github` (a public gist owned by the claimed account
containing the exact proof JWS at the canonical location) and `dns`
(TXT record `_p2p.<claim>` equal to `p2p-proof=<iss>`). Extension kinds
are delegated to trust providers (§8.2) and can only add a display
badge — **they never authorize anything**. This matches the OPERATION IX
security boundary: proofs are claims, not authority.

### A.6 Friendships and authorization facts — PROVEN
`src/v3/friends.ts`, `src/v3/authz.ts`, protocol §3.1/§4.2:
- Invite/accept carry v2 semantics on v3 ids. An accept is valid only if
  `inv = jwsHash(invite)`, `aud` is the accepter or `"*"`, and the invite
  was unexpired at accept time (`invite.iat − skew ≤ accept.iat <
  invite.exp`). Both signer certs must be valid **now** (rules 1–6), so
  revoking either signing device ends the friendship.
- An unfriend kills the named friendship and every pair friendship whose
  `invite.iat ≤ unfriend.iat` (rule H1); re-friending requires a later
  invite. Code exposes `inviteIatAfterUnfriends` and a pre-accept
  `unfriendEndingInvite` check.
- v3 invites bundle `ik`, `relays`, and the identity document `doc` —
  but the bundled document is **provisional only**: it never enters the
  stored view; approval requires refreshing the head from the bundled
  doc's relays and re-verifying against the stored chain alone.
- Authorization (`authorizeExchangeV3` / `mayExchangeV3`) is a pure
  function over already-verified facts, two-sided (sender and viewer
  independently), with blocks overriding every rule. Rules: owner;
  circle (both stand in the roster's circle); participant + live
  friendship; participant + shared circle. Sender-presented friendships
  count for the sender's side only and still die on stored unfriends.
- Rosters (`src/v3/roster.ts`): `p2p-roster+jws` signed by a device of
  the session owner; receivers keep the highest `ver` per `(iss, sid)`;
  two different rosters at the same `ver` are an equivocation
  (`roster-conflict`).
- Circles (`src/v3/circles.ts`, 1,365 lines; header rules read in full,
  body partially): single-owner hash-chained membership versions signed
  by `ik`; `cid` recomputes from founder + nonce; ownership transfer
  requires a `p2p-circle-accept+jws` from the successor; bootstrap needs
  the full chain from version 1; conflicting transfer siblings freeze
  the circle. Membership counts only with each member's consent.

### A.7 Client-side key custody — PROVEN (one file partially read)
`packages/p2p/src/keystore.ts` (read to ~line 1051; remainder unread):
- Default backend stores secrets in `<home>/cli/keys.json` with mode
  0600. Optional OS-keychain backend: macOS `/usr/bin/security`, Windows
  Credential Manager via a C# helper through PowerShell (request read
  from stdin), Linux libsecret `secret-tool`. OS tools are always invoked
  by absolute path, never via PATH/shell; secrets never appear in argv;
  error output is scrubbed.
- Keychain item format: `p2p1.` + base64url(JSON `{v, userId, did, spk,
  kpk, ik?}`) with seeds as b64u; service name
  `peer2peer-keys-<first 20 hex of SHA-256 of the canonical home path>`;
  account = `did`.
- Fail-closed throughout: an unreadable, missing, or mismatched keychain
  item stops the command; keys are never silently regenerated.
- A person token (`cli/person.key`) distinguishes the human from an
  agent process acting on the same device: HMAC-derived from the device
  signing key over a per-home salt once an identity exists
  (`docs/security/threat-model.md`). Detail beyond this is in the unread
  tail of keystore.ts — treat as UNKNOWN.
- The frozen v2 keystore (`src/keys.ts`) used keychain service `ix-p2p`
  with the secret stored as signingSecret(32)‖agreementSecret(32).

---

## (b) Cryptographic primitives, envelope formats, key management

### B.1 Primitive set — PROVEN
All noble-family, pinned in `packages/core/package.json`:
`@noble/ciphers`, `@noble/curves`, `@noble/hashes` (all 2.4.0),
`@scure/bip39` 2.4.0. `packages/core/src/crypto.ts` is the **only**
module that touches noble primitives — a single, auditable crypto seam.

| Purpose | Primitive | Notes from source |
|---|---|---|
| Signatures | Ed25519 | Strict verification: noble `zip215: false`, **plus** an extra torsion check on R (`Point.fromBytes(sig[0:32]).isTorsionFree()`), so noble and OpenSSL agree bit-for-bit on validity |
| Key agreement | X25519 | Low-order public keys rejected by a probe-scalar check |
| AEAD | XChaCha20-Poly1305 | 24-byte nonce |
| KDF | HKDF-SHA256 | Per-use info strings, below |
| Hash | SHA-256 | ids, `jwsHash`, PoW |
| MAC | HMAC-SHA256 | Link-request MAC only |
| Backup | BIP-39 | 24 words over the 32-byte ik seed |

Strong-key hygiene is enforced everywhere a key enters: small-order,
torsion, and non-canonical Ed25519 public keys are rejected
(`small-order-key`), as are low-order X25519 keys. Positive verification
results are memoized in a bounded cache (8,192 entries, successes only)
in `crypto.ts`.

### B.2 Signed-object format (JWS profile) — PROVEN
`src/jws.ts`, `src/v3/base.ts`:
- Compact JWS, `alg: "EdDSA"`. A `typ` from the TYP3 registry is
  mandatory and is checked **before** key lookup; a header `crit` is
  rejected outright. Verification is over the exact received bytes —
  payloads are never re-serialized before verifying.
- Size caps: 16 KiB for non-envelope JWS, 64 KiB for envelopes.
- `jwsHash(j) = b64u(SHA-256(utf8(j)))` — the chain/link hash used by
  identity documents, circles, invites.
- Encodings (`src/encoding.ts`): strict canonical base64url (no padding,
  non-canonical forms rejected) and lowercase base32 for ids.
- Protocol 3.1 forward compatibility (`checkFields` in `src/v3/base.ts`,
  `docs/compatibility.md`): unknown payload fields are ignored **unless**
  listed in a `crit` array (1–16 names); a field that restricts what an
  object allows MUST be crit-listed. Ignored fields are never stored,
  shown, or acted on, but remain covered by the signature and `jwsHash`.

### B.3 Envelope format and key schedule — PROVEN
`src/v3/envelope.ts`, `src/envelope.ts`, protocol §4.1:
- Outer payload fields: `v` (=3), `from`, `fdid`, `fcert`, `to`, `tdid`,
  `own`, `sid`, `seq`, `ts`, `n`, `epk`, `ct`, `kind`. Carried as a JWS
  with `typ: "p2p-msg+jws"` and `kid == fdid`, signed by the sending
  device's `spk`.
- Sealing (a two-party static-ephemeral construction):
  - `ikm = X25519(eph_secret, recipient_kpk) ‖ X25519(sender_kpk_secret, recipient_kpk)`
  - `key = HKDF-SHA256(ikm, salt = n, info = "p2p/v3/msg|" + fdid + "|" + tdid)`
  - `ct = XChaCha20-Poly1305(key, n, plaintext, aad)`
  - `aad = "p2p/v3|" + from|fdid|to|tdid|own|sid|seq|ts|kind` (seq/ts
    decimal; `|` is forbidden inside `sid`)
- The v2 profile is identical except the `p2p/v1` AAD prefix,
  `p2p/v1/msg|…` info, and `v: 1`.
- The same seal/open box (`sealBox`/`openBox` in `src/envelope.ts`) is
  reused by device linking (§A.4) with extra IKM.
- Kinds: `msg`, `roster`, `idle`, `status`, `sync` (only `from == to`),
  `unfriend`, `contact` (sid `~contact`, `own == from`), `circle`
  (sid `~circle`), `receipt` (sid `~receipt`), and extensions
  `x:<ns>.<type>` which must carry a ≤ 200-char `fallback`. Under 3.1,
  an unknown future kind shaped `^[a-z][a-z0-9_-]{0,31}$` is verified,
  opened, never parsed, and still recorded in the replay window.
- Plaintexts are strict; peer text passes one sanitizer
  (`src/v3/sanitize.ts`) before display or model use.
- Receive pipeline (`src/v3/incoming.ts`, header + pipeline read):
  decode → addressed-to-this-device → replay pre-check → block check →
  sender identity view (fail closed > 60 d past exp, except own sync) →
  fcert rules 1–6 with `fcert.iss == from`, `fcert.did == fdid == kid`
  → envelope signature → **atomic** replay check-and-record → open →
  per-kind checks and two-sided authorization. A claim/commit variant
  (`claimReplay`/`commitReplay`) lets the caller apply effects before
  committing the replay record, with crash takeover semantics.

### B.4 Replay protection — PROVEN
`src/replay.ts` (shared v2/v3):
- Timestamp window: `ts` may be at most 10 min in the future; in v3 at
  most 7 days + 10 min in the past (v2: 24 h + 10 min).
- Per-`(fdid, own, sid)` sliding sequence window: highest accepted seq
  `H` plus a 512-bit bitmap; acceptance is atomic check-and-record in
  the trust store, so only signature-verified traffic mutates state.
  Window merges are commutative/idempotent (OR of aligned bitmaps) so
  multiple processes combine safely.
- Per-device nonce LRU (10,000) as defence in depth.

### B.5 Relay-facing crypto for this layer — PROVEN
`src/v3/relay.ts`, `src/v3/relayurl.ts`, `src/v3/caps.ts`:
- Relay URLs are canonicalized: `wss` only, lowercase IDNA host, port
  omitted iff 443, no trailing slash (default path `/v3`), no query /
  fragment / userinfo.
- Relay auth: relay sends `hello` with a 32-byte nonce; the device
  replies `auth` with its cert and
  `sig = Ed25519_spk("p2p/v3/relay-auth|" + canonicalRelayUrl + "|" + nonce)`.
  The connection binds to mailbox `(cert.iss, cert.did)`; a relay rejects
  a second `iss` for a known `did`. Clients verify `hello.relay` equals
  the canonical form of the URL actually dialled (review fix H5).
- Send admission: proof-of-work `H(env_bytes ‖ pow)` with a relay-chosen
  number of leading zero bits (0–24); frames ≤ 96 KiB.
- Capabilities (`p2p-cap+jws`, `kid` = signing device's did, signer cert
  embedded): payload `{iss (recipient), sub (sender userId or "*"),
  cert, capid (b64u 16 B), relays, kinds, iat, exp ≤ iat + 90 d, uses?}`.
  Purposes are enforced in code: friend / join / contact / answer
  (answer TTL ≤ 24 h). Relay-side `verifyCapForSend` checks recipient,
  subject, relay listing, kind, expiry, revocation; **all cap failures
  collapse to the single wire code `undeliverable`** (no oracle).
- Relay implementation seam (`packages/relay/src/crypto.ts`): native
  OpenSSL Ed25519 via `node:crypto` for messages ≤ 16 KiB — with an
  explicit `S < L` check and strong-key prechecks — and noble-strict
  above that size, so both paths accept exactly the same signatures.
  Verification results are cached by `jwsHash` with time re-checked per
  use; key objects LRU-cached ≤ 4,096. (Transport behaviour itself is
  Agent 2's layer.)

---

## (c) Implemented vs stubbed vs absent (this layer)

### Implemented — PROVEN by source read
- Identity: ik derivation, userId/fingerprint, BIP-39 backup, rotation
  statements and conflict handling (`src/v3/identity.ts`).
- Identity document chain: create/verify, fork handling, merge
  (intersection-only), no-return revocation, freshness fail-closed
  (`src/v3/identitydoc.ts` — read to ~line 1052; the `IdentityChain`
  class tail is partially read, verdict for the remainder UNKNOWN).
- Device certs: create/verify, all six rules (`src/v3/device.ts`).
- Device linking end-to-end crypto (`src/v3/link.ts`).
- Proofs: github + dns kinds, extension-kind delegation
  (`src/v3/proofs.ts`).
- Envelope seal/open, both v3 and v2 profiles (`src/v3/envelope.ts`,
  `src/envelope.ts`); receive pipeline (`src/v3/incoming.ts`).
- Replay: timestamp window, 512-bit seq window, nonce LRU, claim/commit
  variant (`src/replay.ts`).
- Friends/invite/accept/unfriend semantics incl. H1 (`src/v3/friends.ts`).
- Two-sided authorization (`src/v3/authz.ts`); rosters
  (`src/v3/roster.ts`); circles chain rules (`src/v3/circles.ts`,
  header-verified, body partial).
- Capabilities: issue/verify, four purposes, relay send check
  (`src/v3/caps.ts`, `src/v3/relay.ts`).
- Relay auth, canonical relay URLs, PoW (`src/v3/relay.ts`,
  `src/v3/relayurl.ts`).
- Client key custody: file backend + OS keychain backends, fail-closed
  (`packages/p2p/src/keystore.ts`, partial read — see §7).
- Short-code invites at the client layer (`packages/p2p/src/codes.ts`,
  header read; built on `src/shortcode.ts`, unread).
- Peer-text sanitization and redaction modules exist
  (`src/v3/sanitize.ts`, `src/v3/redact.ts` — existence PROVEN, contents
  not read in full).

### Stubbed / transitional — PROVEN
- `packages/relay/src/crypto.ts` still carries a "TEMPORARY ADAPTER"
  header comment and `TODO(phase2-wire)` markers, yet the code already
  imports and uses `@peer2peer/core/v3` verification directly. The
  comment is stale relative to the code — a doc/code discrepancy to
  record, not a missing implementation.
- The v2 root API of `@peer2peer/core` is frozen and exported as-is;
  v2's hosted authority model ("kartr", `docs/protocol-v2.md`) was
  never enabled as the live system and is replaced by self-certifying
  identity documents in v3. v2 code is therefore reference/compat
  material, not a port target.

### Absent — PROVEN within the files read
- No post-quantum or hybrid signatures/agreement anywhere in this
  layer.
- No group key agreement: circles are membership lists; content fans
  out as per-recipient envelopes (protocol §3.3/§4 as read).
- No execution authority: nothing in the protocol layer lets a peer
  message authorize execution. Authorization is social-graph delivery
  only; caps are relay-delivery tokens. This is compatible with the
  OPERATION IX boundary (authority stays with Diogenes / the factory
  governor / capability grants / execution leases / Proof Ledger) —
  the port must keep it that way and must not promote p2p caps into
  execution grants.
- No proprietary algorithm or closed binary dependency in the core
  protocol layer (see §(d)).

---

## (d) Proprietary / closed dependencies

- **Core protocol layer: none found — PROVEN for the files read.**
  `packages/core/package.json` declares exactly four runtime
  dependencies, all open source: `@noble/ciphers` 2.4.0,
  `@noble/curves` 2.4.0, `@noble/hashes` 2.4.0, `@scure/bip39` 2.4.0.
  The package itself is Apache-2.0, author Ix Infrastructure.
- The relay's native path uses `node:crypto` (OpenSSL) — a platform
  library, not a proprietary dependency.
- The genuinely closed component in the wider Ix picture is the **Ix
  product's own backend** (undistributed, per the OPERATION IX
  directive) and hosted routing on the Ix side — outside this
  repository's core and outside Agent 1's layer. Verdict for Peer2Peer
  core: **no closed dependency**; verdict for the full repo's every
  package manifest: **UNKNOWN** (not every `package.json` in relay /
  p2p / codex-bridge / ext-ix was read in full).

---

## (e) Compatibility test vectors

Full index: `~/workspace/operation-ix/compat/README.md`.

- **Primary (v3):** `packages/core/src/v3/__tests__/testdata/v3-vectors.json`
  with harness `vectors.test.ts` — deterministic known-answer data for
  identity derivation, BIP-39 phrase, device keys/did/cert JWS, identity
  document JWS + `jwsHash`, circle id, a complete envelope seal
  (header, AAD, KDF info, derived key, ciphertext), relay-auth message +
  signature, and the full device-link exchange (lid, MAC key, request,
  compare code). All seeds are fixed byte fills, so a Rust port can
  reproduce every value byte-for-byte.
- **Cross-implementation (v2):** `packages/core/src/__tests__/testdata/go-vectors.json`
  — generated by the reference Go implementation; valid and invalid JWS
  sets including small-order keys that pass bare signature checks and
  must fail key validation. Directly relevant to strict-verification
  parity in Rust.
- **Behavioural negatives:** ~28 v3 and ~15 v2 vitest suites (indexed in
  the compat README) encode the rejection behaviour; not individually
  read in full by Agent 1.
- **Extraction status:** literal copies into `compat/` were **not**
  made — the cloned tree is under an execution-risk constraint that
  bars copying its files out (see compat README). The vectors are
  indexed in place instead. **This is a flagged blocker for the
  parent**, not a silent omission: if byte-copies are required, the
  constraint needs an operator decision.

---

## (f) Rust port plan for this layer

### F.1 Existing estate organelles — checked first
Registry: `~/workspace/capability-registry/registry.jsonl`; crates under
`~/workspace/organelles/crates/`.

| Need | Existing organelle | Verdict |
|---|---|---|
| Key-at-rest | **ref-keystore** — Ed25519 key hierarchy, XChaCha20-Poly1305 AEAD at rest, Argon2id KDF, entries bound to (role, pubkey) as AAD, zeroize-on-drop | **Satisfies the custody contract.** Adapt: P2P needs ik + per-device spk/kpk seeds in the upstream item semantics; the store format differs, the crypto shape is the same. Reuse, don't rewrite. |
| Secret hygiene / scoped grants at the host boundary | **ref-credential-broker** — `SecretValue` (no Display, redacted Debug, zeroing Drop), values never cross the API, fail-closed grants with receipts | **Satisfies the host-boundary pattern** for holding P2P keys/caps inside organelle-host. It brokers credentials, not protocol caps — reuse the hygiene, not the semantics. |
| Replay / single-use registry | **ref-replay-registry** — seen-seal registry, caller-supplied retention, fail-closed saturation, explicit sweep | **Partial.** Its model is seal-once semantics; the P2P sliding 512-bit seq window + nonce LRU is a different algorithm. Reuse the registry discipline (explicit retention, no globals); the window itself is new code (small, fully specified in `src/replay.ts`). |
| Hash sealing / typed hashes | **ref-hash-seal**, **ref-typed-hash** | Satisfy generic sealing needs; `jwsHash` is a one-line SHA-256/b64u composition on top. |
| Verdict gating analogues | **ref-epistemic-gate**, **ref-evidence-gate** | Pattern analogues for proof/badge handling; P2P proofs are display-only, so no gating semantics are imported. |
| Hosting / manifests | **organelle-host**, **organelle-manifest**, **organelle-typed** | Satisfy composition/hosting per the directive's organelle rules. |
| Receipt signing | **proof-ledger wsign** (Ed25519 detached .sig + manifest append) | Satisfies the signed-verification-receipt requirement for port milestones. |
| Pack-only PALANTOUR crypto (pt-decent: Ed25519/X25519/HMAC) | registry state `advertised`, source in repomix pack only, build unverified | **Do not rely on it.** Noted so nobody "discovers" it later as proven. |

No existing estate organelle implements the P2P wire formats, the
identity-document chain, or the envelope key schedule — those are new,
as expected; they are also small and fully specified.

### F.2 New crates (this layer only)
Workspace suggestion (names are proposals, not created):
- `p2p-crypto` — the single crypto seam, mirroring upstream `crypto.ts`:
  strict Ed25519 verify (see F.3), X25519 with low-order rejection,
  XChaCha20-Poly1305, HKDF-SHA256, SHA-256, HMAC-SHA256. Candidate
  dependencies (established crates, per Boring Computer Science order):
  `ed25519-dalek` + `curve25519-dalek`, `chacha20poly1305`, `hkdf`,
  `sha2`, `hmac`, `bip39`. No bespoke cryptography.
- `p2p-wire` — canonical b64u/b32 codecs, compact-JWS sign/verify over
  received bytes, TYP registry, size caps, `crit` / forward-compat
  field checks, `jwsHash`.
- `p2p-identity` — ik/userId/did derivations, device certs (six rules),
  identity-document chain (fork/merge/no-return/freshness), rotation,
  proofs, device linking.
- `p2p-envelope` — seal/open (v3 profile; v2 profile behind a feature
  flag for compat tests), plaintext shapes, replay window (on
  ref-replay-registry discipline), receive pipeline ordering.
- `p2p-authz` — pure functions: friends/H1, caps, rosters, circles
  chain verification, two-sided `mayExchange`. No I/O, no storage —
  facts in, decision out, exactly as upstream structures it.
- Key custody plugs into **ref-keystore**; nothing new.

### F.3 Wire-compatibility claims
**PROVEN (source + deterministic vectors; not yet by execution):**
- All id derivations (userId, did, cid, lid, `jwsHash`) are plain
  SHA-256 + base32/base64url compositions with published known answers.
- The envelope key schedule, AAD and KDF-info strings are exact and
  vector-backed, including a full ciphertext known answer.
- The JWS profile (EdDSA, typ-before-key-lookup, verify-over-received-
  bytes, size caps) is fully specified in `src/jws.ts`.
- Relay-auth message format has a vector-backed known answer.

**UNKNOWN (require execution to settle):**
- Live interoperability with the upstream TypeScript client/relay and
  the Go reference implementation — no cross-implementation run was
  performed (nothing was executed at all in this phase).
- Strict-verify equivalence of `ed25519-dalek` against noble's
  `zip215: false` + R-torsion rule on every edge case. The go-vectors
  small-order set is the test that settles it; until the Rust harness
  runs those vectors, parity here is UNKNOWN, and the port must treat
  any dalek default that accepts a vector-invalid signature as a
  defect to close with explicit checks (strong-key validation is
  already specified in upstream `crypto.ts` and ports directly).
- Relay wire behaviour (frames, mailboxes, document serving) — Agent
  2's layer; nothing here claims it.
- Whether the clone equals the pinned commit `cddb2472…` (see header).

### F.4 Sequencing for this layer
1. `p2p-wire` + `p2p-crypto` against the v3 vectors and the go-vectors
   invalid set (byte-for-byte reproduction is the acceptance test).
2. `p2p-identity` (certs → document chain → linking) against vectors
   plus the identitydoc/device/link suites mined test-by-test.
3. `p2p-envelope` + replay, then `p2p-authz`.
4. Only then a live interop run against the upstream relay (Agent 2
   coordinates), which is what promotes F.3's UNKNOWNs.

---

## 7. Coverage statement (PARTIAL — unread named)

Read in full: `docs/protocol-v2.md`; `docs/security/encryption.md`;
`docs/compatibility.md`; `packages/core/package.json`;
`packages/core/src/{crypto,jws,encoding,envelope,keys,replay}.ts`;
`packages/core/src/v3/{base,identity,device,envelope,link,proofs,caps,signers,friends,relay,relayurl,authz,roster}.ts`;
`packages/relay/src/{crypto,identity}.ts`; the v3 vector data file and
its harness; the head of `go-vectors.json`.

Read partially: `docs/protocol.md` (to ~line 655 of the full draft-3 +
3.1 text; tail unread); `docs/security/threat-model.md` (to ~line 207);
`src/v3/identitydoc.ts` (to ~line 1052; `IdentityChain` tail partial);
`src/v3/circles.ts` (first 120 lines — chain rules — of 1,365);
`src/v3/incoming.ts` (first 130 lines — pipeline order — of 541);
`packages/p2p/src/keystore.ts` (to ~line 1051; tail unread);
`packages/p2p/src/codes.ts` (first 100 lines).

Not read: `src/v3/{index,node,state,store,sanitize,redact}.ts` bodies;
v2 `src/{index,authz,objects,verify,truststore,jwks,docbackend,filebackend,errors}.ts`
bodies; the test suites beyond the vector harness/data; relay and p2p
package internals beyond the files named (Agents 2's layer);
`docs/{architecture,concepts}.md`; `packages/ext-ix/SPEC.md` (Agent 4);
`scripts/`; root `README.md` / `SECURITY.md` / `THIRD_PARTY_NOTICES.md`
bodies (license and dependency facts above come from `LICENSE` and
`packages/core/package.json`, both read).

Findings in §§(a)–(c) rest only on the files listed as read; anything
depending on the unread remainder is marked UNKNOWN where it appears.
