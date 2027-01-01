use super::*;
use forge_decision::wire::{self, LIMIT};

/// The judge that decides one whole group. Each revision is the one before it
/// plus one named addition. Choose it before the run and name it in the run,
/// for every output alike. Receipts of another revision never count.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Revision {
    /// The judge as built.
    J1,
    /// J1 with the Boolean check `bool@1`.
    J2,
}

impl Revision {
    const ALL: [Self; 2] = [Self::J1, Self::J2];

    /// Identity of this build, from the pinned files of its library and of
    /// every library below it. Equal answers never make two builds the same.
    pub fn digest(self) -> &'static str {
        match self {
            Self::J1 => "58164bd5c754eeaf8057a8884f49828206b07a05c824f1763ee2447e46630a05",
            Self::J2 => "e64437c75ca7d9be65aa74a4840e685c386d318be8344524c4911e8c86fb8d98",
        }
    }

    /// The text for [`Run::evaluator`] of a group that this build decides.
    pub fn evaluator(self) -> String {
        format!("{self:?}@{}", self.digest())
    }

    /// The revision that a run names together with the digest of its build.
    /// There is no default, and another build is never taken in its place.
    pub(super) fn named(evaluator: &str) -> Result<Self, Diagnostic> {
        if let Some(r) = Self::ALL.into_iter().find(|r| r.evaluator() == evaluator) {
            return Ok(r);
        }
        let known = |r: &Self| evaluator.split('@').next() == Some(&format!("{r:?}"));
        Err(if Self::ALL.iter().any(known) {
            refusal(
                19,
                "JudgeBuildDiffers. This run names another build of its judge than the one here. Compare the digests and start a new run with Revision::evaluator.",
            )
        } else {
            refusal(
                24,
                "JudgeNotNamed. This run does not name a judge revision of this checker. Put Revision::evaluator into the run before it starts.",
            )
        })
    }

    /// A group with a check that its judge does not have never starts.
    pub(super) fn admits(self, policy: &Policy) -> Result<(), Diagnostic> {
        if self < Self::J2 && policy.discrete().any(|d| d.check == BOOLEAN) {
            return Err(refusal(
                20,
                "This group has a Boolean check and its judge has none. Choose the judge with Policy::revision before the run.",
            ));
        }
        Ok(())
    }
}

/// One tensor that a discrete check will read: the output itself, reference
/// scores, allowances, margins and the like.
#[derive(Clone, Copy, Debug)]
pub struct Reads<'a> {
    pub output: &'a str,
    pub shape: &'a [usize],
}

impl Policy {
    fn discrete(&self) -> impl Iterator<Item = &Discrete> {
        self.outputs.iter().filter_map(|o| match o {
            Output::Discrete(d) => Some(d),
            Output::Continuous(_) => None,
        })
    }

    /// The lowest revision that has every check of this group. Call it before
    /// the run with every tensor that the discrete checks will read. The
    /// largest tensor of a check decides, not the size of its output.
    /// A continuous output of any size never asks for a higher revision.
    pub fn revision(&self, reads: &[Reads<'_>]) -> Result<Revision, Diagnostic> {
        if reads
            .iter()
            .any(|r| !self.discrete().any(|d| d.name == r.output))
        {
            return Err(refusal(
                21,
                "List tensors only for the discrete outputs of this policy.",
            ));
        }
        let mut lowest = Revision::J1;
        for d in self.discrete() {
            let listed = || reads.iter().filter(|r| r.output == d.name);
            if matches!(d.check.as_str(), "argmax" | "topk") && listed().next().is_none() {
                return Err(refusal(
                    22,
                    "List the reference scores and allowances of every argmax and topk output.",
                ));
            }
            if declared(d).is_some_and(|n| n > LIMIT) || listed().any(|r| elements(r.shape) > LIMIT)
            {
                return Err(refusal(
                    23,
                    "A discrete check reads a tensor above 1048576 elements. No judge of this checker offers that. Compare parts of whole rows instead and never report them as one uncut comparison.",
                ));
            }
            if d.check == BOOLEAN {
                lowest = Revision::J2;
            }
        }
        Ok(lowest)
    }
}

fn elements(shape: &[usize]) -> usize {
    if shape.contains(&0) {
        return 0;
    }
    shape.iter().fold(1, |n, &d| n.saturating_mul(d))
}

/// Elements of a readable declaration. The judge itself names every defect.
fn declared(d: &Discrete) -> Option<usize> {
    let V::Map(m) = wire::decode(&d.declaration).ok()? else {
        return None;
    };
    let V::List(dims) = m.get("shape")? else {
        return None;
    };
    // A size beyond the machine's range is above every limit.
    let dims: Option<Vec<usize>> = dims
        .iter()
        .map(|d| match d {
            V::Int(n) if *n >= 0.into() => Some(usize::try_from(n).unwrap_or(usize::MAX)),
            _ => None,
        })
        .collect();
    Some(elements(&dims?))
}
