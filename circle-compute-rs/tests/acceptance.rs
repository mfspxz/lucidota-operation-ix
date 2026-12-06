//! Acceptance predicates from the design (§5), implemented as real tests
//! against the crate's **public API only**. That restriction is itself part
//! of the evidence: an external test crate cannot mint a grant, insert a
//! lease, or reach a backend except through `Governor`'s consent paths and
//! the single `dispatch` method — which is the structural property of
//! design §3 stated operationally.
//!
//! Implemented here: N1, N2, N4, N5, N7, and P2's shape (CPU stub).
//! Not implemented (later phases, per the design's own boundary): P1
//! (transport advertisement), P3's artifact-plane fetch, P4 (real CI),
//! P5 (serving data plane), P6 (adapter disconnect), N3 (covered by a unit
//! test below but the transport half is upstream's), N6 (sandbox layer),
//! N8 (transport layer).

use circle_compute_rs::wire::JobRequest;
use circle_compute_rs::{
    sha256_hex, Ceilings, ConsentNotice, CpuStubAdapter, DispatchError, Governor, JobClass,
    JobState, RefusalCode, RequestOutcome,
};
use circle_compute_rs::{ComputeOffer, ConsentMode, StandingPolicy, Verdict};

const NOW: u64 = 1_000_000;
const TTL: u64 = 3_600;

fn offer() -> ComputeOffer {
    ComputeOffer {
        circle: "circle-1".to_string(),
        classes: vec![JobClass::Ci, JobClass::Inference, JobClass::Batch],
        backends: vec!["cpu-stub".to_string()],
        backend: "cpu-stub".to_string(),
        ceilings: Ceilings {
            max_wall_sec: 1800,
            max_vram_mib: 65_536,
        },
    }
}

fn governor_mode_a() -> Governor {
    let mut g = Governor::new(offer(), ConsentMode::PerJob, NOW, TTL);
    g.add_circle_member("user-requester");
    g
}

fn governor_mode_b() -> Governor {
    let policy = StandingPolicy {
        classes: vec![JobClass::Inference, JobClass::Batch],
        ceilings: Ceilings {
            max_wall_sec: 600,
            max_vram_mib: 8_192,
        },
    };
    let mut g = Governor::new(offer(), ConsentMode::Standing(policy), NOW, TTL);
    g.add_circle_member("user-requester");
    g
}

fn request(job_id: &str) -> JobRequest {
    JobRequest {
        job_id: job_id.to_string(),
        requester_user: "user-requester".to_string(),
        requester_device: "device-1".to_string(),
        circle: "circle-1".to_string(),
        class: JobClass::Inference,
        spec_sha256: sha256_hex(b"job spec v1"),
        input_sha256s: vec![sha256_hex(b"input-a"), sha256_hex(b"input-b")],
        required_secrets: vec![],
        requested_egress: vec![],
        ask: Ceilings {
            max_wall_sec: 600,
            max_vram_mib: 8_192,
        },
        backend_pref: "cpu-stub".to_string(),
        expires_at: NOW + 7_200,
    }
}

fn declared_inputs(req: &JobRequest) -> Vec<String> {
    req.input_sha256s.clone()
}

