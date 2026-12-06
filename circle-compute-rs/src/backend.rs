//! Execution backend seam (design §3: "Execution backend" row — the
//! MITOCHONDRIA compute contracts). The governor is adapter-blind: it
//! dispatches a leased job through this trait and verifies what comes back.
//!
//! Phase 1 ships exactly one adapter: [`CpuStubAdapter`], an honest stub.
//! It performs **no real computation** — it derives deterministic output
//! bytes from the job's spec hash so the consent → lease → dispatch →
//! verify → receipt path can be exercised end to end. It is labelled a stub
//! in its adapter id, in its output, and in every receipt it produces
//! (design §2.5.3: adapter identity is part of the execution record, never
//! blurred). The ROCm/Instinct adapters arrive with the MITOCHONDRIA
//! contracts; nothing here pretends to be a GPU.

use crate::sha256::sha256_hex;
use crate::types::{Ceilings, JobClass};

/// What the governor hands a backend at dispatch: the leased, authorized
/// job — and nothing else. Note what is absent: no grant object, no
/// transport message, no consent notice. The backend receives work only
/// after the governor's grant + lease checks have already passed.
#[derive(Clone, Debug)]
pub struct ExecutionJob {
    pub job_id: String,
    pub lease_id: String,
    pub class: JobClass,
    pub spec_sha256: String,
    pub input_sha256s: Vec<String>,
    pub ceilings: Ceilings,
}

/// What a backend returns. `output_sha256s[i]` is the backend's *claim*
/// about `outputs[i]`; the governor's verifier recomputes the hash and a
/// mismatch is an integrity failure, never a result (design §2.5 step 5).
#[derive(Clone, Debug)]
pub struct ExecutionOutput {
    pub outputs: Vec<Vec<u8>>,
    pub output_sha256s: Vec<String>,
    pub wall_sec: u64,
    pub vram_peak_mib: u64,
}

/// Backend failure is a plain report; the governor maps it to the typed
/// `Failed` terminal state. A backend cannot refuse with a consent code —
/// refusals are the governor's vocabulary, not the adapter's.
#[derive(Clone, Debug)]
pub struct BackendError {
    pub message: String,
}

pub trait ExecutionBackend {
    /// Adapter identity recorded in every receipt (e.g. "cpu-stub").
    fn adapter_id(&self) -> &'static str;
    fn execute(&mut self, job: &ExecutionJob) -> Result<ExecutionOutput, BackendError>;
}

/// **STUB** CPU adapter. Deterministic, does no real work: output bytes are
/// derived from the spec hash and job id so tests can verify the full
/// lifecycle (predicate P2's shape) without pretending any computation —
/// let alone GPU computation — happened.
pub struct CpuStubAdapter {
    /// Number of times `execute` has actually been called. Tests read this
    /// to prove "zero dispatches" / "exactly one execution" (N1/N2/N5).
    pub execution_count: usize,
}

impl CpuStubAdapter {
    pub fn new() -> Self {
        CpuStubAdapter { execution_count: 0 }
    }
}

impl Default for CpuStubAdapter {
    fn default() -> Self {
        Self::new()
    }
}

impl ExecutionBackend for CpuStubAdapter {
    fn adapter_id(&self) -> &'static str {
        "cpu-stub"
    }

    fn execute(&mut self, job: &ExecutionJob) -> Result<ExecutionOutput, BackendError> {
        self.execution_count += 1;
        // Deterministic pseudo-output: explicitly stub-labelled bytes.
        let material = format!(
            "circle-compute cpu-stub output\njob={}\nspec={}\ninputs={}\n",
            job.job_id,
            job.spec_sha256,
            job.input_sha256s.join(",")
        );
        let bytes = material.into_bytes();
        let hash = sha256_hex(&bytes);
        Ok(ExecutionOutput {
            output_sha256s: vec![hash],
            outputs: vec![bytes],
            wall_sec: 1,
            vram_peak_mib: 0,
        })
    }
}
