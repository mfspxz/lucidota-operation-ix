//! The donor-side governor: the only component that can consent, grant,
//! lease, dispatch, or refuse (design §2.1).
//!
//! # The structural security property (design §3, final paragraph)
//!
//! The only path from a peer envelope to an executing backend is:
//!
//! ```text
//! governor inbox → grant check (this module's private store)
//!                → lease claim (this module's private store)
//!                → dispatch (the single method that touches a backend)
//! ```
//!
//! This is enforced by the API shape, not by policy comments:
//!
//! * The grant and lease stores are **private fields**. Grants and leases
//!   can be minted only by [`Governor::approve`] (Mode A) or by the
//!   standing-policy path inside [`Governor::receive_request`] (Mode B).
//!   There is no public constructor, no `insert_grant`, no way for a caller
//!   — or a transport layer — to fabricate one.
//! * [`wire::ConsentNotice`] is never an input to any method that decides
//!   anything. It is an *output* of consent, for the requester's
//!   information. [`Governor::verify_notice`] is a read-only lookup a
//!   caller may use to check a notice against governor state; dispatch
//!   ignores notices entirely and re-validates grant + lease itself
//!   (design §2.4, predicate N4).
//! * [`Governor::dispatch`] is the sole method that accepts an
//!   [`ExecutionBackend`], and it runs the full check sequence — standing,
//!   grant, lease, input integrity — before the backend is touched.
//!
//! Consent modes (design §2.4): **Mode A** per-job consent (operator
//! approves each job) and **Mode B** standing scoped policy (requests
//! inside policy bounds are consented automatically; outside bounds they
//! fall back to Mode A). In both modes a per-job grant + lease + consent
//! receipt triple is minted; policy never removes the triple.

use std::collections::{HashMap, HashSet};

use crate::backend::{ExecutionBackend, ExecutionJob};
use crate::receipts::{ReceiptEvent, ReceiptSink};
use crate::sha256::sha256_hex;
use crate::types::wire::{ConsentNotice, JobRequest};
use crate::types::{Ceilings, JobClass, JobSpec, JobState, RefusalCode};

/// What the donor offers to a circle (design §2.2, rendered on the wire as
/// the `compute-offer` state kind; here, the governor's own record of it).
#[derive(Clone, Debug)]
pub struct ComputeOffer {
    pub circle: String,
    pub classes: Vec<JobClass>,
    /// Backends this donor can actually dispatch to, by adapter id.
    pub backends: Vec<String>,
    /// The backend leases are minted for.
    pub backend: String,
    pub ceilings: Ceilings,
}

/// Mode B standing scoped policy (design §2.4): pre-issued bounds inside
/// which consent is automatic. Still per-job grant + lease + receipt.
#[derive(Clone, Debug)]
pub struct StandingPolicy {
    pub classes: Vec<JobClass>,
    pub ceilings: Ceilings,
}

#[derive(Clone, Debug)]
pub enum ConsentMode {
    /// Mode A — every job waits for the operator's per-job decision.
    PerJob,
    /// Mode B — inside `policy`, consent is automatic; outside, Mode A.
    Standing(StandingPolicy),
}

/// Outcome of [`Governor::receive_request`]. Declines are explicit typed
/// outcomes, never silent drops (design §2.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    /// Consent minted (Mode B auto-consent): grant + lease exist.
    Consented { grant_id: String, lease_id: String },
    /// Mode A (or Mode B out-of-bounds): waiting on the operator.
    PendingConsent,
    /// This `job_id` was already received (replay / multi-relay fan-out).
    /// Carries the existing job's state; nothing new was minted (N5).
    Duplicate { state: JobState },
    /// Declined at the consent check, with the typed code.
    Refused { code: RefusalCode },
}

/// Returned when consent is minted: the authoritative ids plus the
/// informational wire notice for the requester (design §2.4).
#[derive(Clone, Debug)]
pub struct ConsentIssued {
    pub grant_id: String,
    pub lease_id: String,
    pub notice: ConsentNotice,
}