// ---------------------------------------------------------------------
// P2 (shape) — consented job executes, result hash verifies, receipt
// record emitted. CPU stub adapter: this proves the lifecycle, NOT any
// real computation (design §5's demo runs this against the AMD adapter
// under MITOCHONDRIA-EXEC; here the adapter id in the receipt must say
// "cpu-stub", honestly).
// ---------------------------------------------------------------------
#[test]
fn p2_consented_job_executes_and_receipt_verifies() {
    let mut g = governor_mode_b();
    let req = request("job-p2");
    let inputs = declared_inputs(&req);

    // Mode B: inside policy bounds → automatic consent, grant+lease minted.
    let outcome = g.receive_request(req);
    let (grant_id, lease_id) = match outcome {
        RequestOutcome::Consented { grant_id, lease_id } => (grant_id, lease_id),
        other => panic!("expected Consented, got {other:?}"),
    };
    assert!(g.grant_exists(&grant_id));
    assert!(g.lease_exists(&lease_id));
    assert_eq!(g.job_state("job-p2"), Some(JobState::Leased));
    assert_eq!(g.consent_receipts().len(), 1);

    let mut backend = CpuStubAdapter::new();
    let receipt = g
        .dispatch("job-p2", &inputs, &mut backend)
        .expect("consented dispatch must succeed");
    assert_eq!(backend.execution_count, 1);

    // Receipt content per design §2.5 step 5.
    assert_eq!(receipt.job_id, "job-p2");
    assert_eq!(receipt.lease_id, lease_id);
    assert_eq!(receipt.grant_ref, grant_id);
    assert_eq!(receipt.backend_id, "cpu-stub"); // stub, labelled — never blurred
    assert_eq!(receipt.verdict, Verdict::Pass);
    assert_eq!(receipt.input_sha256s, inputs);

    // Result hash verifies independently of the governor: recompute the
    // stub's deterministic output from public data and check the receipt.
    let expected_output = format!(
        "circle-compute cpu-stub output\njob={}\nspec={}\ninputs={}\n",
        "job-p2",
        sha256_hex(b"job spec v1"),
        inputs.join(",")
    );
    assert_eq!(
        receipt.output_sha256s,
        vec![sha256_hex(expected_output.as_bytes())]
    );

    // The receipt is retained in the governor's receipt store (the Proof
    // Ledger record in estate wiring), and release completes the lifecycle.
    assert_eq!(g.receipts(), std::slice::from_ref(&receipt));
    assert_eq!(g.job_state("job-p2"), Some(JobState::VerifiedResult));
    g.release("job-p2").expect("release after verification");
    assert_eq!(g.job_state("job-p2"), Some(JobState::Released));
}

/// P2 via Mode A: explicit operator approval produces the same lifecycle,
/// and the issued consent notice verifies against governor state.
#[test]
fn p2_mode_a_operator_approval_path() {
    let mut g = governor_mode_a();
    let req = request("job-p2a");
    let inputs = declared_inputs(&req);
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);

    let issued = g.approve("job-p2a").expect("operator approval");
    assert!(g.verify_notice(&issued.notice));
    assert_eq!(g.job_state("job-p2a"), Some(JobState::Leased));

    let mut backend = CpuStubAdapter::new();
    let receipt = g.dispatch("job-p2a", &inputs, &mut backend).unwrap();
    assert_eq!(receipt.verdict, Verdict::Pass);
    assert_eq!(backend.execution_count, 1);
}

// ---------------------------------------------------------------------
// N1 — No consent, no execution. Mode A, operator does not approve:
// typed decline `consent_required`, zero dispatch attempts reach the
// backend, no lease exists.
// ---------------------------------------------------------------------
#[test]
fn n1_no_consent_no_execution() {
    let mut g = governor_mode_a();
    let req = request("job-n1");
    let inputs = declared_inputs(&req);
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);

    // Dispatch attempt before any decision: refused, backend untouched.
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-n1", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0, "zero dispatches without consent");

    // Operator declines: explicit typed terminal state.
    g.decline("job-n1").expect("decline a pending job");
    assert_eq!(
        g.job_state("job-n1"),
        Some(JobState::Denied(RefusalCode::ConsentRequired))
    );

    // Still nothing can run, and no lease was ever minted.
    let err = g.dispatch("job-n1", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0);
    assert!(g.consent_receipts().is_empty());
    assert!(g.receipts().is_empty());
}

// ---------------------------------------------------------------------
// N2 — Revoked device, no execution. Consent granted, then the
// requester's device is revoked before dispatch: the run-time check
// fails, job terminates `device_revoked`, zero execution.
// ---------------------------------------------------------------------
#[test]
fn n2_revoked_device_no_execution() {
    let mut g = governor_mode_b();
    let req = request("job-n2");
    let inputs = declared_inputs(&req);
    match g.receive_request(req) {
        RequestOutcome::Consented { .. } => {}
        other => panic!("expected Consented, got {other:?}"),
    }
    assert_eq!(g.job_state("job-n2"), Some(JobState::Leased));

    // Device revoked after consent, before dispatch (design §2.8).
    g.revoke_device("device-1");

    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-n2", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::DeviceRevoked));
    assert_eq!(backend.execution_count, 0, "revoked device must not execute");
    assert_eq!(
        g.job_state("job-n2"),
        Some(JobState::Denied(RefusalCode::DeviceRevoked))
    );
    assert!(g.receipts().is_empty());
    // The cutoff is also a logged security event.
    assert!(g
        .security_events()
        .iter()
        .any(|e| e.job_id == "job-n2" && e.code == RefusalCode::DeviceRevoked));
}

