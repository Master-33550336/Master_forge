//! Isolated verification results within one request. Keep immutable object
//! references only. A candidate never carries a decision for a later action.

use super::{contracts::Record, obligations::Class};
use mf_types::{
    ObjectId, ObjectType,
    records::{Answer, CheckResult, ProofReceipt},
};
use std::collections::{BTreeMap, BTreeSet};

mod binding;
mod reads;
pub use binding::{Binding, Inputs, ProofTarget};
use reads::read_binding;
#[cfg(test)]
mod reads_tests;
#[cfg(test)]
mod tests;

type Id = [u8; 32];

#[derive(Clone, Copy)]
pub struct Limits {
    pub bytes: usize,
    pub depth: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Lookup {
    Hit {
        answer: ObjectId,
        proof_identity: Option<Id>,
    },
    Miss(Vec<&'static str>),
    HitButGateReject(&'static str),
}

pub struct Candidate {
    pub id: ObjectId,
    pub answer: Answer,
    pub proof: Option<ProofReceipt>,
}

#[derive(PartialEq, Eq)]
struct Entry {
    binding: Binding,
    answer: ObjectId,
    proof: Option<ObjectId>,
}

#[derive(Default)]
pub struct Cache {
    index: BTreeMap<ObjectId, Vec<ObjectId>>,
    entries: BTreeMap<ObjectId, Entry>,
}

impl Cache {
    /// The caller supplies the immutable IDs from the trusted producer.
    /// Indexing records an observation only, including unsuccessful attempts.
    pub fn insert(
        &mut self,
        binding: &Binding,
        expected: ObjectId,
        answer: &Answer,
        proof: Option<(ObjectId, &ProofReceipt)>,
        limits: Limits,
    ) -> Result<(), &'static str> {
        let bytes = answer
            .encode(limits.bytes, limits.depth)
            .map_err(|_| "Check the answer encoding and its budget.")?;
        if ObjectType::BLOB.id_of(&bytes) != expected {
            return Err("The answer changed. Reopen the original result.");
        }
        if let Some((id, receipt)) = proof {
            let data = receipt
                .encode(limits.bytes - bytes.len(), limits.depth)
                .map_err(|_| "Check the proof receipt and its budget.")?;
            if ObjectType::BLOB.id_of(&data) != id {
                return Err("The proof changed. Reopen the original receipt.");
            }
        }
        binding.check(answer, proof.map(|(_, r)| r))?;
        let entry = Entry {
            binding: binding.clone(),
            answer: expected,
            proof: proof.map(|(id, _)| id),
        };
        if let Some(existing) = self.entries.get(&expected) {
            if existing != &entry {
                return Err("The same answer has conflicting provenance. Review both records.");
            }
        } else {
            self.entries.insert(expected, entry);
            self.index
                .entry(binding.obligation)
                .or_default()
                .push(expected);
        }
        Ok(())
    }

    /// JOIN: reopen from one authorized snapshot. The gate checks current
    /// applicability, authority, conflicts, trust and full supporting objects.
    /// Use the same consumer for fresh and cached results. Returning an ID
    /// selects existing evidence only and never confers execution authority.
    pub fn lookup<'a>(
        &self,
        current: &Binding,
        limits: Limits,
        mut reopen: impl FnMut(ObjectId) -> Option<&'a [u8]>,
        gate: impl FnOnce(&[Candidate]) -> Result<ObjectId, &'static str>,
    ) -> Lookup {
        let Some(entries) = self.index.get(&current.obligation) else {
            return Lookup::Miss(vec!["obligation"]);
        };
        // First establish an exact match without reading or judging stale data.
        let mut changed = BTreeSet::new();
        let mut exact = false;
        for key in entries {
            let Some(entry) = self.entries.get(key) else {
                return Lookup::Miss(vec!["answer"]);
            };
            if &entry.binding == current {
                exact = true;
                break;
            }
            changed.extend(current.differences(&entry.binding));
        }
        if !exact {
            return Lookup::Miss(changed.into_iter().collect());
        }
        let mut candidates = Vec::new();
        let mut remaining = limits.bytes;
        for key in entries {
            let Some(entry) = self.entries.get(key) else {
                return Lookup::Miss(vec!["answer"]);
            };
            if !current.same_claim(&entry.binding) {
                continue;
            }
            let mut read = |id| {
                let bytes = reopen(id)?;
                remaining = remaining.checked_sub(bytes.len())?;
                (ObjectType::BLOB.id_of(bytes) == id).then_some(bytes)
            };
            let Some(answer) =
                read(entry.answer).and_then(|b| Answer::decode(b, b.len(), limits.depth).ok())
            else {
                return Lookup::Miss(vec!["answer"]);
            };
            let proof = if let Some(id) = entry.proof {
                let Some(proof) =
                    read(id).and_then(|b| ProofReceipt::decode(b, b.len(), limits.depth).ok())
                else {
                    return Lookup::Miss(vec!["proof"]);
                };
                Some(proof)
            } else {
                None
            };
            if entry.binding.check(&answer, proof.as_ref()).is_err() {
                return Lookup::Miss(vec!["provenance"]);
            }
            candidates.push(Candidate {
                id: entry.answer,
                answer,
                proof,
            });
        }
        if current.proof.is_some() {
            // JOIN: fresh and cached proofs need the same supervised judge.
            return Lookup::HitButGateReject(
                "The isolated judge is unavailable. Keep the proof open.",
            );
        }
        if current.class == Class::Numerical {
            if let Err(reason) = gate(&candidates) {
                return Lookup::HitButGateReject(reason);
            }
            return Lookup::HitButGateReject(
                "Send the full ordered evidence to the numerical checker.",
            );
        }
        let positive = candidates.iter().any(|c| {
            matches!(
                c.answer.result,
                CheckResult::Proven
                    | CheckResult::ConditionallyProven
                    | CheckResult::EmpiricallyValidated
            )
        });
        if positive
            && candidates
                .iter()
                .any(|c| c.answer.result == CheckResult::Disproven)
        {
            return Lookup::HitButGateReject("Conflicting evidence. Request independent review.");
        }
        // Other producers can block a disputed claim but cannot answer this request.
        candidates.retain(|c| &self.entries[&c.id].binding == current);
        let id = match gate(&candidates) {
            Ok(id) => id,
            Err(reason) => return Lookup::HitButGateReject(reason),
        };
        let Some(selected) = candidates.iter().find(|c| c.id == id) else {
            return Lookup::HitButGateReject("Select evidence from this exact request.");
        };
        if matches!(
            selected.answer.result,
            CheckResult::Inconclusive(_) | CheckResult::Unverified
        ) {
            return Lookup::HitButGateReject("The question is open. Check the current budget.");
        }
        Lookup::Hit {
            answer: id,
            proof_identity: selected.proof.as_ref().map(|p| p.evidence.proof_identity),
        }
    }
}
