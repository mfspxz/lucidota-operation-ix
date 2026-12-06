# OPERATION IX — Agent 1, Phase 2 Report: p2p-crypto + p2p-wire

**Status: IMPLEMENTED. Build/test verification BLOCKED by the VM execution
fault (see §4) — no cargo test run has completed yet. A retry hunter is
running (see §5). Wire compatibility for live interop: UNKNOWN.**

Workspace: `~/workspace/operation-ix/peer2peer-rs/`
Crates owned by Agent 1: `crates/p2p-crypto`, `crates/p2p-wire`
(Agent 2's `p2p-relay-store` root package and `crates/p2p-docstore` are
untouched except the root `Cargo.toml` gaining a `[workspace]` table with
all members — Agent 2's package manifest is otherwise byte-preserved.)

Upstream pin (PROVEN in phase 1b): `cddb24722a94211ff2e091a6a885961cbcd89ffd`.

---

## 1. What was implemented

### p2p-crypto (established crates only — no hand-rolled primitives)

Deps: curve25519-dalek 4.1.3, ed25519-dalek 2.2.0, x25519-dalek 2.0.1,
chacha20poly1305 0.10.1, hkdf 0.12.4, hmac 0.12.1, sha2 0.10.9.
Randomness reads /dev/urandom via std (deliberately no getrandom/libc —
fewer build scripts, see §4).

| Module | Contents |
|---|---|
| `encoding.rs` | Strict base64url (no padding, canonical trailing bits) and Crockford-style base32, ported from upstream `encoding.ts`; RFC 4648 unit vectors |
| `ed25519.rs` | Sign/verify via ed25519-dalek, plus a manual STRICT verify matching upstream noble `zip215:false` semantics: canonical re-encode of A and R, R torsion-free, S ∈ [0, L), and the **cofactored** equation `[8][S]B == [8](R + [k]A)` (upstream's own comment confirms the cofactored reading; a crafted torsioned-R forgery test is included). Strong-key assertion: canonical, not small-order, not identity, torsion-free |
| `x25519.rs` | X25519 via x25519-dalek with all-zero-output (low-order peer key) rejection as `decrypt-failed`; probe-scalar strong check. RFC 7748 vector |
| `aead.rs` | XChaCha20-Poly1305 **and** plain ChaCha20-Poly1305 (RFC 8439) — the P4 invite seal uses the plain variant (phase 1b finding 1); ct‖tag format. RFC 8439 §A.5 vector |
| `kdf.rs` | HKDF-SHA256 (RFC 5869 case 1), HMAC-SHA256 (RFC 4231 case 1) |
| `footprint.rs` | ext-ix footprint token schedule (phase 1b finding 2): name-key derivation, root-commit picking, file/symbol/region hashes, token/keyId shape checks |

### p2p-wire

Deps: p2p-crypto (path), serde_json 1.0 (`preserve_order`), bip39 2.2.2.
The `url` crate was dropped during implementation: its ICU dependency
chain pulled in several build-script crates, and relay-URL
canonicalisation is implemented as a documented WHATWG subset in
`relayurl.rs` (fail-closed divergences: non-ASCII hostnames refused
instead of punycode-encoded; `wss://` authority form required).

| Module | Contents |
|---|---|
| `base.rs` | TYP3 typ constants, IK_KID, TTLs, `jws_hash`, userId/did/circle-id derivations, id shape checks, JSON field validators with JS safe-integer semantics, `check_fields` (exact-set, crit semantics), issued/expiry checks |
| `jws.rs` | Compact JWS: sign (header `{"alg","typ","kid"}` in upstream order), decode (typ checked before key lookup, `crit` rejected, verify over received bytes, 16/64 KiB caps, signature length exactly 64 enforced at decode), verify |
| `identity.rs` | Identity key from seed (strong-checked), fingerprints, BIP-39 24-word backup (via the `bip39` crate), rotation JWS create/parse/verify |
| `device.rs` | Device keys, device cert create/parse, **six-rule verification** in upstream order (strong keys before signature; rule 6 = hash-chained identity-document allowlist, fork → intersection of tips), `cert_expires_within` |
| `identitydoc.rs` | Identity documents: payload validation in upstream check order, create (upstream field construction order), peek, signature verify, full verify, rotation/link checks, fork device intersection, freshness / fail-closed->60d predicates, merge-field rules |
| `envelope.rs` | Box seal/open with the exact schedule: `ikm = X25519(eph, kpk) ‖ X25519(sender_kpk, kpk)`, HKDF salt = nonce, info `p2p/v3/msg\|fdid\|tdid`, AAD `p2p/v3\|from\|fdid\|to\|tdid\|own\|sid\|seq\|ts\|kind`; v2 profile (`p2p/v1`) retained; envelope payload validation incl. reserved sids |
| `relay.rs` | Relay-auth (`Ed25519_spk("p2p/v3/relay-auth\|" + canonicalRelayUrl + "\|" + nonce)`), hello relay check, outer-envelope parse/verify, store-and-forward PoW helpers |
| `relayurl.rs` | Canonical relay URL (see above), link part / HTTPS base helpers, profile https check |
| `replay.rs` | Replay protection: ts windows (v2 24h+10m, v3 7d+10m, 10m skew), 512-bit sliding sequence window per (fdid, own, sid), 10k nonce LRU, window/record merge semantics |
| `invite.rs` | P4 invite codes: 13-byte secret (top 4 bits zero), 100-bit → 20-char Crockford code, invite lid / admit key / bundle seal+open with **plain ChaCha20-Poly1305** |
| `link.rs` | Link codes, link requests (MAC compare in constant time), link response seal/open |
| `sanitize.rs` | Peer-text sanitisation, safe relative paths, model framing (Unicode Cf ranges are a hand-listed table — std has no category tables) |

### Known-answer tests (fixtures transcribed byte-for-byte, sha256-verified)

- `crates/p2p-wire/tests/testdata/v3-vectors.json` —
  sha256 `48f6bd71bb24cab6370044b827fbd90f01f9ea068f9648b8dd1edfc476442395`
  (= upstream `packages/core/src/v3/__tests__/testdata/v3-vectors.json`)
- `crates/p2p-wire/tests/testdata/go-vectors.json` —
  sha256 `0da5d4f040621220f8ece380d0a3c8767a9e636ec531b9b96b3fbaa0c0c266d0`
  (= upstream `packages/core/src/__tests__/testdata/go-vectors.json`)

`tests/v3_vectors.rs` exercises every section: identity (seed→pub, userId,
fingerprint, BIP-39 phrase), device (keys + cert re-created
byte-identically), identityDoc (relay canonicalisation, doc re-created
byte-identically, jwsHash, verify, rule 6 against the vector doc), circle
id, envelope (AAD string, KDF info, keyHex via the HKDF schedule,
ciphertext byte-identical via deterministic seal with eph=fill(32,5) /
nonce=fill(24,6), opens with recipient secret fill(32,11)), relayAuth
(message + signature), link (lid, macKeyHex, code, request object
equality, compare code).

`tests/go_vectors.rs` exercises: key derivation (incl. kartr
kid = b64u(sha256(name))[:16]; X25519 seeds deviceA 0x80..0x9f, deviceB
0xa0..0xbf), all 6 valid entries (verify + payload equality + re-sign
reproduces Go's bytes exactly), all 13 invalid entries rejected with
reasons checked against upstream's EXPECTED_REASONS map, derived values
(jwsHash of friend_invite; `x_p2p_proof.invite` / `.friendship` string
forms). Stated boundary: the full v2 object verifiers (objects.ts) are
not in this crate; vectors are exercised at the JWS + strong-key +
expiry layers those verifiers are built on.

## 2. Per-vector verdicts

**All verdicts: UNKNOWN — the test binaries have never executed**
(blocker in §4). No vector is claimed PROVEN or DISPROVEN. The tests are
written, the fixtures are byte-exact, and the code passed a rustfmt parse
check, but per the estate rule (a receipt proves its recorded event, not
its claims) nothing here is TEST-VERIFIED until cargo test actually runs
green and the output is recorded.

## 3. Declared scope limits (not silently dropped)

- `IdentityChain` store class (identitydoc.ts from ~line 552) — NOT
  ported; it is a storage layer, belongs with Agent 2's store work.
- `parsePlaintextV3` (v3/envelope.ts) — NOT ported; session-layer concern.
- Relay caps verification (caps.ts) — out of phase-2 scope.
- The strong-ik memo in identity-doc signature verification — not
  reproduced (semantics-neutral optimisation).
- Upstream `checkSecret` throws a CLI-layer `usage` error; the port maps
  it to `malformed` (wire layer has no `usage` reason).
- Invite secret is **13 bytes**, not 16 (phase-2 correction to phase 1b);
  `INVITE_ADMIT_INFO = "p2p/v3/relay-admit"`, `INVITE_KEY_INFO =
  "p2p/v3/invite-key"` (phase-2 corrections, from source).
- ed25519-dalek strict-verify equivalence: the port implements strict
  verification manually over curve25519-dalek (see §1); whether it is
  verdict-identical to noble's on every edge input is exactly what the
  go-vectors invalid set will settle — once it can run.

## 4. The blocker: VM execution fault (evidence)

Since 2026-11-28 ~05:20 UTC, freshly linked executables on this VM are
intermittently denied execution: exit 126 / EACCES when run directly,
SIGSEGV (signal 11) when cargo runs them as build scripts. This is the
fault family documented in the factory-engine spawn-denial finding
(AGENTS.md, 2026-11-27). Established by controlled experiment:

- A cargo-produced binary and a direct-rustc binary with **byte-identical
  content (same sha256)** differ in fate at the same instant: the
  rustc-direct one runs, the cargo one is denied (hwtest pair, 06:12 UTC).
- Copies, appended-byte variants, stripped variants and
  build-id-removed variants of a denied binary stay denied; binaries
  born in an "open" window keep running indefinitely afterwards. The
  latch is per-file at creation time.
- The denial currently hits every cargo build-script execution in this
  workspace (libc, generic-array, proc-macro2, quote — the four
  build-script crates left after the url/getrandom removals), and also
  hit a **fresh child agent's** identical build (3 attempts, exit 101,
  log: `~/workspace/operation-ix/agent1-child-build.log`), so it is not
  specific to this session's process tree.
- Compilation itself is unaffected; only execution of newly linked
  binaries is gated. No dependency `output` file exists yet in
  `target/debug/build/` for the four gated units.

## 5. Recovery in progress

`~/workspace/operation-ix/agent1-window-hunter.sh` is running: it probes
with a fresh trivial binary every 15 s; when a probe runs (window open),
it purges the born-denied build-script binaries + fingerprints and runs
`cargo test -p p2p-crypto -p p2p-wire --offline`, logging everything to
`~/workspace/operation-ix/agent1-build-loop.log`. It exits on
`HUNTER_SUCCESS` (test result lines present) or `HUNTER_COMPILE_ERROR`
(real rustc errors — none seen yet; the code has never reached rustc).
When success lands, this report's §2 gets the recorded per-vector
results and the status promotes to TEST-VERIFIED for the vector scope.

## 6. Completion boundary (10-state ladder)

- p2p-crypto / p2p-wire source: **IMPLEMENTED** (not BUILD-VERIFIED).
- Fixtures: transcribed + hash-verified (proven as file copies).
- Known-answer vectors: **UNKNOWN** (written, never executed).
- **Live wire interop with upstream: UNKNOWN** — no live test against a
  TypeScript peer has happened; byte-identity against the recorded
  vectors is the strongest claim available even after the tests run,
  and it is not yet available.
- Nothing in this phase is COMPLETE.
