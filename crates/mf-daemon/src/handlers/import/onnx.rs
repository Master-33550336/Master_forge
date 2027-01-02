//! Keep the canonical request and result at the controller. The existing
//! supervisor carries only staged objects and calls, never contract frames.
use super::{ImportError, run_import};
use mf_platform::supervisor::{JobManifest, PlacementRequest, UsageReport};
use mf_types::{
    ObjectId, ObjectType,
    records::{
        Capabilities, CapturedImport, Differentiable, False, ImportDepth, ImportHole, ImportInput,
        ImportOrigin, ImportOutcome, ImportReason, ImportRequest, ImportResult,
    },
};
use mf_wire::{
    Codec, JOBS, MAX_BYTES, MAX_DEPTH, Message,
    record::{Assignment, Call, CallKind, Certainty},
};
use std::{collections::BTreeMap, io};

pub struct Extraction {
    pub result: ImportResult,
    pub graph: Vec<u8>,
    pub evidence: Vec<u8>,
}

pub(super) fn bound(request: &ImportRequest, a: &Assignment, calls: &[Call]) -> bool {
    let ImportInput::Onnx(bytes) = &request.source else {
        return false;
    };
    let [load, run] = calls else { return false };
    let id = ObjectType::BLOB.id_of(bytes);
    let setting = |key| {
        a.settings
            .iter()
            .find(|s| s.name() == key)
            .map(|s| s.value())
    };
    if load.kind() != CallKind::Load
        || load.artifact() != id.as_bytes()
        || run.kind() != CallKind::Run
        || run.repeats() != 1
        || setting("MF_QUERY") != Some(id.to_hex().as_str())
        || setting("MF_TOOLS") != Some(ObjectId::from_bytes(request.toolchain).to_hex().as_str())
        || !a
            .inputs
            .iter()
            .any(|v| v.object() == id.as_bytes() && v.length() == bytes.len() as u64)
    {
        return false;
    }
    match (setting("MF_LOCATION"), setting("MF_EXTERNAL")) {
        (None, None) => a.inputs.len() == 1,
        (Some(name), Some(external)) if !name.is_empty() && a.inputs.len() == 2 => {
            a.inputs.iter().any(|v| {
                v.name() == name
                    && v.object() != id.as_bytes()
                    && <[u8; 32]>::try_from(v.object())
                        .is_ok_and(|b| ObjectId::from_bytes(b).to_hex() == external)
            })
        }
        _ => false,
    }
}

fn reason(kind: &str, detail: &str) -> ImportReason {
    ImportReason {
        kind: kind.into(),
        detail: detail.into(),
    }
}

pub(super) fn finish_onnx(
    request: &ImportRequest,
    actual_toolchain: [u8; 32],
    graph: &[u8],
    evidence: &[u8],
) -> ImportResult {
    let blob = |b: &[u8]| *ObjectType::BLOB.id_of(b).as_bytes();
    let outcome = if request.toolchain != actual_toolchain {
        ImportOutcome::Denied(Box::new(reason(
            "ToolchainMismatch",
            "Use the requested interpreter and package versions.",
        )))
    } else if let ImportInput::Onnx(bytes) = &request.source
        && !graph.is_empty()
        && !evidence.is_empty()
    {
        let source = blob(bytes);
        let report = blob(evidence);
        let hole = reason(
            "GraphOnly",
            "Check weights and map operations before requesting an AIR root.",
        );
        ImportOutcome::Captured(Box::new(CapturedImport {
            depth_achieved: ImportDepth::Graph(blob(graph)),
            origin: ImportOrigin::AuthorizedSource(source),
            coverage: report,
            provenance: report,
            capabilities: Capabilities {
                forward: false,
                differentiable: Differentiable::Denied(Box::new(reason(
                    "NoProbe",
                    "No gradient was measured. Request a separate probe.",
                ))),
                verified: False,
            },
            opaque_boundaries: vec![],
            holes: vec![ImportHole {
                site: source,
                reason: hole.clone(),
            }],
            guards: vec![],
            reasons: vec![hole],
            original_executable: false,
        }))
    } else {
        ImportOutcome::Unreadable(Box::new(reason(
            "InvalidGraph",
            "Supply a complete ONNX graph and its granted data.",
        )))
    };
    ImportResult {
        outcome,
        actual_toolchain,
    }
}

