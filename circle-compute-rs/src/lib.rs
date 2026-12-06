//! # circle-compute-rs — governor-side core
//!
//! An independent Rust implementation of the Circle Compute capability
//! (design: `~/workspace/operation-ix/circle-compute-design.md`), built to
//! that design, not to a reinterpretation of it. Upstream Circle Compute is
//! a five-line roadmap intention (design §1.1, PROVEN); the wire shapes and
//! lifecycle here are INDEPENDENTLY DESIGNED to be compatible with it and
//! with the Peer2Peer v3 extension seam.
//!
//! ## What this crate is
//!
//! The donor-side governor core: the lifecycle state machine
//! (offer → request → consent check → grant + lease mint → dispatch
//! authorization → result verification → release, design §2.7, with the
//! ENDOSYMBIOSIS §11 terminal states), the twelve typed refusal codes
//! (design §4.3), both consent modes (design §2.4), and the execution
//! backend seam with a labelled CPU **stub** adapter.
//!
//! ## The structural security property
//!
//! There is **no path from a transport message to dispatch** except through
//! grant-check + lease-claim inside [`Governor::dispatch`]. Consent wire
//! notices ([`wire::ConsentNotice`]) are informational outputs, never
//! decision inputs; grants and leases exist only inside the governor's
//! private stores and are minted only by its consent paths. See the
//! [`governor`] module docs for the full statement.
//!
//! ## What this crate is not (phase 1 boundaries)
//!
//! * No transport: no Peer2Peer envelopes are sent or received here; the
//!   [`wire`] types model their bodies for the layer that will.
//! * No sandbox: the isolation boundary of design §4 is enforced by the
//!   donor's container/VM layer, not by this core; the core refuses
//!   secret-shaped specs at consent time and records security events.
//! * No real execution backend: the only adapter is the CPU stub. The
//!   MITOCHONDRIA compute contracts (ROCm etc.) plug into
//!   [`ExecutionBackend`] later; nothing here fakes a GPU.
//!
//! ## Phase 2 — Proof Ledger wiring (PC-7)
//!
//! Consent grants, leases, refusals and verified results are emitted as
//! signed Proof Ledger receipts (`lucidota-receipt/1` envelopes) through
//! the [`receipts`] module, behind the [`ReceiptSink`] trait. Receipts
//! are outputs of governor decisions, never inputs: see the
//! [`receipts`] module docs for the fail-closed failure semantics.

mod backend;
mod governor;
pub mod receipts;
mod sha256;
mod types;

pub use backend::{BackendError, CpuStubAdapter, ExecutionBackend, ExecutionJob, ExecutionOutput};
pub use governor::{
    ComputeOffer, ConsentError, ConsentIssued, ConsentMode, DispatchError, Governor, ReceiptRecord,
    RequestOutcome, SecurityEvent, StandingPolicy, Verdict,
};
pub use receipts::{
    read_envelope_file, verify_envelope_file, Json, ProofLedgerSink, ReceiptEvent, ReceiptSink,
    RecordingSink, DEFAULT_PL_BIN, GOVERNOR_ACTOR,
};
pub use sha256::sha256_hex;
pub use types::wire;
pub use types::wire::{ConsentNotice, JobDecline, JobRequest};
pub use types::{Ceilings, JobClass, JobSpec, JobState, RefusalCode};
