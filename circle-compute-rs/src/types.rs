//! Core types for the Circle Compute governor core.
//!
//! Everything in the `wire` submodule is *transport data*: plain values that
//! model the `x:lucidota.*` extension-kind bodies of the design (§2). They
//! carry no authority. In particular a [`wire::ConsentNotice`] is
//! informational only (design §2.4): nothing in this crate accepts one as
//! input to a decision. Dispatch authorization is computed exclusively from
//! the governor's own grant and lease stores (design §2.0 invariants 1 & 4).

use std::fmt;

/// Job classes named by the upstream roadmap (design §1.2.2) and the
/// MITOCHONDRIA compute contracts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum JobClass {
    Ci,
    Inference,
    Embedding,
    Reranking,
    Batch,
}

impl JobClass {
    pub fn as_str(&self) -> &'static str {
        match self {
            JobClass::Ci => "ci",
            JobClass::Inference => "inference",
            JobClass::Embedding => "embedding",
            JobClass::Reranking => "reranking",
            JobClass::Batch => "batch",
        }
    }
}

/// Resource ceilings: an offer's maximums, a request's ask, a lease's bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ceilings {
    pub max_wall_sec: u64,
    pub max_vram_mib: u64,
}

impl Ceilings {
    /// True if `ask` fits inside `self` (self = the bound).
    pub fn covers(&self, ask: &Ceilings) -> bool {
        ask.max_wall_sec <= self.max_wall_sec && ask.max_vram_mib <= self.max_vram_mib
    }
}

/// The typed refusal vocabulary of design §4.3 — all twelve codes.
/// Every denial in the governor is one of these; there are no silent drops
/// and no untyped errors on the consent/dispatch path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalCode {
    ConsentRequired,
    ConsentRevoked,
    LeaseExpired,
    DeviceRevoked,
    CircleMembershipRequired,
    JobClassNotOffered,
    ResourceCeilingExceeded,
    SecretAccessDenied,
    NetworkEgressDenied,
    FilesystemScopeDenied,
    InputHashMismatch,
    BackendUnavailable,
}

impl RefusalCode {
    /// The wire string used in `job-decline` bodies / terminal job-status.
    pub fn as_str(&self) -> &'static str {
        match self {
            RefusalCode::ConsentRequired => "consent_required",
            RefusalCode::ConsentRevoked => "consent_revoked",
            RefusalCode::LeaseExpired => "lease_expired",
            RefusalCode::DeviceRevoked => "device_revoked",
            RefusalCode::CircleMembershipRequired => "circle_membership_required",
            RefusalCode::JobClassNotOffered => "job_class_not_offered",
            RefusalCode::ResourceCeilingExceeded => "resource_ceiling_exceeded",
            RefusalCode::SecretAccessDenied => "secret_access_denied",
            RefusalCode::NetworkEgressDenied => "network_egress_denied",
            RefusalCode::FilesystemScopeDenied => "filesystem_scope_denied",
            RefusalCode::InputHashMismatch => "input_hash_mismatch",
            RefusalCode::BackendUnavailable => "backend_unavailable",
        }
    }
}

impl fmt::Display for RefusalCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Lifecycle state of a job, following the design §2.7 flow with the
/// ENDOSYMBIOSIS §11 state names and terminal states.
///
/// Happy path:
/// `Requested → ConsentPending → Authorized → Leased → Queued →
///  Running → Completed → VerifiedResult → Released`
///
/// Terminal states: `Denied`, `Expired`, `Cancelled`, `Failed`,
/// `Quarantined`, `ResourceExhausted`, `IntegrityFailure`, `Unknown`.
/// (`Denied` carries the typed refusal code that ended the job.)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobState {
    /// In the governor inbox, consent check not yet concluded.
    Requested,
    /// Mode A: awaiting the donor operator's per-job decision.
    ConsentPending,
    /// A live capability grant covers this job (design §2.4).
    Authorized,
    /// A governor-issued execution lease is bound to this job.
    Leased,
    /// Lease claimed; waiting for the backend.
    Queued,
    /// Backend executing.
    Running,
    /// Backend finished; result not yet verified.
    Completed,
    /// Verifier recomputed output hashes and they match; receipt emitted.
    VerifiedResult,
    /// Lease released. Successful terminal state.
    Released,
    /// Terminal: refused, with the typed code.
    Denied(RefusalCode),
    /// Terminal: lease (or request) expired before completion.
    Expired,
    /// Terminal: cancelled by the governor.
    Cancelled,
    /// Terminal: backend reported failure.
    Failed,
    /// Terminal: held for operator review (e.g. sandbox security event).
    Quarantined,
    /// Terminal: runtime usage exceeded lease ceilings.
    ResourceExhausted,
    /// Terminal: input or output integrity check failed.
    IntegrityFailure,
    /// Terminal: state could not be determined (fail-closed catch-all).
    Unknown,
}

