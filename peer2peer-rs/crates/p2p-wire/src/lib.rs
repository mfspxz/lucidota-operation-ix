// Copyright 2026 Ix Infrastructure Inc. (upstream) — Rust port, OPERATION IX.
//
// p2p-wire: the wire layer of the Peer2Peer v3 protocol, a semantic port of
// upstream `packages/core/src` (jws.ts, v3/base.ts, v3/identity.ts,
// v3/device.ts, v3/identitydoc.ts, v3/envelope.ts + envelope.ts, v3/relay.ts,
// v3/relayurl.ts, replay.ts, v3/link.ts and the invite half of
// packages/p2p/src/shortcode.ts) at upstream pin
// cddb24722a94211ff2e091a6a885961cbcd89ffd.
//
// Verification is always over the bytes as received; payloads are copied
// field by field, so an unknown field never travels on (unless its issuer
// listed it in `crit`, which this version refuses with
// `unsupported-critical`).

pub mod base;
pub mod device;
pub mod envelope;
pub mod identity;
pub mod identitydoc;
pub mod invite;
pub mod jws;
pub mod link;
pub mod relay;
pub mod relayurl;
pub mod replay;
pub mod sanitize;

pub use p2p_crypto::{P2pError, Result};
