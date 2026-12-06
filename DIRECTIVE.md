# OPERATION IX — RUST ASSIMILATION

Operator directive, Zachary Cameron, 2026-11-27 22:01 CST (verbatim in the "Use Scram API token" side chat). Objective: fork, audit, port and integrate both Ix Infrastructure products into the Cute City estate as independently deployable Rust organelles. Native Rust implementations — do not merely wrap TypeScript.

Upstream (pinned 2026-11-27):
- Peer2Peer: https://github.com/ix-infrastructure/Peer2Peer @ cddb24722a94211ff2e091a6a885961cbcd89ffd
- Ix: https://github.com/ix-infrastructure/Ix @ 80c278e194a457a9c6730fe9d895f4c8f8fa4591

Forks created 2026-11-27 under the gh-authorized account `tissuethotkaliyuga`:
- https://github.com/tissuethotkaliyuga/Peer2Peer
- https://github.com/tissuethotkaliyuga/Ix

Allocation: 4 of the 16 FULL THROTTLE slots — (1) P2P protocol/crypto/identity, (2) P2P transport/persistence/factory integration, (3) Ix parsing/indexing/structural graph, (4) Ix retrieval/MCP/CLI/Lucidota integration. Peer2Peer first, Ix concurrently. Remaining 12 slots maintain production; completed slots return to the general pool.

Key constraints (from the directive):
- Preserve upstream history, licenses, attribution, notices. Keep upstream sync available.
- Maintain upstream wire compatibility wherever demonstrable. Distinguish verified parity from independently designed functionality — Ix's backend source is undistributed, so exact parity cannot be assumed (the principal technical blocker, operator-acknowledged).
- No mandatory Node.js, Docker or ArangoDB dependencies. No mandatory paid services. Local-first, LAN, remote federation.
- Peer messages must never independently authorize execution. Integrate with Diogenes, factory scheduling, capability grants, execution leases, Proof Ledger — authority stays with the governor.
- Do not duplicate existing organelles that already satisfy the contracts (check ~/workspace/capability-registry/registry.jsonl and ~/workspace/organelles/ first — e.g. ref-credential-broker, organelle-manifest, equivalence harness).
- Organelle extraction: identity, cryptography, messaging, relay, presence, conflict detection, source parsing, symbol indexing, structural graph, impact analysis, incremental indexing, deterministic retrieval — domain-neutral, independently composable.
- Targets: Linux x86-64, Windows x86-64, Android ARM64, ARM64 Linux, WASM where applicable, Cloudflare-compatible relay/storage adapters.
- Completion standard: compiling native Rust binaries; upstream-derived compatibility tests passing; verified crypto interoperability; actual agent-to-agent communication; actual estate-wide structural indexing; working factory integration; documented security boundaries; reproducible releases; signed verification receipts. No stubs disguised as features, no invented benchmarks, no speculative percentages.
- Two canonical development pipelines; no thousands of work orders.
- Validate ontology compatibility without modifying the countersigned GO-50 LOCK (operator ruling D1, 2026-11-27).