impl JobState {
    pub fn is_terminal(&self) -> bool {
        matches!(
            self,
            JobState::Released
                | JobState::Denied(_)
                | JobState::Expired
                | JobState::Cancelled
                | JobState::Failed
                | JobState::Quarantined
                | JobState::ResourceExhausted
                | JobState::IntegrityFailure
                | JobState::Unknown
        )
    }
}

/// A job specification as inspected at consent time (design §2.3: the full
/// spec lives in the artifact plane, content-addressed; the governor sees
/// this consent-relevant projection of it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JobSpec {
    /// sha256 of the full spec in the artifact plane (`spec_ref.sha256`).
    pub spec_sha256: String,
    /// Declared input artifacts, by sha256 (design §2.3 `inputs`).
    pub input_sha256s: Vec<String>,
    /// Names of donor secrets the spec declares it requires. Any non-empty
    /// list is refused at consent time with `secret_access_denied`
    /// (design §4.1, predicate N7): a job that needs a donor secret is
    /// never run-and-watched, it is refused before dispatch exists.
    pub required_secrets: Vec<String>,
    /// Network endpoints the job asks to reach. Carried for the sandbox
    /// layer (phase 2); the governor core records but does not enforce
    /// egress — enforcement is the sandbox's, refusals surface as
    /// `network_egress_denied` security events (design §4.1).
    pub requested_egress: Vec<String>,
}

/// Transport-plane data: plain values modelling the `x:lucidota.*`
/// extension-kind bodies (design §2). Nothing here authorizes anything.
pub mod wire {
    use super::{Ceilings, JobClass};

    /// `x:lucidota.job-request` body (design §2.3). Minted and signed by the
    /// requester; on receipt it is *labelled peer data* in the governor
    /// inbox — the first thing that happens to it is a consent check
    /// against the governor's own state, never an execution.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct JobRequest {
        /// Requester-minted job id. Also the replay-dedup key (design §3,
        /// ref-replay-registry row; predicate N5).
        pub job_id: String,
        pub requester_user: String,
        pub requester_device: String,
        pub circle: String,
        pub class: JobClass,
        pub spec_sha256: String,
        pub input_sha256s: Vec<String>,
        pub required_secrets: Vec<String>,
        pub requested_egress: Vec<String>,
        pub ask: Ceilings,
        /// Backend the requester prefers (e.g. "amd-instinct-rocm", "cpu").
        pub backend_pref: String,
        /// Request expiry, logical seconds (governor clock).
        pub expires_at: u64,
    }

    /// `x:lucidota.job-consent` body (design §2.4). **Informational only.**
    /// It tells the requester which lease the donor issued. It is not an
    /// input to any governor decision: dispatch re-validates the grant and
    /// lease against governor state, so a forged, replayed, or stale notice
    /// fails the lookup and nothing runs (predicate N4).
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct ConsentNotice {
        pub job_id: String,
        pub lease_id: String,
        pub grant_ref: String,
        pub ceilings: Ceilings,
        pub lease_exp: u64,
    }

    /// `x:lucidota.job-decline` body (design §2.4): explicit, typed, never a
    /// silent drop.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub struct JobDecline {
        pub job_id: String,
        pub refusal: super::RefusalCode,
    }
}
