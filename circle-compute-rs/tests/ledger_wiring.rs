//! Phase 2 acceptance (PC-7): Proof Ledger receipt wiring.
//!
//! These tests run against the **public API only**, with a real
//! [`ProofLedgerSink`] minting `lucidota-receipt/1` envelopes through
//! the Proof Ledger's own shipped `pl` binary (`envelope op=wrap`) and
//! the resulting chain verified by the ledger's own verifier
//! (`pl envelope op=verify` — the exact command an operator would run).
//!
//! The authority key used here is the PUBLIC test key `0x5a * 32` —
//! the same key the Proof Ledger's own envelope fixtures are sealed
//! with (`fixtures/envelope-vectors.json`) — written to a scratch file
//! and passed to `pl` via `$PL_SIG_KEY`. It is not the estate key.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use circle_compute_rs::receipts::{read_envelope_file, verify_envelope_file, Json, ReceiptEvent};
use circle_compute_rs::wire::JobRequest;
use circle_compute_rs::{
    sha256_hex, Ceilings, ConsentError, ConsentNotice, CpuStubAdapter, DispatchError, Governor,
    JobClass, JobState, ProofLedgerSink, ReceiptSink, RecordingSink, RefusalCode, RequestOutcome,
    Verdict,
};
use circle_compute_rs::{ComputeOffer, ConsentMode, StandingPolicy};

const NOW: u64 = 1_000_000;
const TTL: u64 = 3_600;

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn pl_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../proof-ledger/pl")
}