fn extraction(
    request: &ImportRequest,
    report: &UsageReport,
    calls: &[Call],
    attempt: u64,
) -> Option<Extraction> {
    if report.reason.is_some()
        || report.limit.is_some()
        || report.stop_sent
        || report.facts.tree.certainty() != Certainty::Confirmed
        || report.facts.mount.certainty() != Certainty::Confirmed
        || !report.output.matches_calls(attempt, calls)
    {
        return None;
    }
    // matches_calls checked the exact source, offsets, final IDs and lengths.
    let mut stream = report.output.raw();
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).ok()?;
    let mut blobs = BTreeMap::<String, Vec<u8>>::new();
    while let Some(frame) = codec.receive(&mut stream).ok()? {
        match frame.body {
            Message::Capture(c)
                if c.refusal.is_none() && c.outputs.is_empty() && c.state.is_empty() => {}
            Message::Chunk(c) => blobs
                .entry(c.name().to_owned())
                .or_default()
                .extend_from_slice(c.data()),
            Message::Final(f) if f.outputs.len() == blobs.len() => {}
            _ => return None,
        }
    }
    let actual = blobs.remove("toolchain")?.try_into().ok()?;
    let mut graph = vec![];
    let mut evidence = vec![];
    let result = if let Some(detail) = blobs.remove("denied") {
        if actual != request.toolchain {
            finish_onnx(request, actual, &[], &[])
        } else {
            ImportResult {
                actual_toolchain: actual,
                outcome: ImportOutcome::Denied(Box::new(reason(
                    "Environment",
                    std::str::from_utf8(&detail).ok()?,
                ))),
            }
        }
    } else if actual != request.toolchain {
        return None;
    } else if let Some(detail) = blobs.remove("unreadable") {
        ImportResult {
            actual_toolchain: actual,
            outcome: ImportOutcome::Unreadable(Box::new(reason(
                "InvalidGraph",
                std::str::from_utf8(&detail).ok()?,
            ))),
        }
    } else {
        graph = blobs.remove("graph")?;
        let unresolved = blobs.contains_key("unresolved");
        evidence = blobs.remove(if unresolved { "unresolved" } else { "evidence" })?;
        let mut result = finish_onnx(request, actual, &graph, &evidence);
        if unresolved && let ImportOutcome::Captured(capture) = &mut result.outcome {
            let gap = reason(
                "UnresolvedSchemas",
                "Only graph structure was checked for the nodes listed in coverage. Supply operator contracts.",
            );
            capture.holes.push(ImportHole {
                site: capture.coverage,
                reason: gap.clone(),
            });
            capture.reasons.push(gap);
        }
        result
    };
    blobs.is_empty().then_some(Extraction {
        result,
        graph,
        evidence,
    })
}

/// The trusted controller supplies the pinned worker and a fresh permit.
/// Return usage even for a failed or quarantined job. No result permits reuse.
pub fn run_onnx(
    request: &ImportRequest,
    placement: PlacementRequest,
    lease: u64,
    prepare: impl FnOnce() -> io::Result<JobManifest>,
) -> Result<(UsageReport, Option<Extraction>), ImportError> {
    let mut attempt = 0;
    let mut calls = vec![];
    let report = run_import(placement, lease, || {
        let job = prepare()?;
        if !bound(request, &job.assignment, &job.calls)
            || job.inputs.iter().any(|v| v.kind != ObjectType::BLOB)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Check the import source, granted objects, calls and toolchain.",
            ));
        }
        attempt = job.assignment.attempt();
        calls = job.calls.clone();
        Ok(job)
    })?;
    let capture = extraction(request, &report, &calls, attempt);
    Ok((report, capture))
}