// ---------------------------------------------------------------------
// N4 — Forged consent gets nothing. A fabricated `job-consent` notice
// naming a lease the governor never issued: the lookup fails, dispatch
// requires the local grant lookup to succeed, nothing runs. This is the
// predicate that proves the wire is not the authority (§2.0.1/§2.0.4).
// ---------------------------------------------------------------------
#[test]
fn n4_forged_consent_notice_gets_nothing() {
    let mut g = governor_mode_a();
    let req = request("job-n4");
    let inputs = declared_inputs(&req);
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);

    // The requester fabricates a consent notice out of thin air.
    let forged = ConsentNotice {
        job_id: "job-n4".to_string(),
        lease_id: "lease-9999".to_string(),
        grant_ref: "grant-9999".to_string(),
        ceilings: Ceilings {
            max_wall_sec: 600,
            max_vram_mib: 8_192,
        },
        lease_exp: NOW + TTL,
    };

    // The notice fails verification against governor state…
    assert!(!g.verify_notice(&forged));
    assert!(!g.lease_exists(&forged.lease_id));
    assert!(!g.grant_exists(&forged.grant_ref));

    // …and there is no API that could turn it into authority anyway:
    // dispatch consults only the governor's own stores, finds no grant,
    // and refuses. The backend is never touched.
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-n4", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0);
    assert!(g.receipts().is_empty());

    // Same for a job that was never even requested.
    let err = g.dispatch("job-never-existed", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0);
}

// ---------------------------------------------------------------------
// N5 — Replayed request, single execution. The same job-request is
// delivered twice (normal multi-relay fan-out, and the adversarial
// replay): one consent record, one lease, one execution, one result.
// ---------------------------------------------------------------------
#[test]
fn n5_replayed_request_single_execution() {
    let mut g = governor_mode_b();
    let req = request("job-n5");
    let inputs = declared_inputs(&req);

    let first = g.receive_request(req.clone());
    match first {
        RequestOutcome::Consented { .. } => {}
        other => panic!("expected Consented, got {other:?}"),
    }

    // Byte-identical replay of the same request.
    let second = g.receive_request(req);
    match second {
        RequestOutcome::Duplicate { state } => {
            assert_eq!(state, JobState::Leased);
        }
        other => panic!("expected Duplicate, got {other:?}"),
    }
    assert_eq!(g.consent_receipts().len(), 1, "exactly one consent record");

    let mut backend = CpuStubAdapter::new();
    g.dispatch("job-n5", &inputs, &mut backend)
        .expect("the one consented execution");
    assert_eq!(backend.execution_count, 1);

    // A second dispatch (e.g. triggered by the replayed delivery) cannot
    // re-execute: the lease is consumed.
    let err = g.dispatch("job-n5", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::LeaseExpired));
    assert_eq!(backend.execution_count, 1, "exactly one execution");
    assert_eq!(g.receipts().len(), 1, "exactly one result receipt");
}

// ---------------------------------------------------------------------
// N7 — Secret-shaped spec refused early. A spec declaring a required
// donor secret is declined at consent time with `secret_access_denied`
// and never reaches dispatch.
// ---------------------------------------------------------------------
#[test]
fn n7_secret_shaped_spec_refused_at_consent() {
    let mut g = governor_mode_b(); // even under auto-consent policy
    let mut req = request("job-n7");
    req.required_secrets = vec!["DONOR_API_KEY".to_string()];

    let outcome = g.receive_request(req);
    assert_eq!(
        outcome,
        RequestOutcome::Refused {
            code: RefusalCode::SecretAccessDenied
        }
    );
    assert_eq!(
        g.job_state("job-n7"),
        Some(JobState::Denied(RefusalCode::SecretAccessDenied))
    );
    // No grant, no lease, no consent receipt — refused before any of the
    // machinery that could lead to dispatch exists.
    assert!(g.consent_receipts().is_empty());

    let mut backend = CpuStubAdapter::new();
    let err = g
        .dispatch("job-n7", &[], &mut backend)
        .unwrap_err();
    assert_eq!(
        err,
        DispatchError::Refused(RefusalCode::SecretAccessDenied)
    );
    assert_eq!(backend.execution_count, 0);
}

// ---------------------------------------------------------------------
// Supporting unit-level coverage of the remaining typed refusals and
// lifecycle edges the predicates rely on.
// ---------------------------------------------------------------------

