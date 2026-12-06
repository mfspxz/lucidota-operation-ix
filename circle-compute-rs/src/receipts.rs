//! Proof Ledger receipt wiring (phase 2, pending claim PC-7).
//!
//! Phase 1 retained receipts as in-crate [`ReceiptRecord`]s. This module
//! wires the governor's decisions to the estate Proof Ledger in the
//! ledger's **real format** — the `lucidota-receipt/1` envelope of
//! `~/workspace/proof-ledger/RECEIPT-ENVELOPE.md` ("Every receipt crossing
//! a trust boundary MUST be wrapped"; "New code MUST NOT invent a second
//! envelope. Extend this one.").
//!
//! ## How the ledger is reused (not forked)
//!
//! The sink drives the Proof Ledger's own shipped tool, the `pl`
//! binary — the same interface operators and estate tooling use:
//!
//! * **Mint:** `pl envelope op=wrap actor=… claim_id=… status=…
//!   payload=… prev=…` — canonical JSON, payload hash, the HS256
//!   authority signature and the chain `seal` are all computed by `pl`
//!   (its `rs/src/envelope.rs`), keyed by the authority key file `pl`
//!   itself reads (`$PL_SIG_KEY` or `~/workspace/keys/PL_SIG_KEY`).
//!   No envelope cryptography exists in this crate.
//! * **Verify:** `pl envelope op=verify file=…` — the ledger's own
//!   verifier, used at sink open (an existing chain must verify before
//!   it is extended) and available to any caller via
//!   [`verify_envelope_file`].
//! * **Append:** envelope lines are appended under an exclusive file
//!   lock with the same discipline as the ledger's writer guard
//!   (`pl::wsign::guarded_append`, F-6): newline check + single write +
//!   fsync + read-back verify. That guard is library code with no CLI
//!   surface, so the *steps* are mirrored here in std-only code; the
//!   mirror is stated plainly rather than dressed as the original.
//!
//! (Linking `pl` as a library crate was attempted first; its graph
//! needs build-script/proc-macro binaries that this VM's platform fault
//! currently refuses to execute — see the phase-2 report. The binary
//! interface is a first-class Proof Ledger surface per its README, and
//! is what the estate's other tools drive.)
//!
//! The chain file is this governor's receipt chain (one envelope per
//! governor decision, `prev_hash`-linked). It is *not* `ledger.jsonl`:
//! the claim ledger's fold (`pl::model::fold`) admits only
//! claim/assertion/verification/checkpoint/repair records, and receipts
//! are envelopes by the ledger's own doctrine — so envelopes are what
//! this sink appends.
//!
//! ## The trait boundary
//!
//! The governor depends only on [`ReceiptSink`]. Production attaches
//! [`ProofLedgerSink`]; tests substitute [`RecordingSink`] (or a failing
//! sink) and observe exactly which events the governor tried to record.
//!
//! ## Direction of flow — receipts are outputs, never inputs
//!
//! A sink can only *receive* events. No governor decision reads from a
//! sink, from an envelope, or from any receipt: dispatch re-validates
//! grant + lease against the governor's private stores exactly as in
//! phase 1 (predicate N4 is unchanged, and is re-tested with this wiring
//! live). A receipt proves the recorded event; it authorizes nothing.
//!
//! ## Failure behaviour — fail closed, never silently dropped
//!
//! The Proof Ledger's own semantics are fail-closed throughout:
//! `envelope::wrap` fails closed when the authority key is unavailable,
//! `verify` rejects missing/invalid sigs with no unsigned path, and
//! `ledger::append` is all-or-nothing under an exclusive lock with fsync
//! before success is reported. This wiring follows the same rule:
//!
//! * **Consent (grant/lease mint):** the envelopes are emitted *before*
//!   the grant and lease are committed to the governor's stores. If
//!   emission fails, nothing is minted — the job stays `ConsentPending`
//!   and `approve` returns `ConsentError::LedgerUnavailable`. A job the
//!   ledger cannot record is a job that does not get authority.
//! * **Verified result:** the envelope is emitted *before* the job is
//!   marked `VerifiedResult` or the receipt returned. If emission fails,
//!   the job is quarantined for operator review and dispatch returns
//!   `DispatchError::LedgerUnavailable` — an executed-but-unrecorded
//!   result is never presented as a verified result.
//! * **Refusals:** a refusal is already the fail-closed direction, so a
//!   failed refusal-emission never un-refuses anything; the refusal
//!   stands and the failure is counted (see below), not hidden.
//! * **No silent drops, anywhere:** every emission failure increments
//!   `Governor::ledger_failure_count` and retains the error string in
//!   `Governor::last_ledger_error`. There is no retry-and-hope queue:
//!   the ledger is a local append, and an honest counted failure plus a
//!   blocked operation is the behaviour the ledger's own all-or-nothing
//!   append prescribes.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::governor::{ReceiptRecord, Verdict};
use crate::types::{Ceilings, RefusalCode};