/// Proof-of-execution record (design §2.5 step 5). The governor's
/// verification step produces the record and retains it in its receipt
/// store; with a receipt sink attached (phase 2, PC-7) the same record
/// is also emitted as a signed Proof Ledger envelope — see
/// [`crate::receipts`]. It proves the recorded event: job, lease, grant,
/// hashes, adapter, usage, verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReceiptRecord {
    pub job_id: String,
    pub lease_id: String,
    pub grant_ref: String,
    pub spec_sha256: String,
    pub input_sha256s: Vec<String>,
    pub output_sha256s: Vec<String>,
    /// Adapter identity — recorded, never blurred (design §2.5.3). The
    /// phase-1 adapter reports `"cpu-stub"` and that is what lands here.
    pub backend_id: String,
    pub wall_sec: u64,
    pub vram_peak_mib: u64,
    pub verdict: Verdict,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
}

/// A governor-side security event (design §4.3: sandbox denials are logged
/// as security events; forged notices and revoked-device dispatch attempts
/// land here too).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SecurityEvent {
    pub job_id: String,
    pub code: RefusalCode,
    pub detail: String,
}

/// Why a dispatch did not produce a verified receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DispatchError {
    /// A typed refusal from the §4.3 vocabulary.
    Refused(RefusalCode),
    /// The backend reported failure (job → `Failed`).
    BackendFailed,
    /// Output hashes did not verify (job → `IntegrityFailure`).
    IntegrityMismatch,
    /// A Proof Ledger receipt sink is attached and the verified-result
    /// envelope could not be recorded (phase 2, PC-7). Fail closed: the
    /// execution happened and verified, but an unrecorded result is
    /// never presented as a verified result — the job is quarantined
    /// for operator review instead. See [`crate::receipts`].
    LedgerUnavailable,
}

/// Why a consent act (approve / mint) did not produce a grant + lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ConsentError {
    /// A typed refusal from the §4.3 vocabulary.
    Refused(RefusalCode),
    /// A Proof Ledger receipt sink is attached and the consent
    /// envelopes could not be recorded (phase 2, PC-7). Fail closed:
    /// no grant and no lease were minted — a job the ledger cannot
    /// record is a job that does not get authority.
    LedgerUnavailable,
}

#[derive(Clone, Debug)]
struct Grant {
    id: String,
    job_id: String,
    requester_user: String,
    requester_device: String,
    class: JobClass,
    ceilings: Ceilings,
    expires_at: u64,
    revoked: bool,
}

#[derive(Clone, Debug)]
struct Lease {
    id: String,
    job_id: String,
    grant_id: String,
    backend: String,
    ceilings: Ceilings,
    expires_at: u64,
    revoked: bool,
    claimed: bool,
    released: bool,
}

#[derive(Clone, Debug)]
struct JobRecord {
    request: JobRequest,
    spec: JobSpec,
    state: JobState,
    grant_id: Option<String>,
    lease_id: Option<String>,
}

pub struct Governor {
    offer: ComputeOffer,
    mode: ConsentMode,
    /// Logical clock (seconds). Tests drive it explicitly; production
    /// wiring would feed it wall time at the inbox boundary.
    now: u64,
    /// How long a minted grant + lease pair stays live.
    consent_ttl_sec: u64,
    circle_members: HashSet<String>,
    revoked_devices: HashSet<String>,
    grants: HashMap<String, Grant>,
    leases: HashMap<String, Lease>,
    jobs: HashMap<String, JobRecord>,
    receipts: Vec<ReceiptRecord>,
    consent_receipts: Vec<(String, String, String)>, // (job_id, grant_id, lease_id)
    security_events: Vec<SecurityEvent>,
    grant_seq: u64,
    lease_seq: u64,
    /// Phase 2 (PC-7): the Proof Ledger receipt sink, when wired.
    /// `None` = phase-1 behaviour (in-crate retention only). The sink
    /// only ever *receives* events; no decision reads from it.
    receipt_sink: Option<Box<dyn ReceiptSink>>,
    /// (job_id, receipt id) for every envelope successfully emitted.
    ledger_receipts: Vec<(String, String)>,
    /// Counted, never hidden: every failed emission lands here.
    ledger_failures: u64,
    last_ledger_error: Option<String>,
}

impl Governor {
    pub fn new(offer: ComputeOffer, mode: ConsentMode, now: u64, consent_ttl_sec: u64) -> Self {
        Governor {
            offer,
            mode,
            now,
            consent_ttl_sec,
            circle_members: HashSet::new(),
            revoked_devices: HashSet::new(),
            grants: HashMap::new(),
            leases: HashMap::new(),
            jobs: HashMap::new(),
            receipts: Vec::new(),
            consent_receipts: Vec::new(),
            security_events: Vec::new(),
            grant_seq: 0,
            lease_seq: 0,
            receipt_sink: None,
            ledger_receipts: Vec::new(),
            ledger_failures: 0,
            last_ledger_error: None,
        }
    }