fn tmpdir(tag: &str) -> PathBuf {
    let n = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let d = std::env::temp_dir().join(format!(
        "circle-compute-ledger-test-{}-{tag}-{n}",
        std::process::id()
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Scratch key file holding the PUBLIC test key (hex of 0x5a * 32).
fn test_key_file(dir: &PathBuf) -> PathBuf {
    let kf = dir.join("TEST_SIG_KEY");
    std::fs::write(&kf, "5a".repeat(32)).unwrap();
    kf
}

fn open_sink(chain: &PathBuf, key_file: &PathBuf) -> ProofLedgerSink {
    ProofLedgerSink::open_with_key_file(chain, pl_bin(), key_file).unwrap()
}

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

fn governor_mode_b_with_sink(sink: Box<dyn ReceiptSink>) -> Governor {
    let policy = StandingPolicy {
        classes: vec![JobClass::Inference, JobClass::Batch],
        ceilings: Ceilings {
            max_wall_sec: 600,
            max_vram_mib: 8_192,
        },
    };
    let mut g = Governor::new(offer(), ConsentMode::Standing(policy), NOW, TTL);
    g.add_circle_member("user-requester");
    g.attach_receipt_sink(sink);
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

fn payload_events(chain: &PathBuf) -> Vec<String> {
    read_envelope_file(chain)
        .unwrap()
        .iter()
        .map(|e| {
            e.get("payload")
                .and_then(|p| p.get("event"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

fn field<'a>(env: &'a Json, name: &str) -> &'a str {
    env.get(name).and_then(|v| v.as_str()).unwrap()
}

// ---------------------------------------------------------------------
// PC-7 core: consent → dispatch → verified result produces a signed,
// chain-linked receipt set that the Proof Ledger's own verifier
// (`pl envelope op=verify`) accepts.
// ---------------------------------------------------------------------
#[test]
fn full_run_produces_verifiable_signed_receipt_chain() {
    let dir = tmpdir("full");
    let key_file = test_key_file(&dir);
    let chain = dir.join("receipts.jsonl");
    let mut g = governor_mode_b_with_sink(Box::new(open_sink(&chain, &key_file)));

    let req = request("job-led1");
    let inputs = req.input_sha256s.clone();
    match g.receive_request(req) {
        RequestOutcome::Consented { .. } => {}
        other => panic!("expected Consented, got {other:?}"),
    }
    let mut backend = CpuStubAdapter::new();
    let receipt = g
        .dispatch("job-led1", &inputs, &mut backend)
        .expect("dispatch must succeed with a healthy ledger");
    g.release("job-led1").expect("release");

    // Three envelopes: grant, lease, verified result — in that order.
    assert_eq!(
        payload_events(&chain),
        vec!["consent_granted", "lease_issued", "verified_result"]
    );
    // The governor's recorded receipt ids are the envelopes' seals.
    assert_eq!(g.ledger_receipts().len(), 3);
    assert_eq!(g.ledger_failure_count(), 0);

    // The ledger's own verifier accepts the chain.
    let n = verify_envelope_file(&chain, &pl_bin(), Some(&key_file)).unwrap();
    assert_eq!(n, 3);
    let envs = read_envelope_file(&chain).unwrap();
    assert_eq!(field(&envs[0], "prev_hash"), "GENESIS");
    for (i, (job, seal)) in g.ledger_receipts().iter().enumerate() {
        assert_eq!(job, "job-led1");
        assert_eq!(seal, field(&envs[i], "seal"));
        assert_eq!(field(&envs[i], "claim_id"), "circle-compute:job-led1");
        assert_eq!(field(&envs[i], "env"), "lucidota-receipt/1");
        assert_eq!(field(&envs[i], "actor"), "circle-compute-governor");
        // Every envelope carries the authority signature.
        assert!(field(&envs[i], "sig").starts_with("HS256:"));
    }
    // Chain linkage: each envelope's prev_hash is the previous seal.
    assert_eq!(field(&envs[1], "prev_hash"), field(&envs[0], "seal"));
    assert_eq!(field(&envs[2], "prev_hash"), field(&envs[1], "seal"));
    // Status vocabulary: grant/lease open the chain (claimed); the
    // verified result is a terminal observation (established).
    assert_eq!(field(&envs[0], "status"), "claimed");
    assert_eq!(field(&envs[1], "status"), "claimed");
    assert_eq!(field(&envs[2], "status"), "established");

    // The verified-result payload carries the real receipt fields.
    let payload = envs[2].get("payload").unwrap();
    let outs: Vec<&str> = payload
        .get("output_sha256s")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(outs, receipt.output_sha256s.iter().map(|s| s.as_str()).collect::<Vec<_>>());
    assert_eq!(field(payload, "backend_id"), "cpu-stub");
    assert_eq!(field(payload, "verdict"), "pass");
    assert_eq!(field(payload, "grant_ref"), receipt.grant_ref);
    assert_eq!(field(payload, "lease_id"), receipt.lease_id);
}

// ---------------------------------------------------------------------
// Refusals are ledger facts too — typed, signed, and chained.
// ---------------------------------------------------------------------
#[test]
fn consent_refusal_is_a_signed_ledger_record() {
    let dir = tmpdir("refusal");
    let key_file = test_key_file(&dir);
    let chain = dir.join("receipts.jsonl");
    let mut g = governor_mode_b_with_sink(Box::new(open_sink(&chain, &key_file)));

    let mut req = request("job-led2");
    req.required_secrets = vec!["DONOR_API_KEY".to_string()];
    assert_eq!(
        g.receive_request(req),
        RequestOutcome::Refused {
            code: RefusalCode::SecretAccessDenied
        }
    );
    assert_eq!(payload_events(&chain), vec!["consent_refused"]);
    let envs = read_envelope_file(&chain).unwrap();
    assert_eq!(
        field(envs[0].get("payload").unwrap(), "refusal"),
        "secret_access_denied"
    );
    assert_eq!(field(&envs[0], "status"), "established");
    verify_envelope_file(&chain, &pl_bin(), Some(&key_file)).unwrap();
    assert_eq!(g.ledger_failure_count(), 0);
}

// ---------------------------------------------------------------------
// The chain survives a restart: reopening verifies the existing chain
// and extends it from its tail seal. A tampered chain is refused.
// ---------------------------------------------------------------------
#[test]
fn chain_continues_across_sink_reopen() {
    let dir = tmpdir("reopen");
    let key_file = test_key_file(&dir);
    let chain = dir.join("receipts.jsonl");
    for job in ["job-led3a", "job-led3b"] {
        let mut g = governor_mode_b_with_sink(Box::new(open_sink(&chain, &key_file)));
        let req = request(job);
        let inputs = req.input_sha256s.clone();
        assert!(matches!(
            g.receive_request(req),
            RequestOutcome::Consented { .. }
        ));
        let mut backend = CpuStubAdapter::new();
        g.dispatch(job, &inputs, &mut backend).unwrap();
    }
    assert_eq!(
        verify_envelope_file(&chain, &pl_bin(), Some(&key_file)).unwrap(),
        6
    );

    // A tampered chain is refused at open — never extended.
    let text = std::fs::read_to_string(&chain).unwrap();
    let tampered = text.replacen("cpu-stub", "amd-fake", 1);
    assert_ne!(text, tampered);
    std::fs::write(&chain, tampered).unwrap();
    assert!(ProofLedgerSink::open_with_key_file(&chain, pl_bin(), &key_file).is_err());
    assert!(verify_envelope_file(&chain, &pl_bin(), Some(&key_file)).is_err());
}

// ---------------------------------------------------------------------
// Fail closed at consent: a dead ledger mints no authority.
// ---------------------------------------------------------------------
struct FailingSink;
impl ReceiptSink for FailingSink {
    fn emit(&mut self, _event: &ReceiptEvent) -> Result<String, String> {
        Err("ledger unavailable (test sink)".to_string())
    }
}

#[test]
fn failing_ledger_mints_no_grant_and_no_lease() {
    // Mode B: auto-consent must NOT happen when the consent envelopes
    // cannot be recorded; the job parks at ConsentPending.
    let mut g = governor_mode_b_with_sink(Box::new(FailingSink));
    let req = request("job-led4");
    let inputs = req.input_sha256s.clone();
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);
    assert_eq!(g.job_state("job-led4"), Some(JobState::ConsentPending));
    assert!(g.consent_receipts().is_empty());
    assert!(g.ledger_receipts().is_empty());
    assert!(g.ledger_failure_count() >= 1);
    assert!(g.last_ledger_error().unwrap().contains("ledger unavailable"));

    // Nothing to dispatch: no grant/lease were committed.
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-led4", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0);

    // Mode A: approve reports the ledger failure distinctly.
    let mut g2 = Governor::new(offer(), ConsentMode::PerJob, NOW, TTL);
    g2.add_circle_member("user-requester");
    g2.attach_receipt_sink(Box::new(FailingSink));
    assert_eq!(
        g2.receive_request(request("job-led5")),
        RequestOutcome::PendingConsent
    );
    assert_eq!(
        g2.approve("job-led5").unwrap_err(),
        ConsentError::LedgerUnavailable
    );
    assert_eq!(g2.job_state("job-led5"), Some(JobState::ConsentPending));
    assert!(g2.consent_receipts().is_empty());
}

// ---------------------------------------------------------------------
// Fail closed at the result: an unrecordable verified result is
// quarantined, never presented as verified.
// ---------------------------------------------------------------------
struct FailOnResultSink {
    emitted: usize,
}
impl ReceiptSink for FailOnResultSink {
    fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String> {
        if matches!(event, ReceiptEvent::VerifiedResult(_)) {
            return Err("ledger write failed (test sink)".to_string());
        }
        self.emitted += 1;
        Ok(format!("ok-{}", self.emitted))
    }
}

#[test]
fn unrecordable_result_is_quarantined_not_verified() {
    let mut g = governor_mode_b_with_sink(Box::new(FailOnResultSink { emitted: 0 }));
    let req = request("job-led6");
    let inputs = req.input_sha256s.clone();
    assert!(matches!(
        g.receive_request(req),
        RequestOutcome::Consented { .. }
    ));
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-led6", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::LedgerUnavailable);
    assert_eq!(backend.execution_count, 1, "execution did happen");
    assert_eq!(g.job_state("job-led6"), Some(JobState::Quarantined));
    assert!(
        g.receipts().is_empty(),
        "an unrecorded result is not retained as a receipt"
    );
    assert_eq!(g.ledger_failure_count(), 1);
}

// ---------------------------------------------------------------------
// N4 with the wiring live: forged notices AND forged receipts get
// nothing. Receipts are outputs; there is no path that injects one
// into a decision.
// ---------------------------------------------------------------------
#[test]
fn n4_forged_notice_and_forged_receipt_get_nothing() {
    let dir = tmpdir("n4live");
    let key_file = test_key_file(&dir);
    let chain = dir.join("receipts.jsonl");
    let mut g = Governor::new(offer(), ConsentMode::PerJob, NOW, TTL);
    g.add_circle_member("user-requester");
    g.attach_receipt_sink(Box::new(open_sink(&chain, &key_file)));

    let req = request("job-led7");
    let inputs = req.input_sha256s.clone();
    assert_eq!(g.receive_request(req), RequestOutcome::PendingConsent);

    // Forged consent notice (phase-1 N4, now with a live ledger sink).
    let forged = ConsentNotice {
        job_id: "job-led7".to_string(),
        lease_id: "lease-9999".to_string(),
        grant_ref: "grant-9999".to_string(),
        ceilings: Ceilings {
            max_wall_sec: 600,
            max_vram_mib: 8_192,
        },
        lease_exp: NOW + TTL,
    };
    assert!(!g.verify_notice(&forged));
    let mut backend = CpuStubAdapter::new();
    let err = g.dispatch("job-led7", &inputs, &mut backend).unwrap_err();
    assert_eq!(err, DispatchError::Refused(RefusalCode::ConsentRequired));
    assert_eq!(backend.execution_count, 0);

    // A forged receipt: the attacker uses `pl` itself but with a WRONG
    // key, wrapping a fake verified_result for the job. The ledger's
    // verifier (with the real test key) rejects it — sig mismatch —
    // and, structurally, the governor never reads receipts anyway:
    // job state is untouched and nothing executes.
    let wrong_key_file = dir.join("WRONG_SIG_KEY");
    std::fs::write(&wrong_key_file, "a5".repeat(32)).unwrap();
    let fake_event = ReceiptEvent::VerifiedResult(circle_compute_rs::ReceiptRecord {
        job_id: "job-led7".to_string(),
        lease_id: "lease-9999".to_string(),
        grant_ref: "grant-9999".to_string(),
        spec_sha256: sha256_hex(b"job spec v1"),
        input_sha256s: inputs.clone(),
        output_sha256s: vec![sha256_hex(b"attacker output")],
        backend_id: "cpu-stub".to_string(),
        wall_sec: 1,
        vram_peak_mib: 0,
        verdict: Verdict::Pass,
    });
    let out = std::process::Command::new(pl_bin())
        .args([
            "envelope",
            "op=wrap",
            "actor=attacker",
            "claim_id=circle-compute:job-led7",
            "status=established",
            &format!("payload={}", fake_event.payload_json()),
            "prev=GENESIS",
        ])
        .env("PL_SIG_KEY", &wrong_key_file)
        .output()
        .unwrap();
    assert!(out.status.success(), "attacker's own wrap should succeed under their key");
    let forged_chain = dir.join("forged.jsonl");
    std::fs::write(&forged_chain, out.stdout).unwrap();
    assert!(
        verify_envelope_file(&forged_chain, &pl_bin(), Some(&key_file)).is_err(),
        "the ledger verifier must reject a receipt signed with the wrong key"
    );
    assert_eq!(g.job_state("job-led7"), Some(JobState::ConsentPending));
    assert!(g.receipts().is_empty());
    assert_eq!(backend.execution_count, 0);
    // The governor's own chain was never written: no consent was
    // minted, so its sink emitted nothing.
    assert!(!chain.exists() || read_envelope_file(&chain).unwrap().is_empty());
}

// ---------------------------------------------------------------------
// Trait boundary: a recording sink observes the same event sequence
// with no ledger involved — tests can substitute freely.
// ---------------------------------------------------------------------
#[test]
fn recording_sink_observes_full_event_sequence() {
    #[derive(Debug)]
    struct Shared(std::sync::Arc<std::sync::Mutex<RecordingSink>>);
    impl ReceiptSink for Shared {
        fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String> {
            self.0.lock().unwrap().emit(event)
        }
    }
    let shared = std::sync::Arc::new(std::sync::Mutex::new(RecordingSink::new()));
    let mut g = governor_mode_b_with_sink(Box::new(Shared(shared.clone())));

    let req = request("job-led8");
    let inputs = req.input_sha256s.clone();
    assert!(matches!(
        g.receive_request(req),
        RequestOutcome::Consented { .. }
    ));
    let mut backend = CpuStubAdapter::new();
    g.dispatch("job-led8", &inputs, &mut backend).unwrap();

    let events = &shared.lock().unwrap().events;
    let kinds: Vec<&str> = events.iter().map(|e| e.event_kind()).collect();
    assert_eq!(kinds, vec!["consent_granted", "lease_issued", "verified_result"]);
    assert_eq!(g.ledger_receipts().len(), 3);
    assert_eq!(g.ledger_receipts()[0].1, "recorded-0001");
}