/// Actor identity sealed into every envelope this crate emits.
pub const GOVERNOR_ACTOR: &str = "circle-compute-governor";

/// Default location of the Proof Ledger's `pl` binary (the ledger's own
/// code hardcodes the same `/home/hatch` prefix for its key paths).
pub const DEFAULT_PL_BIN: &str = "/home/hatch/workspace/proof-ledger/pl";

/// One governor decision, as a receipt event. These are the only things
/// the governor ever sends to a sink; the sink cannot send anything back
/// that a decision could consult.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReceiptEvent {
    /// A capability grant was consented (design §2.4 step 1).
    ConsentGranted {
        job_id: String,
        grant_id: String,
        lease_id: String,
        requester_user: String,
        requester_device: String,
        class: String,
        ceilings: Ceilings,
        expires_at: u64,
        consent_mode: String,
    },
    /// An execution lease was issued (design §2.4 step 2). Emitted as its
    /// own envelope: the grant/lease pair is two ledger facts, not one.
    LeaseIssued {
        job_id: String,
        lease_id: String,
        grant_id: String,
        backend: String,
        ceilings: Ceilings,
        expires_at: u64,
    },
    /// A request was refused at consent time (or declined by the
    /// operator), with the typed §4.3 code.
    ConsentRefused { job_id: String, code: RefusalCode },
    /// A dispatch was refused at dispatch time after a terminal state
    /// transition (denied / expired / integrity failure), typed code.
    DispatchRefused { job_id: String, code: RefusalCode },
    /// Execution ran but produced no verified result (backend failure or
    /// output-integrity mismatch). A terminal observation, not a result.
    ExecutionFailed {
        job_id: String,
        lease_id: String,
        reason: String,
    },
    /// A result was verified (output hashes recomputed, design §2.5
    /// step 5). Carries the full phase-1 receipt record.
    VerifiedResult(ReceiptRecord),
}

