//! The fold of J1 with one more kind of output, `boolean`.
//!
//! Only `bool@1` can pass a `boolean` output, and it counts for no other kind.
//! Selection, conflicts, precedence and reasons are those of J1. The kind comes
//! from the declared outputs of the design, never from a policy.
use crate::{C, S};
pub use forge_decision::gate::{
    Binding, CR, DEPS, Decision, Key, Receipt, Request, Snapshot, Vote, label,
};
use std::collections::BTreeSet;

const MISS: &str = "MissingRequiredEvidence";
const TORN: &str = "ConflictingReceipts";

fn bare<'a>(why: &str) -> Decision<'a> {
    Decision {
        vote: ("Unknown", why.into()),
        members: vec![],
    }
}
fn labels(rs: &[&Receipt]) -> String {
    let all: BTreeSet<_> = rs.iter().map(|r| label(&r.reason)).collect();
    let n = all.len();
    let mut parts: Vec<_> = all.into_iter().take(32).collect();
    if n > 32 {
        parts.push(format!("<+{} more>", n - 32))
    }
    parts.join(", ")
}
fn mapped(p: &str, s: &str) -> &'static str {
    match (p, s) {
        (S, "Pass") => "Unknown",
        (_, "Pass" | "Proven" | "EmpiricallyValidated") => "Pass",
        (_, "Fail" | "Disproven") => "Fail",
        _ => "Unknown",
    }
}
fn fold<'a>(states: impl Iterator<Item = &'a str>) -> &'static str {
    let mut out = "Pass";
    for s in states {
        if s == "Fail" {
            return "Fail";
        }
        if s != "Pass" {
            out = "Unknown"
        }
    }
    out
}
fn valid(b: &Binding) -> bool {
    b.1.len() == 4
        && std::iter::once(&b.0)
            .chain(&b.1)
            .all(|s| s.len() == 64 && s.as_bytes().iter().all(u8::is_ascii_hexdigit))
}
fn selected(r: &Receipt, q: &Request) -> bool {
    r.current != Some(false) && r.key == q.key && r.o == q.o
}
fn continuous<'a>(q: &Request, qs: &[Request], rs: &[&'a Receipt]) -> Result<bool, Decision<'a>> {
    let Some((root, slots)) = q.committed.as_ref().filter(|b| valid(b)) else {
        return Err(bare(MISS));
    };
    if !q.group.contains(&q.o) {
        return Err(bare(MISS));
    }
    for o in &q.group {
        let mut coverage = false;
        for other in qs.iter().filter(|t| t.o == *o && t.key == q.key) {
            coverage = true;
            let Some(b) = other.committed.as_ref().filter(|b| valid(b)) else {
                return Err(bare(MISS));
            };
            if q.group != other.group || b.0 != *root {
                return Err(bare(TORN));
            }
        }
        if !coverage {
            return Err(bare(MISS));
        }
    }
    let mut disputed = false;
    for r in rs
        .iter()
        .filter(|r| r.current != Some(false) && r.key == q.key && q.group.contains(&r.o))
    {
        let Some(b) = r.binding.as_ref().filter(|b| valid(b)) else {
            return Err(bare(MISS));
        };
        if b.0 != *root {
            return Err(bare(TORN));
        }
        if r.o == q.o
            && let Some(i) = CR.iter().position(|&p| p == q.check)
        {
            disputed |= DEPS[i].iter().any(|&j| slots[j] != b.1[j]);
        }
    }
    Ok(disputed)
}
fn decide<'a>(q: &Request, qs: &[Request], rs: &[&'a Receipt], cont: bool) -> Decision<'a> {
    let same: Vec<_> = rs.iter().copied().filter(|r| selected(r, q)).collect();
    let mut disputed = BTreeSet::new();
    let mut slot = false;
    if cont {
        slot = match continuous(q, qs, rs) {
            Ok(v) => v,
            Err(e) => return e,
        };
    } else {
        let mut root = None;
        let mut known = Vec::<(&str, &str)>::new();
        for r in &same {
            let Some((hash, own)) = &r.record else {
                return bare(MISS);
            };
            if root.replace(hash).is_some_and(|x| x != hash) {
                return bare(TORN);
            }
            for (check, h) in own {
                if known.iter().any(|&(p, v)| p == check && v != h) {
                    disputed.insert(check.as_str());
                }
                known.push((check, h));
            }
        }
        if disputed.contains(q.check.as_str()) {
            return bare(TORN);
        }
    }
    let mut disputed_failure = false;
    let mut hard = Vec::new();
    for &r in &same {
        if r.scope == "structural" && r.status == "Fail" {
            if disputed.contains(r.check.as_str()) {
                disputed_failure = true;
                continue;
            }
            hard.push(r);
        }
    }
    if let Some(first) = hard.first() {
        return Decision {
            vote: ("Fail", label(&first.reason)),
            members: hard,
        };
    }
    if slot || disputed_failure {
        return bare(TORN);
    }
    let matching: Vec<_> = same.into_iter().filter(|r| r.check == q.check).collect();
    if matching.is_empty() {
        return bare(MISS);
    }
    let full: Vec<_> = matching
        .iter()
        .copied()
        .filter(|r| q.scopes.contains(&r.scope))
        .collect();
    if full.is_empty() {
        let why = if q.check == S && matching.iter().any(|r| r.status == "Pass") {
            "NotRejected".into()
        } else {
            format!("ScopeInsufficient({})", labels(&matching))
        };
        return Decision {
            vote: ("Unknown", why),
            members: matching,
        };
    }
    let map = |r: &Receipt| mapped(&q.check, r.status.as_str().unwrap_or(""));
    let status = map(full[0]);
    let vote = if full.iter().all(|r| map(r) == status) {
        (status, labels(&full))
    } else {
        ("Unknown", TORN.into())
    };
    Decision {
        vote,
        members: full,
    }
}
pub fn consume<'a>(
    rs: &[&'a Receipt],
    qs: &[Request],
    outputs: &[(String, String)],
) -> (&'static str, Vec<Decision<'a>>) {
    let invalid = qs.is_empty()
        || qs
            .iter()
            .any(|q| outputs.iter().filter(|(o, _)| o == &q.o).count() != 1)
        || outputs.iter().any(|(o, k)| {
            !qs.iter().any(|q| {
                &q.o == o
                    && match k.as_str() {
                        "continuous" => CR.contains(&q.check.as_str()),
                        "boolean" => q.check == crate::boolean::CHECK,
                        "sampled" => q.check == C,
                        "discrete" => matches!(q.check.as_str(), "tokens" | "argmax" | "topk"),
                        _ => false,
                    }
            })
        });
    if invalid {
        return ("Unknown", vec![bare("no calibrated policy for scope")]);
    }
    let results: Vec<_> = qs
        .iter()
        .map(|q| {
            decide(
                q,
                qs,
                rs,
                outputs.iter().any(|(o, k)| o == &q.o && k == "continuous"),
            )
        })
        .collect();
    (fold(results.iter().map(|d| d.vote.0)), results)
}
