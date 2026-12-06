# Attribution

This crate is a native Rust re-implementation of the relay storage layer of

    Peer2Peer — Copyright 2026 Ix Infrastructure Inc.
    https://github.com/ix-infrastructure/Peer2Peer
    Pinned upstream commit: cddb24722a94211ff2e091a6a885961cbcd89ffd

Original sources ported: `packages/relay/src/store.ts` and
`packages/relay/src/sqlite-store.ts` (schema, totals maintenance, F-6
eviction policy, invite/device/identity bookkeeping), and the
`storeAndDeliver` eviction cascade from `packages/relay/src/server.ts`.

Licensed under the Apache License, Version 2.0 — see `LICENSE` in this
directory (copied verbatim from upstream). Upstream history, licenses and
notices are preserved in the fork
(`tissuethotkaliyuga/Peer2Peer`) and in the audit clone under
`~/workspace/operation-ix/peer2peer-transport/`.
