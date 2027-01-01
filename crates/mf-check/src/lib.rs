#![forbid(unsafe_code)]
//! Exact numerical comparisons for declared policies.
//!
//! Freeze a [`Policy`] before capture. Supply the full ordered reference and
//! candidate group to [`check`]. Store [`Group::required`] independently, then
//! [`consume`] the receipts that actually arrived. Preserve local reasons even
//! when the fold cannot decide. The caller owns admission and use decisions.
//!
//! Native words use little-endian logical order. Discrete declarations,
//! references, candidates and records are separate canonical §54.5 documents.
//! No caller can select a registry or provide a precomputed decision.
//! Calibration thresholds and checked hypotheses must come from the trusted
//! record named by the policy. Bind them and each replay to the current run.
//!
//! # Judge revisions
//!
//! One revision decides a whole group. [`Policy::revision`] gives the lowest
//! one that has every check. Put its [`Revision::evaluator`] text into
//! [`Run::evaluator`] before the run. It names the revision and the digest of
//! its build. There is no default, and another build is refused. Another
//! revision starts another selection, so its receipts never mix with these.
//!
//! # Release rule for any faster evaluator (§58.2)
//!
//! For **each native target**, compare the entire implementation with the
//! unchanged locked baseline. Require zero differences on the ordinary grids
//! (54,577,664 inputs and 59,418,112 receipts), the repeated grid (436,860
//! ordered pairs), all 33 additional suites, and boundary and fallback cases.
//! Include subnormals, checked arithmetic limits, malformed inputs and every
//! fallback. Preserve native words, canonical bytes, registry, evidence
//! identities, members, reasons, witnesses and folds. Keep the exact fallback
//! whenever a precondition fails. Missing original inputs block that replay.
//!
//! Compare like release builds with line tables, inputs, hardware, dispatch,
//! cache state and accounting for the entire call. A subset replay,
//! kernel timings or translated SSE2 results cannot qualify native x86.
//! Keep the original library dispatch until the target passes its own gate.

mod engine;
pub use engine::*;
