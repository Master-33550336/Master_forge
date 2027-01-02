#![forbid(unsafe_code)]
//! Proof worker.

use mf_types::records::{GateRejection, ProofLayer};
use std::{fmt, io, time::Instant};

#[cfg(test)]
mod tests;

#[derive(Debug, PartialEq)]
pub enum LibraryError {
    ProofSearchFailed,
    Budget(ProofLayer),
    Unavailable(ProofLayer),
    Rejected(GateRejection),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ProofSearchFailed => {
                f.write_str("The build failed. Review the Lean diagnostics.")
            }
            Self::Budget(layer) => write!(f, "{layer:?} ran out of time. Review the budget."),
            Self::Unavailable(layer) => write!(
                f,
                "{layer:?} did not finish. Check the toolchain and placement."
            ),
            Self::Rejected(reason) => f.write_str(&reason.reason),
        }
    }
}

/// Check only the trusted library. Success supplies no evidence for a submission.
/// JOIN: the supervisor runs pinned Lake in the same reserved offline workspace
/// for all three commands. It enforces the deadline, returns the process exit
/// code, and reports a stopped process without an exit code as None.
pub fn check_library(
    deadline: Instant,
    mut lake: impl FnMut(&[&str], Instant) -> io::Result<Option<i32>>,
) -> Result<(), LibraryError> {
    use ProofLayer::{Axioms, Build, Replay};
    for (layer, args) in [
        (Build, &["build", "ArchCalc"][..]),
        (Axioms, &["env", "lean", "ProofAudit.lean"]),
        (Replay, &["env", "leanchecker", "ArchCalc"]),
    ] {
        if Instant::now() >= deadline {
            return Err(LibraryError::Budget(layer));
        }
        let result = lake(args, deadline);
        if Instant::now() >= deadline
            || matches!(&result, Err(e) if e.kind() == io::ErrorKind::TimedOut)
        {
            return Err(LibraryError::Budget(layer));
        }
        match result {
            Ok(Some(0)) => {}
            Err(_) | Ok(None) => return Err(LibraryError::Unavailable(layer)),
            Ok(Some(_)) if layer == Build => return Err(LibraryError::ProofSearchFailed),
            Ok(Some(_)) => {
                return Err(LibraryError::Rejected(GateRejection {
                    reason: if layer == Axioms {
                        "The axiom check failed. Review the named theorems and their dependencies."
                    } else {
                        "Kernel replay failed. Review the Lean checker report."
                    }
                    .into(),
                    layer,
                }));
            }
        }
    }
    Ok(())
}