    /// Attach a Proof Ledger receipt sink (phase 2 wiring). From this
    /// point, consent mints and verified results fail closed when the
    /// sink cannot record them — see [`crate::receipts`] for the exact
    /// failure semantics. Attaching a sink changes no decision logic:
    /// receipts remain outputs, never inputs.
    pub fn attach_receipt_sink(&mut self, sink: Box<dyn ReceiptSink>) {
        self.receipt_sink = Some(sink);
    }

    /// True when a receipt sink is wired.
    pub fn has_receipt_sink(&self) -> bool {
        self.receipt_sink.is_some()
    }

    /// (job_id, receipt id) for every receipt envelope emitted, in
    /// emission order. For the Proof Ledger sink the id is the
    /// envelope's `seal`, verifiable with the ledger's own verifier.
    pub fn ledger_receipts(&self) -> &[(String, String)] {
        &self.ledger_receipts
    }

    /// Number of receipt emissions that failed. Zero in phase-1 mode
    /// (no sink) and in healthy wired operation; a non-zero count is
    /// always accompanied by [`Governor::last_ledger_error`].
    pub fn ledger_failure_count(&self) -> u64 {
        self.ledger_failures
    }

    /// The most recent receipt-emission error, verbatim from the sink.
    pub fn last_ledger_error(&self) -> Option<&str> {
        self.last_ledger_error.as_deref()
    }

    /// Emit one receipt event to the attached sink, if any. Success
    /// records the receipt id; failure is counted and retained, then
    /// reported to the caller, which decides the fail-closed response
    /// for its path (consent and verified-result paths block on it;
    /// refusal paths stand regardless — see [`crate::receipts`]).
    fn emit_receipt(&mut self, event: &ReceiptEvent) -> Result<Option<String>, String> {
        match &mut self.receipt_sink {
            None => Ok(None),
            Some(sink) => match sink.emit(event) {
                Ok(id) => {
                    self.ledger_receipts
                        .push((event.job_id().to_string(), id.clone()));
                    Ok(Some(id))
                }
                Err(e) => {
                    self.ledger_failures += 1;
                    self.last_ledger_error = Some(e.clone());
                    Err(e)
                }
            },
        }
    }

    /// Emit on a path whose outcome must not change when the ledger
    /// fails (refusals: already the fail-closed direction). The failure
    /// is still counted by `emit_receipt` — never silently dropped.
    fn emit_receipt_best_effort(&mut self, event: &ReceiptEvent) {
        let _ = self.emit_receipt(event);
    }

    // ----- clock & standing administration (donor-side acts) -----

    pub fn set_now(&mut self, now: u64) {
        self.now = now;
    }

    pub fn advance_time(&mut self, secs: u64) {
        self.now += secs;
    }

    pub fn add_circle_member(&mut self, user: &str) {
        self.circle_members.insert(user.to_string());
    }

    pub fn remove_circle_member(&mut self, user: &str) {
        self.circle_members.remove(user);
    }

    /// Device revocation (design §2.8): the device leaves the requester's
    /// identity document; the governor treats its standing as ended. Any
    /// dispatch it attempts from now on fails the run-time check (N2).
    pub fn revoke_device(&mut self, device: &str) {
        self.revoked_devices.insert(device.to_string());
    }

    pub fn is_device_revoked(&self, device: &str) -> bool {
        self.revoked_devices.contains(device)
    }

    /// Grant revocation (design §2.8): the executor's run-time grant check
    /// will fail with `consent_revoked`.
    pub fn revoke_grant(&mut self, grant_id: &str) {
        if let Some(g) = self.grants.get_mut(grant_id) {
            g.revoked = true;
        }
    }

    // ----- read-only views -----

    pub fn job_state(&self, job_id: &str) -> Option<JobState> {
        self.jobs.get(job_id).map(|j| j.state)
    }

    pub fn grant_exists(&self, grant_id: &str) -> bool {
        self.grants.contains_key(grant_id)
    }