impl ReceiptEvent {
    /// Short event name recorded in the payload (`event` field).
    pub fn event_kind(&self) -> &'static str {
        match self {
            ReceiptEvent::ConsentGranted { .. } => "consent_granted",
            ReceiptEvent::LeaseIssued { .. } => "lease_issued",
            ReceiptEvent::ConsentRefused { .. } => "consent_refused",
            ReceiptEvent::DispatchRefused { .. } => "dispatch_refused",
            ReceiptEvent::ExecutionFailed { .. } => "execution_failed",
            ReceiptEvent::VerifiedResult(_) => "verified_result",
        }
    }

    pub fn job_id(&self) -> &str {
        match self {
            ReceiptEvent::ConsentGranted { job_id, .. }
            | ReceiptEvent::LeaseIssued { job_id, .. }
            | ReceiptEvent::ConsentRefused { job_id, .. }
            | ReceiptEvent::DispatchRefused { job_id, .. }
            | ReceiptEvent::ExecutionFailed { job_id, .. } => job_id,
            ReceiptEvent::VerifiedResult(r) => &r.job_id,
        }
    }

    /// The envelope `claim_id`: one claim per job, so a job's whole
    /// receipt history is addressable as `circle-compute:<job_id>`.
    pub fn claim_id(&self) -> String {
        format!("circle-compute:{}", self.job_id())
    }

    /// Envelope `status` per RECEIPT-ENVELOPE.md's vocabulary: the
    /// differentia is an observable condition of the receipt itself,
    /// never the guest's success. `claimed` = chain opened, no terminal
    /// observation yet (grant, lease). `established` = a terminal
    /// observation is present (a verified result, a refusal, a failure)
    /// — a refused or failed job is still an *established* receipt,
    /// because what was established is the observation.
    pub fn status(&self) -> &'static str {
        match self {
            ReceiptEvent::ConsentGranted { .. } | ReceiptEvent::LeaseIssued { .. } => "claimed",
            _ => "established",
        }
    }

    /// The bespoke payload, serialized as JSON. `pl` parses this and
    /// canonicalizes it before hashing/signing — this writer only has
    /// to produce valid JSON with correct escaping, never canonical
    /// bytes. Integers only: the canonical contract rejects floats.
    pub fn payload_json(&self) -> String {
        let ceilings = |c: &Ceilings| {
            format!(
                "{{\"max_vram_mib\":{},\"max_wall_sec\":{}}}",
                c.max_vram_mib, c.max_wall_sec
            )
        };
        let str_array = |xs: &[String]| {
            let parts: Vec<String> = xs.iter().map(|s| json_str(s)).collect();
            format!("[{}]", parts.join(","))
        };
        match self {
            ReceiptEvent::ConsentGranted {
                job_id,
                grant_id,
                lease_id,
                requester_user,
                requester_device,
                class,
                ceilings: c,
                expires_at,
                consent_mode,
            } => format!(
                "{{\"ceilings\":{},\"class\":{},\"consent_mode\":{},\"event\":\"consent_granted\",\"expires_at\":{},\"grant_id\":{},\"job_id\":{},\"lease_id\":{},\"requester_device\":{},\"requester_user\":{}}}",
                ceilings(c),
                json_str(class),
                json_str(consent_mode),
                expires_at,
                json_str(grant_id),
                json_str(job_id),
                json_str(lease_id),
                json_str(requester_device),
                json_str(requester_user),
            ),
            ReceiptEvent::LeaseIssued {
                job_id,
                lease_id,
                grant_id,
                backend,
                ceilings: c,
                expires_at,
            } => format!(
                "{{\"backend\":{},\"ceilings\":{},\"event\":\"lease_issued\",\"expires_at\":{},\"grant_id\":{},\"job_id\":{},\"lease_id\":{}}}",
                json_str(backend),
                ceilings(c),
                expires_at,
                json_str(grant_id),
                json_str(job_id),
                json_str(lease_id),
            ),
            ReceiptEvent::ConsentRefused { job_id, code } => format!(
                "{{\"event\":\"consent_refused\",\"job_id\":{},\"refusal\":{}}}",
                json_str(job_id),
                json_str(code.as_str()),
            ),
            ReceiptEvent::DispatchRefused { job_id, code } => format!(
                "{{\"event\":\"dispatch_refused\",\"job_id\":{},\"refusal\":{}}}",
                json_str(job_id),
                json_str(code.as_str()),
            ),
            ReceiptEvent::ExecutionFailed {
                job_id,
                lease_id,
                reason,
            } => format!(
                "{{\"event\":\"execution_failed\",\"job_id\":{},\"lease_id\":{},\"reason\":{}}}",
                json_str(job_id),
                json_str(lease_id),
                json_str(reason),
            ),
            ReceiptEvent::VerifiedResult(r) => format!(
                "{{\"backend_id\":{},\"event\":\"verified_result\",\"grant_ref\":{},\"input_sha256s\":{},\"job_id\":{},\"lease_id\":{},\"output_sha256s\":{},\"spec_sha256\":{},\"verdict\":{},\"vram_peak_mib\":{},\"wall_sec\":{}}}",
                json_str(&r.backend_id),
                json_str(&r.grant_ref),
                str_array(&r.input_sha256s),
                json_str(&r.job_id),
                json_str(&r.lease_id),
                str_array(&r.output_sha256s),
                json_str(&r.spec_sha256),
                json_str(match r.verdict {
                    Verdict::Pass => "pass",
                    Verdict::Fail => "fail",
                }),
                r.vram_peak_mib,
                r.wall_sec,
            ),
        }
    }
}

/// JSON string literal with the escapes JSON requires. (The full
/// canonical form is `pl`'s job, not this writer's.)
fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The receipt boundary. Implementations receive governor decisions as
/// outputs and return the receipt id of the recorded envelope (its
/// `seal` for the Proof Ledger sink). There is deliberately no read
/// method: nothing flows back into a decision.
pub trait ReceiptSink {
    fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String>;
}

/// In-memory sink for tests and embedding tools: records every event in
/// order and hands back sequential synthetic receipt ids.
#[derive(Clone, Debug, Default)]
pub struct RecordingSink {
    pub events: Vec<ReceiptEvent>,
    seq: u64,
}

impl RecordingSink {
    pub fn new() -> Self {
        RecordingSink {
            events: Vec::new(),
            seq: 0,
        }
    }
}

