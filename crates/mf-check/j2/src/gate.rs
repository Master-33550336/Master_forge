//! The fold of J1 with one more kind of output, `boolean`.
//!
//! Only `bool@1` can pass a `boolean` output, and it counts for no other kind.
//! Selection, conflicts, precedence and reasons are those of J1. The kind comes
//! from the declared outputs of the design, never from a policy.
//!
//! Requests of one group compare the same commitments in the same delivery.
//! That comparison is done once. The order of members, the errors that all
//! share and the disputed evidence of each output are the same as before.
use crate::{C, S};
pub use forge_decision::gate::{
    Binding, CR, DEPS, Decision, Key, Receipt, Request, Snapshot, Vote, label,
};
use std::collections::{BTreeMap, BTreeSet};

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
    r.current != Some(false) && r.o == q.o && r.key == q.key
}
/// What every request of one key, group and root would find alike in the same
/// delivery: the coverage of its members and the bindings of their receipts.
/// The disputed evidence of one output is not shared and never stored here.
struct Shared<'a> {
    of: &'a Request,
    root: &'a str,
    fault: Option<&'static str>,
}
impl<'a> Shared<'a> {
    fn new(of: &'a Request, root: &'a str, qs: &[Request], rs: &[&Receipt]) -> Self {
        let fault = Self::fault(of, root, qs, rs).err();
        Self { of, root, fault }
    }
    fn fault(
        of: &Request,
        root: &str,
        qs: &[Request],
        rs: &[&Receipt],
    ) -> Result<(), &'static str> {
        let mut asked = BTreeMap::<&str, Vec<&Request>>::new();
        for t in qs.iter().filter(|t| t.key == of.key) {
            asked.entry(&t.o).or_default().push(t);
        }
        // The first defect in member order decides, as it did for each
        // request alone.
        for o in &of.group {
            for other in asked.get(o.as_str()).ok_or(MISS)? {
                let b = other.committed.as_ref().filter(|b| valid(b)).ok_or(MISS)?;
                if of.group != other.group || b.0 != *root {
                    return Err(TORN);
                }
            }
        }
        let members: BTreeSet<_> = of.group.iter().collect();
        for r in rs {
            if r.current == Some(false) || !members.contains(&r.o) || r.key != of.key {
                continue;
            }
            let b = r.binding.as_ref().filter(|b| valid(b)).ok_or(MISS)?;
            if b.0 != *root {
                return Err(TORN);
            }
        }
        Ok(())
    }
}
fn continuous<'a>(
    q: &'a Request,
    qs: &[Request],
    rs: &[&Receipt],
    same: &[&Receipt],
    known: &mut Vec<Shared<'a>>,
) -> Result<bool, &'static str> {
    let (root, slots) = q.committed.as_ref().filter(|b| valid(b)).ok_or(MISS)?;
    if !q.group.contains(&q.o) {
        return Err(MISS);
    }
    let found = known
        .iter()
        .position(|s| s.root == root && s.of.group == q.group && s.of.key == q.key);
    let at = found.unwrap_or_else(|| {
        known.push(Shared::new(q, root, qs, rs));
        known.len() - 1
    });
    if let Some(why) = known[at].fault {
        return Err(why);
    }
    let Some(i) = CR.iter().position(|&p| p == q.check) else {
        return Ok(false);
    };
    Ok((same.iter().filter_map(|r| r.binding.as_ref()))
        .any(|b| DEPS[i].iter().any(|&j| slots[j] != b.1[j])))
}
fn decide<'a, 'q>(
    q: &'q Request,
    qs: &[Request],
    rs: &[&'a Receipt],
    known: Option<&mut Vec<Shared<'q>>>,
) -> Decision<'a> {
    let same: Vec<_> = rs.iter().copied().filter(|r| selected(r, q)).collect();
    let mut disputed = BTreeSet::new();
    let mut slot = false;
    if let Some(known) = known {
        slot = match continuous(q, qs, rs, &same, known) {
            Ok(v) => v,
            Err(why) => return bare(why),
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
    // For this delivery only. Nothing is kept for another one.
    let mut known = vec![];
    let results: Vec<_> = qs
        .iter()
        .map(|q| {
            let continuous = outputs.iter().any(|(o, k)| o == &q.o && k == "continuous");
            decide(q, qs, rs, continuous.then_some(&mut known))
        })
        .collect();
    (fold(results.iter().map(|d| d.vote.0)), results)
}