    pub fn lease_exists(&self, lease_id: &str) -> bool {
        self.leases.contains_key(lease_id)
    }

    pub fn receipts(&self) -> &[ReceiptRecord] {
        &self.receipts
    }

    /// Consent receipts: the (job, grant, lease) triples minted at consent
    /// (design §2.4: consent is recorded donor-side).
    pub fn consent_receipts(&self) -> &[(String, String, String)] {
        &self.consent_receipts
    }

    pub fn security_events(&self) -> &[SecurityEvent] {
        &self.security_events
    }

    /// Read-only check of a consent notice against governor state: true
    /// only if the named lease exists, is bound to the named grant and job,
    /// and both are live. **This decides nothing** — it exists so a caller
    /// can see a notice is forged (N4). Dispatch never consults it.
    pub fn verify_notice(&self, notice: &ConsentNotice) -> bool {
        let lease = match self.leases.get(&notice.lease_id) {
            Some(l) => l,
            None => return false,
        };
        if lease.job_id != notice.job_id || lease.grant_id != notice.grant_ref {
            return false;
        }
        if lease.revoked || lease.released || lease.expires_at <= self.now {
            return false;
        }
        match self.grants.get(&notice.grant_ref) {
            Some(g) => !g.revoked && g.expires_at > self.now && g.job_id == notice.job_id,
            None => false,
        }
    }

    // ----- the lifecycle -----

    /// Inbox entry point: a `job-request` arrives as labelled peer data and
    /// goes through the consent check (design §2.3, §2.4). Standing,
    /// offer-fit, ceiling and secret checks run here — at consent time,
    /// before any grant or lease can exist for the job.
    pub fn receive_request(&mut self, req: JobRequest) -> RequestOutcome {
        // Replay / fan-out dedup on job_id (design §3; predicate N5).
        if let Some(existing) = self.jobs.get(&req.job_id) {
            return RequestOutcome::Duplicate {
                state: existing.state,
            };
        }

        let spec = JobSpec {
            spec_sha256: req.spec_sha256.clone(),
            input_sha256s: req.input_sha256s.clone(),
            required_secrets: req.required_secrets.clone(),
            requested_egress: req.requested_egress.clone(),
        };
        let mut record = JobRecord {
            request: req.clone(),
            spec,
            state: JobState::Requested,
            grant_id: None,
            lease_id: None,
        };

        // A request that has already expired is not a consent candidate:
        // terminal Expired (ENDOSYMBIOSIS §11), reported typed.
        if req.expires_at <= self.now {
            record.state = JobState::Expired;
            let job_id = req.job_id.clone();
            self.jobs.insert(req.job_id.clone(), record);
            self.emit_receipt_best_effort(&ReceiptEvent::ConsentRefused {
                job_id,
                code: RefusalCode::LeaseExpired,
            });
            return RequestOutcome::Refused {
                code: RefusalCode::LeaseExpired,
            };
        }

        // Consent-check pipeline. Every failure is a typed refusal and a
        // terminal Denied state — recorded, never a silent drop.
        let refusal = self.consent_check(&req);
        if let Some(code) = refusal {
            record.state = JobState::Denied(code);
            let job_id = req.job_id.clone();
            self.jobs.insert(req.job_id.clone(), record);
            self.emit_receipt_best_effort(&ReceiptEvent::ConsentRefused {
                job_id,
                code,
            });
            return RequestOutcome::Refused { code };
        }

        // Mode B auto-consent if the request is inside policy bounds;
        // otherwise it waits for the operator (Mode A path).
        let auto = match &self.mode {
            ConsentMode::PerJob => false,
            ConsentMode::Standing(policy) => {
                policy.classes.contains(&req.class) && policy.ceilings.covers(&req.ask)
            }
        };

        self.jobs.insert(req.job_id.clone(), record);
        if auto {
            match self.mint_consent(&req.job_id) {
                Ok(issued) => RequestOutcome::Consented {
                    grant_id: issued.grant_id,
                    lease_id: issued.lease_id,
                },
                // Fail closed (PC-7): the ledger could not record the
                // consent, so no grant/lease exist. The job is parked
                // at ConsentPending — the operator can approve it via
                // the Mode A path once the ledger is healthy, and the
                // failure is counted in `ledger_failure_count`.
                Err(_) => {
                    self.jobs.get_mut(&req.job_id).unwrap().state = JobState::ConsentPending;
                    RequestOutcome::PendingConsent
                }
            }
        } else {
            self.jobs.get_mut(&req.job_id).unwrap().state = JobState::ConsentPending;
            RequestOutcome::PendingConsent
        }
    }