impl ReceiptSink for RecordingSink {
    fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String> {
        self.seq += 1;
        self.events.push(event.clone());
        Ok(format!("recorded-{:04}", self.seq))
    }
}

/// The production sink: a chain of `lucidota-receipt/1` envelopes in a
/// local file, minted and verified exclusively through the Proof
/// Ledger's own `pl` binary.
pub struct ProofLedgerSink {
    path: PathBuf,
    pl_bin: PathBuf,
    /// `Some(path)` = pass `PL_SIG_KEY=<path>` to `pl` (hermetic tests,
    /// mirroring `pl::envelope::wrap_with`'s key injection); `None` =
    /// `pl` reads its default authority key file.
    key_file: Option<PathBuf>,
    prev_seal: String,
}

impl ProofLedgerSink {
    /// Open (or start) a receipt chain using the default `pl` binary
    /// and the estate authority key file (`pl`'s own default). An
    /// existing chain is verified end-to-end by `pl` before anything
    /// is appended to it — a chain that does not verify is refused,
    /// never extended (fail closed at open).
    pub fn open(path: impl AsRef<Path>) -> Result<Self, String> {
        Self::open_inner(path.as_ref().to_path_buf(), PathBuf::from(DEFAULT_PL_BIN), None)
    }

    /// Fully explicit open: caller-chosen `pl` binary and authority key
    /// file (hermetic tests use the PUBLIC test key `0x5a * 32`, the
    /// same key the Proof Ledger's envelope fixtures are sealed with).
    pub fn open_with_key_file(
        path: impl AsRef<Path>,
        pl_bin: impl AsRef<Path>,
        key_file: impl AsRef<Path>,
    ) -> Result<Self, String> {
        Self::open_inner(
            path.as_ref().to_path_buf(),
            pl_bin.as_ref().to_path_buf(),
            Some(key_file.as_ref().to_path_buf()),
        )
    }

    fn open_inner(
        path: PathBuf,
        pl_bin: PathBuf,
        key_file: Option<PathBuf>,
    ) -> Result<Self, String> {
        let prev_seal = match last_line(&path)? {
            None => "GENESIS".to_string(),
            Some(line) => {
                // Verify before extending: the ledger's own verifier.
                run_pl_verify(&pl_bin, key_file.as_deref(), &path)?;
                extract_str_field(&line, "seal")
                    .ok_or_else(|| "existing receipt chain: last envelope has no seal".to_string())?
            }
        };
        Ok(ProofLedgerSink {
            path,
            pl_bin,
            key_file,
            prev_seal,
        })
    }

