//! One answer from the answers of all parts. For independent rows the
//! earliest failing (stage, row), the equality of all rows and the existence
//! of an infeasible row determine the whole branch. Votes are never folded.
use crate::{Local, S};

/// Nothing after this stage depends on the rows of the candidate layout.
pub const LAYOUT: u8 = 6;
/// A changed row is decided, or every row is equal.
const DECIDED: u8 = 12;

/// Order in which the whole judge would meet this answer.
pub fn stage(sampled: bool, a: &Local) -> u8 {
    match a.branch {
        "d" => 0,
        // The shared probabilities come before the reference. What belongs to
        // one sampled check alone comes after it.
        "q" if sampled && a.reason != "InvalidPolicy(ref_probs)" => 4,
        "q" => 1,
        "r0" => 2,
        "T1" | "A1" | "s1" => 3,
        "c1" | "u0" => 5,
        "n" => LAYOUT,
        "e0" => 7,
        "T2" | "A2" | "s2" => 9,
        "s3" => 10,
        b if b.starts_with('w') => 11,
        _ => DECIDED,
    }
}

/// The answer of the whole output and the part that decides it.
pub fn join(sampled: bool, parts: &[Local]) -> (Local, usize) {
    let first = parts
        .iter()
        .map(|a| stage(sampled, a))
        .min()
        .expect("an output has at least one part");
    let at = if first < DECIDED {
        // Every part before this one got further in its own rows.
        parts.iter().position(|a| stage(sampled, a) == first)
    } else {
        let equal = |a: &Local| matches!(a.branch, "T3" | "A3");
        parts
            .iter()
            .position(|a| a.status == "Fail")
            .or_else(|| parts.iter().position(|a| !equal(a)))
    }
    .unwrap_or(0);
    (parts[at].clone(), at)
}

/// The counts of the whole output disagree with its own tokens.
pub fn inconsistent() -> Local {
    Local {
        status: "Inconclusive",
        reason: "CountsInconsistent".into(),
        scope: "none",
        branch: "w1",
    }
}

pub fn is_screen(check: &str) -> bool {
    check == S
}