    /// The consent-time checks, in order. Returns the refusal code for the
    /// first failure, or `None` if the request may be consented.
    fn consent_check(&self, req: &JobRequest) -> Option<RefusalCode> {
        if req.circle != self.offer.circle || !self.circle_members.contains(&req.requester_user) {
            return Some(RefusalCode::CircleMembershipRequired);
        }
        if self.revoked_devices.contains(&req.requester_device) {
            return Some(RefusalCode::DeviceRevoked);
        }
        if !self.offer.classes.contains(&req.class) {
            return Some(RefusalCode::JobClassNotOffered);
        }
        if !self.offer.ceilings.covers(&req.ask) {
            return Some(RefusalCode::ResourceCeilingExceeded);
        }
        // N7: a spec declaring a need for donor secrets is refused here, at
        // consent time — never dispatched and watched (design §4.1).
        if !req.required_secrets.is_empty() {
            return Some(RefusalCode::SecretAccessDenied);
        }
        None
    }

    /// Mode A: the operator approves a pending job. Mints the per-job
    /// grant + lease + consent receipt triple (design §2.4). With a
    /// receipt sink attached, a ledger failure mints nothing and is
    /// reported as `ConsentError::LedgerUnavailable` (fail closed).
    pub fn approve(&mut self, job_id: &str) -> Result<ConsentIssued, ConsentError> {
        let (state, req) = match self.jobs.get(job_id) {
            Some(j) => (j.state, j.request.clone()),
            None => return Err(ConsentError::Refused(RefusalCode::ConsentRequired)),
        };
        if state != JobState::ConsentPending {
            return Err(ConsentError::Refused(RefusalCode::ConsentRequired));
        }
        // Standing may have changed while the job waited; re-check the
        // parts of the consent pipeline that can move (device, circle,
        // secrets are immutable in the request; device/circle are not).
        if self.revoked_devices.contains(&req.requester_device) {
            self.jobs.get_mut(job_id).unwrap().state = JobState::Denied(RefusalCode::DeviceRevoked);
            self.emit_receipt_best_effort(&ReceiptEvent::ConsentRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::DeviceRevoked,
            });
            return Err(ConsentError::Refused(RefusalCode::DeviceRevoked));
        }
        if !self.circle_members.contains(&req.requester_user) {
            self.jobs.get_mut(job_id).unwrap().state =
                JobState::Denied(RefusalCode::CircleMembershipRequired);
            self.emit_receipt_best_effort(&ReceiptEvent::ConsentRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::CircleMembershipRequired,
            });
            return Err(ConsentError::Refused(
                RefusalCode::CircleMembershipRequired,
            ));
        }
        self.mint_consent(job_id)
    }

    /// Mode A: the operator does not approve. Explicit typed decline with
    /// `consent_required` (design §2.4, predicate N1's observable outcome).
    pub fn decline(&mut self, job_id: &str) -> Result<(), RefusalCode> {
        match self.jobs.get_mut(job_id) {
            Some(j) if j.state == JobState::ConsentPending => {
                j.state = JobState::Denied(RefusalCode::ConsentRequired);
                self.emit_receipt_best_effort(&ReceiptEvent::ConsentRefused {
                    job_id: job_id.to_string(),
                    code: RefusalCode::ConsentRequired,
                });
                Ok(())
            }
            _ => Err(RefusalCode::ConsentRequired),
        }
    }

    /// Mint grant + lease + consent receipt for a job and mark it Leased.
    /// Private: the only callers are the Mode A approve path and the
    /// Mode B auto-consent path. There is deliberately no other way for a
    /// grant or lease to come into existence in this crate.
    ///
    /// Phase 2 ordering (PC-7): when a receipt sink is attached, the
    /// consent-granted and lease-issued envelopes are emitted **before**
    /// the grant/lease are committed to the stores. If emission fails,
    /// nothing is minted and the job's state is untouched — the ledger
    /// may honestly show a grant attempt, but no authority exists.
    fn mint_consent(&mut self, job_id: &str) -> Result<ConsentIssued, ConsentError> {
        let req = self.jobs.get(job_id).unwrap().request.clone();
        let grant_id = format!("grant-{:04}", self.grant_seq + 1);
        let lease_id = format!("lease-{:04}", self.lease_seq + 1);
        let expires_at = self.now + self.consent_ttl_sec;

        if self.receipt_sink.is_some() {
            let consent_mode = match &self.mode {
                ConsentMode::PerJob => "per_job",
                ConsentMode::Standing(_) => "standing_policy",
            };
            self.emit_receipt(&ReceiptEvent::ConsentGranted {
                job_id: job_id.to_string(),
                grant_id: grant_id.clone(),
                lease_id: lease_id.clone(),
                requester_user: req.requester_user.clone(),
                requester_device: req.requester_device.clone(),
                class: req.class.as_str().to_string(),
                ceilings: req.ask,
                expires_at,
                consent_mode: consent_mode.to_string(),
            })
            .map_err(|_| ConsentError::LedgerUnavailable)?;
            self.emit_receipt(&ReceiptEvent::LeaseIssued {
                job_id: job_id.to_string(),
                lease_id: lease_id.clone(),
                grant_id: grant_id.clone(),
                backend: self.offer.backend.clone(),
                ceilings: req.ask,
                expires_at,
            })
            .map_err(|_| ConsentError::LedgerUnavailable)?;
        }
        self.grant_seq += 1;
        self.lease_seq += 1;

        let grant = Grant {
            id: grant_id.clone(),
            job_id: job_id.to_string(),
            requester_user: req.requester_user.clone(),
            requester_device: req.requester_device.clone(),
            class: req.class,
            ceilings: req.ask,
            expires_at,
            revoked: false,
        };
        let lease = Lease {
            id: lease_id.clone(),
            job_id: job_id.to_string(),
            grant_id: grant_id.clone(),
            backend: self.offer.backend.clone(),
            ceilings: req.ask,
            expires_at,
            revoked: false,
            claimed: false,
            released: false,
        };
        self.grants.insert(grant_id.clone(), grant);
        self.leases.insert(lease_id.clone(), lease);

        let job = self.jobs.get_mut(job_id).unwrap();
        job.grant_id = Some(grant_id.clone());
        job.lease_id = Some(lease_id.clone());
        job.state = JobState::Leased;

        self.consent_receipts
            .push((job_id.to_string(), grant_id.clone(), lease_id.clone()));

        Ok(ConsentIssued {
            grant_id: grant_id.clone(),
            lease_id: lease_id.clone(),
            notice: ConsentNotice {
                job_id: job_id.to_string(),
                lease_id,
                grant_ref: grant_id,
                ceilings: req.ask,
                lease_exp: expires_at,
            },
        })
    }

    /// Dispatch authorization + execution + verification — the **only**
    /// method in the crate that touches an execution backend, and it does
    /// so only after, in order: job exists → not terminal → device standing
    /// → circle standing → grant live → lease live and unclaimed → named
    /// backend matches the lease → fetched inputs hash-match the request.
    /// Every failure is typed; the backend is not called on any failure
    /// path (predicates N1, N2, N4, N5 all reduce to observations of this).
    pub fn dispatch(
        &mut self,
        job_id: &str,
        fetched_input_sha256s: &[String],
        backend: &mut dyn ExecutionBackend,
    ) -> Result<ReceiptRecord, DispatchError> {
        use DispatchError::*;
        let job = match self.jobs.get(job_id) {
            Some(j) => j.clone_record(),
            // No job → no grant can exist → nothing may run (N4's shape).
            None => return Err(Refused(RefusalCode::ConsentRequired)),
        };

        // Terminal jobs never re-dispatch; a completed job's second
        // dispatch is a replay, and its lease is consumed (N5).
        match job.state {
            JobState::Denied(code) => return Err(Refused(code)),
            JobState::VerifiedResult | JobState::Released => {
                return Err(Refused(RefusalCode::LeaseExpired))
            }
            JobState::Expired => return Err(Refused(RefusalCode::LeaseExpired)),
            JobState::Cancelled
            | JobState::Failed
            | JobState::Quarantined
            | JobState::ResourceExhausted
            | JobState::IntegrityFailure
            | JobState::Unknown => return Err(Refused(RefusalCode::ConsentRequired)),
            _ => {}
        }

        // Run-time standing re-checks (design §2.5, §2.8; predicate N2):
        // consent was granted against the standing *then*; dispatch is
        // authorized against the standing *now*.
        if self.revoked_devices.contains(&job.request.requester_device) {
            self.set_state(job_id, JobState::Denied(RefusalCode::DeviceRevoked));
            self.security_events.push(SecurityEvent {
                job_id: job_id.to_string(),
                code: RefusalCode::DeviceRevoked,
                detail: "dispatch attempted for revoked device".to_string(),
            });
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::DeviceRevoked,
            });
            return Err(Refused(RefusalCode::DeviceRevoked));
        }
        if !self.circle_members.contains(&job.request.requester_user) {
            self.set_state(
                job_id,
                JobState::Denied(RefusalCode::CircleMembershipRequired),
            );
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::CircleMembershipRequired,
            });
            return Err(Refused(RefusalCode::CircleMembershipRequired));
        }

        // Grant check — against the governor's own store. A consent notice
        // is not consulted here and would prove nothing if it were (N4).
        let grant = match job.grant_id.as_ref().and_then(|id| self.grants.get(id)) {
            Some(g) => g.clone(),
            None => return Err(Refused(RefusalCode::ConsentRequired)),
        };
        if grant.revoked {
            self.set_state(job_id, JobState::Denied(RefusalCode::ConsentRevoked));
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::ConsentRevoked,
            });
            return Err(Refused(RefusalCode::ConsentRevoked));
        }
        // Scope binding: the grant must be for exactly this job, this
        // requester, this device, this class (design §2.4: single-job,
        // non-transferable). Any mismatch is fail-closed.
        if grant.job_id != job_id
            || grant.requester_user != job.request.requester_user
            || grant.requester_device != job.request.requester_device
            || grant.class != job.request.class
            || !grant.ceilings.covers(&job.request.ask)
        {
            return Err(Refused(RefusalCode::ConsentRequired));
        }
        if grant.expires_at <= self.now {
            self.set_state(job_id, JobState::Expired);
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::LeaseExpired,
            });
            return Err(Refused(RefusalCode::LeaseExpired));
        }

        // Lease check + claim.
        let lease = match job.lease_id.as_ref().and_then(|id| self.leases.get(id)) {
            Some(l) => l.clone(),
            None => return Err(Refused(RefusalCode::ConsentRequired)),
        };
        if lease.revoked || lease.released || lease.claimed || lease.expires_at <= self.now {
            self.set_state(job_id, JobState::Expired);
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::LeaseExpired,
            });
            return Err(Refused(RefusalCode::LeaseExpired));
        }

        // The backend presented must be the backend the lease names.
        if backend.adapter_id() != lease.backend {
            // Non-terminal: the job may still be dispatched to the right
            // adapter (design §5 P6's re-lease shape). Nothing ran.
            return Err(Refused(RefusalCode::BackendUnavailable));
        }

        // Inputs are hash-verified before anything executes (§2.5 step 2).
        if fetched_input_sha256s != job.spec.input_sha256s.as_slice() {
            self.set_state(job_id, JobState::IntegrityFailure);
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::InputHashMismatch,
            });
            return Err(Refused(RefusalCode::InputHashMismatch));
        }

        // Claim the lease — from here the job is Queued → Running.
        if let Some(l) = job.lease_id.as_ref().and_then(|id| self.leases.get_mut(id)) {
            l.claimed = true;
        }
        self.set_state(job_id, JobState::Queued);
        self.set_state(job_id, JobState::Running);

        let exec_job = ExecutionJob {
            job_id: job_id.to_string(),
            lease_id: lease.id.clone(),
            class: job.request.class,
            spec_sha256: job.spec.spec_sha256.clone(),
            input_sha256s: job.spec.input_sha256s.clone(),
            ceilings: lease.ceilings,
        };
        let output = match backend.execute(&exec_job) {
            Ok(o) => o,
            Err(_) => {
                self.set_state(job_id, JobState::Failed);
                self.emit_receipt_best_effort(&ReceiptEvent::ExecutionFailed {
                    job_id: job_id.to_string(),
                    lease_id: lease.id.clone(),
                    reason: "backend_failed".to_string(),
                });
                return Err(BackendFailed);
            }
        };
        self.set_state(job_id, JobState::Completed);

        // Ceilings are enforced on reported usage (§4.1: breaching a
        // ceiling kills the job, never a neighbour).
        if output.wall_sec > lease.ceilings.max_wall_sec
            || output.vram_peak_mib > lease.ceilings.max_vram_mib
        {
            self.set_state(job_id, JobState::ResourceExhausted);
            self.emit_receipt_best_effort(&ReceiptEvent::DispatchRefused {
                job_id: job_id.to_string(),
                code: RefusalCode::ResourceCeilingExceeded,
            });
            return Err(Refused(RefusalCode::ResourceCeilingExceeded));
        }

        // Verification (design §2.5 step 5): the verifier recomputes the
        // output hashes; the backend's claims are not taken on trust.
        if output.outputs.len() != output.output_sha256s.len() {
            self.set_state(job_id, JobState::IntegrityFailure);
            self.emit_receipt_best_effort(&ReceiptEvent::ExecutionFailed {
                job_id: job_id.to_string(),
                lease_id: lease.id.clone(),
                reason: "output_integrity_mismatch".to_string(),
            });
            return Err(IntegrityMismatch);
        }
        for (bytes, claimed) in output.outputs.iter().zip(output.output_sha256s.iter()) {
            if &sha256_hex(bytes) != claimed {
                self.set_state(job_id, JobState::IntegrityFailure);
                self.emit_receipt_best_effort(&ReceiptEvent::ExecutionFailed {
                    job_id: job_id.to_string(),
                    lease_id: lease.id.clone(),
                    reason: "output_integrity_mismatch".to_string(),
                });
                return Err(IntegrityMismatch);
            }
        }

        let receipt = ReceiptRecord {
            job_id: job_id.to_string(),
            lease_id: lease.id.clone(),
            grant_ref: grant.id.clone(),
            spec_sha256: job.spec.spec_sha256.clone(),
            input_sha256s: job.spec.input_sha256s.clone(),
            output_sha256s: output.output_sha256s.clone(),
            backend_id: backend.adapter_id().to_string(),
            wall_sec: output.wall_sec,
            vram_peak_mib: output.vram_peak_mib,
            verdict: Verdict::Pass,
        };
        // Phase 2 (PC-7): the Proof Ledger envelope is emitted BEFORE
        // the result counts as verified. If the ledger cannot record
        // it, the job is quarantined and the caller gets
        // LedgerUnavailable — the in-crate receipt is not retained and
        // the state never reaches VerifiedResult.
        if self.receipt_sink.is_some() {
            if self
                .emit_receipt(&ReceiptEvent::VerifiedResult(receipt.clone()))
                .is_err()
            {
                self.set_state(job_id, JobState::Quarantined);
                return Err(DispatchError::LedgerUnavailable);
            }
        }
        self.receipts.push(receipt.clone());
        self.set_state(job_id, JobState::VerifiedResult);
        Ok(receipt)
    }

    /// Release the lease of a verified job (lifecycle end, §2.7).
    pub fn release(&mut self, job_id: &str) -> Result<(), RefusalCode> {
        let job = match self.jobs.get(job_id) {
            Some(j) => j.clone_record(),
            None => return Err(RefusalCode::ConsentRequired),
        };
        if job.state != JobState::VerifiedResult {
            return Err(RefusalCode::ConsentRequired);
        }
        if let Some(l) = job.lease_id.as_ref().and_then(|id| self.leases.get_mut(id)) {
            l.released = true;
        }
        self.set_state(job_id, JobState::Released);
        Ok(())
    }

    /// Governor-side cancellation of a non-terminal job.
    pub fn cancel(&mut self, job_id: &str) -> Result<(), RefusalCode> {
        let state = match self.jobs.get(job_id) {
            Some(j) => j.state,
            None => return Err(RefusalCode::ConsentRequired),
        };
        if state.is_terminal() {
            return Err(RefusalCode::ConsentRequired);
        }
        self.set_state(job_id, JobState::Cancelled);
        Ok(())
    }

    fn set_state(&mut self, job_id: &str, state: JobState) {
        if let Some(j) = self.jobs.get_mut(job_id) {
            j.state = state;
        }
    }
}

impl JobRecord {
    fn clone_record(&self) -> JobRecord {
        JobRecord {
            request: self.request.clone(),
            spec: self.spec.clone(),
            state: self.state,
            grant_id: self.grant_id.clone(),
            lease_id: self.lease_id.clone(),
        }
    }
}