#[test]
fn circle_membership_required_for_strangers() {
    let mut g = governor_mode_b();
    let mut req = request("job-x1");
    req.requester_user = "user-stranger".to_string();
    assert_eq!(
        g.receive_request(req),
        RequestOutcome::Refused {
            code: RefusalCode::CircleMembershipRequired
        }
    );
}

#[test]
fn class_not_offered_and_ceiling_exceeded_are_typed() {
    let mut g = governor_mode_b();
    let mut req = request("job-x2");
    req.class = JobClass::Embedding; // not in the offer
    assert_eq!(
        g.receive_request(req),
        RequestOutcome::Refused {
            code: RefusalCode::JobClassNotOffered
        }
    );

    let mut req = request("job-x3");
    req.ask.max_vram_mib = 1_000_000; // beyond the offer's ceilings
    assert_eq!(
        g.receive_request(req),
        RequestOutcome::Refused {
            code: RefusalCode::ResourceCeilingExceeded
        }
    );
}

#[test]
fn mode_b_out_of_policy_falls_back_to_per_job_consent() {
    let mut g = governor_mode_b();
    let mut req = request("job-x4");
    req.ask.max_wall_sec = 1_200; // policy caps at 600 → Mode A fallback
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);
    // Operator can still approve it explicitly.
    assert!(g.approve("job-x4").is_ok());
    assert_eq!(g.job_state("job-x4"), Some(JobState::Leased));
}

#[test]
fn grant_revocation_stops_dispatch() {
    let mut g = governor_mode_b();
    let req = request("job-x5");
    let inputs = declared_inputs(&req);
    let grant_id = match g.receive_request(req) {
        RequestOutcome::Consented { grant_id, .. } => grant_id,
        other => panic!("expected Consented, got {other:?}"),
    };
    g.revoke_grant(&grant_id);
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-x5", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRevoked));
    assert_eq!(backend.execution_count, 0);
    assert_eq!(
        g.job_state("job-x5"),
        Some(JobState::Denied(RefusalCode::ConsentRevoked))
    );
}

#[test]
fn lease_expiry_stops_dispatch() {
    let mut g = governor_mode_b();
    let req = request("job-x6");
    let inputs = declared_inputs(&req);
    match g.receive_request(req) {
        RequestOutcome::Consented { .. } => {}
        other => panic!("expected Consented, got {other:?}"),
    }
    g.advance_time(TTL + 1);
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-x6", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::LeaseExpired));
    assert_eq!(backend.execution_count, 0);
    assert_eq!(g.job_state("job-x6"), Some(JobState::Expired));
}

#[test]
fn input_hash_mismatch_is_integrity_failure() {
    let mut g = governor_mode_b();
    let req = request("job-x7");
    match g.receive_request(req) {
        RequestOutcome::Consented { .. } => {}
        other => panic!("expected Consented, got {other:?}"),
    }
    // Fetched inputs do not match the hashes declared in the request.
    let wrong = vec![sha256_hex(b"tampered-input")];
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-x7", &wrong, &mut backend).unwrap_err();
    assert_eq!(
        err,
        DispatchError::Refused(RefusalCode::InputHashMismatch)
    );
    assert_eq!(backend.execution_count, 0, "nothing executes on bad inputs");
    assert_eq!(g.job_state("job-x7"), Some(JobState::IntegrityFailure));
}

#[test]
fn refusal_codes_have_stable_wire_names() {
    // The §4.3 vocabulary, all twelve, with their exact wire strings.
    let cases = [
        (RefusalCode::ConsentRequired, "consent_required"),
        (RefusalCode::ConsentRevoked, "consent_revoked"),
        (RefusalCode::LeaseExpired, "lease_expired"),
        (RefusalCode::DeviceRevoked, "device_revoked"),
        (RefusalCode::CircleMembershipRequired, "circle_membership_required"),
        (RefusalCode::JobClassNotOffered, "job_class_not_offered"),
        (RefusalCode::ResourceCeilingExceeded, "resource_ceiling_exceeded"),
        (RefusalCode::SecretAccessDenied, "secret_access_denied"),
        (RefusalCode::NetworkEgressDenied, "network_egress_denied"),
        (RefusalCode::FilesystemScopeDenied, "filesystem_scope_denied"),
        (RefusalCode::InputHashMismatch, "input_hash_mismatch"),
        (RefusalCode::BackendUnavailable, "backend_unavailable"),
    ];
    assert_eq!(cases.len(), 12);
    for (code, wire) in cases {
        assert_eq!(code.as_str(), wire);
    }
}