    /// The seal the next envelope will link to (`GENESIS` when empty).
    pub fn prev_seal(&self) -> &str {
        &self.prev_seal
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl ReceiptSink for ProofLedgerSink {
    fn emit(&mut self, event: &ReceiptEvent) -> Result<String, String> {
        let mut cmd = Command::new(&self.pl_bin);
        cmd.args([
            "envelope",
            &format!("actor={}", GOVERNOR_ACTOR),
            &format!("claim_id={}", event.claim_id()),
            &format!("status={}", event.status()),
            &format!("payload={}", event.payload_json()),
            &format!("prev={}", self.prev_seal),
        ]);
        // `pl envelope op=wrap` grammar: the op is a k=v pair too.
        cmd.arg("op=wrap");
        if let Some(kf) = &self.key_file {
            cmd.env("PL_SIG_KEY", kf);
        }
        let out = cmd
            .output()
            .map_err(|e| format!("receipt mint: cannot run pl binary: {e}"))?;
        if !out.status.success() {
            return Err(format!(
                "receipt mint: pl envelope op=wrap failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        let stdout = String::from_utf8(out.stdout)
            .map_err(|_| "receipt mint: pl output not UTF-8".to_string())?;
        let line = stdout.trim();
        let seal = extract_str_field(line, "seal")
            .ok_or_else(|| "receipt mint: pl output has no seal".to_string())?;
        guarded_append_line(&self.path, line)?;
        self.prev_seal = seal.clone();
        Ok(seal)
    }
}

/// Verify a receipt chain file with the ledger's own verifier
/// (`pl envelope op=verify`). Returns the envelope count on success.
pub fn verify_envelope_file(
    path: &Path,
    pl_bin: &Path,
    key_file: Option<&Path>,
) -> Result<usize, String> {
    run_pl_verify(pl_bin, key_file, path)?;
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    Ok(text.lines().filter(|l| !l.trim().is_empty()).count())
}

fn run_pl_verify(pl_bin: &Path, key_file: Option<&Path>, chain: &Path) -> Result<(), String> {
    let mut cmd = Command::new(pl_bin);
    cmd.args(["envelope", "op=verify", &format!("file={}", chain.display())]);
    if let Some(kf) = key_file {
        cmd.env("PL_SIG_KEY", kf);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("receipt verify: cannot run pl binary: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!(
            "receipt chain does not verify: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Append one line under an exclusive lock, mirroring the steps of the
/// ledger's F-6 writer guard (`pl::wsign::guarded_append`): newline
/// check (repair a torn tail with its own fsync'd newline), single
/// write of `line + \n`, fsync, read-back verify of the tail bytes.
/// A failed read-back does NOT roll the write back — file state is
/// unknown at that point; the error is surfaced, never retried blindly.
fn guarded_append_line(path: &Path, line: &str) -> Result<(), String> {
    if line.contains('\n') {
        return Err("guarded append: line contains a newline".to_string());
    }
    // Validate it parses as JSON before touching the file (guard step 0).
    parse_json_object(line).map_err(|e| format!("guarded append: invalid JSON: {e}"))?;

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(path)
        .map_err(|e| format!("guarded append: open {}: {e}", path.display()))?;
    file.lock()
        .map_err(|e| format!("guarded append: lock: {e}"))?;
    let result = (|| -> Result<(), String> {
        let size = file
            .seek(SeekFrom::End(0))
            .map_err(|e| format!("guarded append: seek: {e}"))?;
        if size > 0 {
            file.seek(SeekFrom::End(-1))
                .map_err(|e| format!("guarded append: seek: {e}"))?;
            let mut last = [0u8; 1];
            file.read_exact(&mut last)
                .map_err(|e| format!("guarded append: read tail: {e}"))?;
            if last[0] != b'\n' {
                file.seek(SeekFrom::End(0))
                    .map_err(|e| format!("guarded append: seek: {e}"))?;
                file.write_all(b"\n")
                    .map_err(|e| format!("guarded append: newline repair: {e}"))?;
                file.sync_all()
                    .map_err(|e| format!("guarded append: fsync: {e}"))?;
            }
        }
        let mut buf = line.as_bytes().to_vec();
        buf.push(b'\n');
        file.seek(SeekFrom::End(0))
            .map_err(|e| format!("guarded append: seek: {e}"))?;
        file.write_all(&buf)
            .map_err(|e| format!("guarded append: write: {e}"))?;
        file.sync_all()
            .map_err(|e| format!("guarded append: fsync: {e}"))?;
        // Read-back verify: tail bytes must equal the line written.
        let new_size = file
            .seek(SeekFrom::End(0))
            .map_err(|e| format!("guarded append: seek: {e}"))?;
        let line_len = buf.len() as u64;
        if new_size < line_len {
            return Err("guarded append: read-back verify failed: file too short".to_string());
        }
        file.seek(SeekFrom::Start(new_size - line_len))
            .map_err(|e| format!("guarded append: seek: {e}"))?;
        let mut back = vec![0u8; buf.len()];
        file.read_exact(&mut back)
            .map_err(|e| format!("guarded append: read-back: {e}"))?;
        if back != buf {
            return Err("guarded append: read-back verify failed: bytes mismatch".to_string());
        }
        Ok(())
    })();
    let _ = file.unlock();
    result
}

fn last_line(path: &Path) -> Result<Option<String>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    Ok(text
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .last()
        .map(|l| l.to_string()))
}

/// Extract a top-level string field from a JSON object line. Envelopes
/// are emitted by `pl` in canonical form (keys sorted), but this scans
/// properly (string-aware) rather than assuming field order.
pub fn extract_str_field(line: &str, field: &str) -> Option<String> {
    let v = parse_json_object(line).ok()?;
    match v.get(field) {
        Some(Json::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Read an envelope chain file into parsed objects (test/inspection
/// support — the fields tests assert on are read through this, never
/// through substring matching).
pub fn read_envelope_file(path: &Path) -> Result<Vec<Json>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("read {}: {e}", path.display())),
    };
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        out.push(
            parse_json_object(t)
                .map_err(|e| format!("{} line {}: {e}", path.display(), i + 1))?,
        );
    }
    Ok(out)
}

/// Minimal JSON value — chain *reading* support only. This crate does
/// no canonicalization and no cryptography: `pl` parses the payloads it
/// is handed, canonicalizes, hashes and signs. This parser exists so
/// the sink and tests can read envelope fields back.
#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// Integers are the only numbers the envelope contract permits;
    /// anything else parses as its raw literal and compares by string.
    Num(String),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, field: &str) -> Option<&Json> {
        match self {
            Json::Object(pairs) => pairs.iter().find(|(k, _)| k == field).map(|(_, v)| v),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(xs) => Some(xs),
            _ => None,
        }
    }
}

/// Parse a complete JSON object. Rejects trailing content.
pub fn parse_json_object(s: &str) -> Result<Json, String> {
    let mut p = JsonParser {
        bytes: s.as_bytes(),
        pos: 0,
    };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err("trailing content after JSON value".to_string());
    }
    match v {
        Json::Object(_) => Ok(v),
        _ => Err("top-level value is not an object".to_string()),
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\n' | b'\r') {
            self.pos += 1;
        }
    }

    fn peek(&self) -> Result<u8, String> {
        self.bytes
            .get(self.pos)
            .copied()
            .ok_or_else(|| "unexpected end of JSON".to_string())
    }

    fn parse_value(&mut self) -> Result<Json, String> {
        match self.peek()? {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => Ok(Json::Str(self.parse_string()?)),
            b't' => self.parse_lit("true", Json::Bool(true)),
            b'f' => self.parse_lit("false", Json::Bool(false)),
            b'n' => self.parse_lit("null", Json::Null),
            _ => self.parse_number(),
        }
    }

    fn parse_lit(&mut self, lit: &str, v: Json) -> Result<Json, String> {
        if self.bytes[self.pos..].starts_with(lit.as_bytes()) {
            self.pos += lit.len();
            Ok(v)
        } else {
            Err(format!("invalid literal at {}", self.pos))
        }
    }

    fn parse_number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
        {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(format!("invalid JSON value at {}", start));
        }
        Ok(Json::Num(
            String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned(),
        ))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.peek()? != b'"' {
            return Err(format!("expected string at {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let b = self.peek()?;
            self.pos += 1;
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let e = self.peek()?;
                    self.pos += 1;
                    match e {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'u' => {
                            if self.pos + 4 > self.bytes.len() {
                                return Err("truncated \\u escape".to_string());
                            }
                            let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                                .map_err(|_| "bad \\u escape".to_string())?;
                            let cp = u32::from_str_radix(hex, 16)
                                .map_err(|_| "bad \\u escape".to_string())?;
                            self.pos += 4;
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        }
                        _ => return Err("bad escape".to_string()),
                    }
                }
                _ => {
                    // Re-decode the full UTF-8 char starting at b.
                    let start = self.pos - 1;
                    let len = utf8_len(b);
                    if len == 1 {
                        out.push(b as char);
                    } else {
                        if start + len > self.bytes.len() {
                            return Err("truncated UTF-8 in string".to_string());
                        }
                        let s = std::str::from_utf8(&self.bytes[start..start + len])
                            .map_err(|_| "invalid UTF-8 in string".to_string())?;
                        out.push_str(s);
                        self.pos = start + len;
                    }
                }
            }
        }
    }

    fn parse_array(&mut self) -> Result<Json, String> {
        self.pos += 1; // [
        let mut xs = Vec::new();
        self.skip_ws();
        if self.peek()? == b']' {
            self.pos += 1;
            return Ok(Json::Array(xs));
        }
        loop {
            self.skip_ws();
            xs.push(self.parse_value()?);
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b']' => {
                    self.pos += 1;
                    return Ok(Json::Array(xs));
                }
                _ => return Err(format!("expected , or ] at {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<Json, String> {
        self.pos += 1; // {
        let mut pairs = Vec::new();
        self.skip_ws();
        if self.peek()? == b'}' {
            self.pos += 1;
            return Ok(Json::Object(pairs));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek()? != b':' {
                return Err(format!("expected : at {}", self.pos));
            }
            self.pos += 1;
            self.skip_ws();
            let val = self.parse_value()?;
            pairs.push((key, val));
            self.skip_ws();
            match self.peek()? {
                b',' => self.pos += 1,
                b'}' => {
                    self.pos += 1;
                    return Ok(Json::Object(pairs));
                }
                _ => return Err(format!("expected , or }} at {}", self.pos)),
            }
        }
    }
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else {
        4
    }
}
