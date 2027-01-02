//! Search questions retain the original subject. No answer here is a proof.
use super::*;
use ReplayError as Error;
use std::{collections::BTreeSet, time::Instant};

#[derive(Debug, Clone, Copy)]
pub enum SiteKind {
    Edge,
    Config,
}
#[derive(Debug, Clone, Copy)]
pub enum RepairClass {
    Architecture,
    LearningDynamics,
}
/// The hard laws come first. Each site labels the next nonempty conjunction
/// in the suffix, in order. Only the generated index enters solver text.
#[derive(Debug)]
pub struct Site {
    pub block: usize,
    pub kind: SiteKind,
    pub cost: u64,
    pub repair: RepairClass,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    Width,
    LengthViolation,
    CostViolation,
    Input,
    Pair,
    NoOutput,
}
#[derive(Clone, Copy)]
pub(super) enum Goal<'a> {
    Width(&'a Scope, &'a [Site], usize),
    Length(&'a Pipeline),
    Cost(&'a CostBound),
    Contract(&'a Relation, Purpose),
}
pub struct Question<'a> {
    pub(super) goal: Goal<'a>,
    pub(super) selected: BTreeSet<usize>,
}
/// A solver's proposed sites still require checking before localization.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    Candidate(Purpose, Vec<i64>),
    Unsat(Purpose, Vec<usize>),
    Unknown,
}
#[derive(Debug, PartialEq, Eq)]
pub struct Core {
    pub sites: Vec<usize>,
    /// Inclusion minimal under the deletion checks, not minimum cost.
    pub minimal: bool,
}

pub(super) fn validate_scope(scope: &Scope) -> Result<(), Error> {
    scope.validate(&[]).map_err(Error::Invalid)?;
    for (i, length) in scope.lengths.iter().enumerate() {
        if matches!(length, Length::Fresh(_)) {
            return Err(Error::Produced(i));
        }
    }
    // AIR can use an open product for substitution in a conditioned law.
    // Check those products again with only the unconditional bounds. This
    // view is for validation alone. Search and replay keep every premise.
    fn products(laws: &[Constraint], bounds: &Scope) -> Result<(), Error> {
        for law in laws {
            if let Constraint::Conditioned {
                left,
                right,
                premises,
            } = law
            {
                for side in [left, right] {
                    if matches!(side, Dim::Product(..)) {
                        bounds
                            .check_shape(std::slice::from_ref(side))
                            .map_err(Error::Invalid)?;
                    }
                }
                products(premises, bounds)?;
            }
        }
        Ok(())
    }
    if scope
        .constraints
        .iter()
        .any(|c| matches!(c, Constraint::Conditioned { .. }))
    {
        let mut bounds = scope.clone();
        bounds
            .constraints
            .retain(|c| !matches!(c, Constraint::Conditioned { .. }));
        products(&scope.constraints, &bounds)?;
    }
    Ok(())
}

pub fn check_widths<'a>(scope: &'a Scope, sites: &'a [Site]) -> Result<Question<'a>, Error> {
    validate_scope(scope)?;
    let mut hard = scope.constraints.len();
    for site in sites {
        hard = hard
            .checked_sub(site.count)
            .filter(|_| site.count > 0)
            .ok_or(Error::Question(
                "Give every site a distinct nonempty group of constraints.",
            ))?;
    }
    Ok(Question {
        goal: Goal::Width(scope, sites, hard),
        selected: (0..sites.len()).collect(),
    })
}
pub fn check_lengths(p: &Pipeline) -> Result<Question<'_>, Error> {
    p.validate()?;
    Ok(Question::new(Goal::Length(p)))
}
pub fn check_cost_bound(c: &CostBound) -> Result<Question<'_>, Error> {
    c.validate()?;
    Ok(Question::new(Goal::Cost(c)))
}
pub fn vacuity(r: &Relation) -> Result<[Question<'_>; 3], Error> {
    r.validate()?;
    Ok([Purpose::Input, Purpose::Pair, Purpose::NoOutput]
        .map(|part| Question::new(Goal::Contract(r, part))))
}

impl<'a> Question<'a> {
    fn new(goal: Goal<'a>) -> Self {
        Self {
            goal,
            selected: BTreeSet::new(),
        }
    }
    pub fn purpose(&self) -> Purpose {
        match self.goal {
            Goal::Width(..) => Purpose::Width,
            Goal::Length(_) => Purpose::LengthViolation,
            Goal::Cost(_) => Purpose::CostViolation,
            Goal::Contract(_, part) => part,
        }
    }
    /// Count legal inputs, not the width of the containing interval.
    /// The validated progression is nonempty with a positive step.
    pub(crate) fn small_lengths(&self) -> Option<(&Pipeline, usize)> {
        let Goal::Length(p) = self.goal else {
            return None;
        };
        let steps = (p.last? - p.first) / p.step;
        (steps < 1_000_000).then(|| (p, steps as usize + 1))
    }
    pub(super) fn arity(&self) -> usize {
        match self.goal {
            Goal::Width(s, ..) => s.lengths.len(),
            Goal::Length(_) => 1,
            Goal::Cost(c) => c.domain.lengths.len(),
            Goal::Contract(r, part) => {
                r.inputs.len()
                    + if part == Purpose::Pair {
                        r.outputs.len()
                    } else {
                        0
                    }
            }
        }
    }
    fn replay(&self, values: &[i64], budget: usize) -> Result<(), Error> {
        match self.goal {
            Goal::Width(scope, sites, hard) => {
                if self.selected.len() == sites.len() {
                    return replay_widths(scope, values);
                }
                replay_widths(&self.subset(scope, sites, hard), values)
            }
            Goal::Length(p) => {
                if p.violates(values[0])? {
                    Ok(())
                } else {
                    Err(Error::NotWitness)
                }
            }
            Goal::Cost(c) => {
                replay_widths(&c.domain, values)?;
                if c.total(values)? > c.bound {
                    Ok(())
                } else {
                    Err(Error::NotWitness)
                }
            }
            Goal::Contract(r, part) => r.replay(part, values, budget),
        }
    }
    fn subset(&self, scope: &Scope, sites: &[Site], hard: usize) -> Scope {
        let mut constraints = scope.constraints[..hard].to_vec();
        let mut start = hard;
        for (i, site) in sites.iter().enumerate() {
            let end = start + site.count;
            if self.selected.contains(&i) {
                constraints.extend_from_slice(&scope.constraints[start..end]);
            }
            start = end;
        }
        Scope {
            lengths: scope.lengths.clone(),
            constraints,
        }
    }
    /// Replay sat replies, including all output choices for a finite
    /// no-output counterexample. No raw solver result can grant a status.
    pub fn read(&self, reply: &[u8], output_budget: usize) -> Result<Answer, Error> {
        let mut input = Model(std::str::from_utf8(reply).map_err(|_| Error::Malformed)?);
        let part = self.purpose();
        let answer = match input.token() {
            "sat" => {
                let values = input.values(self.arity(), matches!(self.goal, Goal::Contract(..)))?;
                input.expect("")?;
                self.replay(&values, output_budget)?;
                Answer::Candidate(part, values)
            }
            "unsat" => {
                let mut core = BTreeSet::new();
                if part == Purpose::Width {
                    input.expect("(")?;
                    loop {
                        let label = input.token();
                        if label == ")" {
                            break;
                        }
                        let i = label
                            .strip_prefix('s')
                            .and_then(|n| n.parse::<usize>().ok())
                            .ok_or(Error::Core)?;
                        if label != format!("s{i}")
                            || !self.selected.contains(&i)
                            || !core.insert(i)
                        {
                            return Err(Error::Core);
                        }
                    }
                }
                Answer::Unsat(part, core.into_iter().collect())
            }
            "unknown" => Answer::Unknown,
            _ => return Err(Error::Malformed),
        };
        input.expect("")?;
        Ok(answer)
    }
    /// Run a fresh check with the same hard laws and only the named sites.
    /// The supervisor must enforce the supplied deadline on each call.
    pub fn core_sites(&self, labels: &[usize]) -> Result<Self, Error> {
        let Goal::Width(scope, sites, hard) = self.goal else {
            return Err(Error::Core);
        };
        let selected: BTreeSet<_> = labels.iter().copied().collect();
        if selected.len() != labels.len() || !selected.is_subset(&self.selected) {
            return Err(Error::Core);
        }
        let q = Self {
            goal: self.goal,
            selected,
        };
        validate_scope(&q.subset(scope, sites, hard))?;
        Ok(q)
    }
    pub fn minimal_core(
        &self,
        reply: &[u8],
        mut calls: usize,
        deadline: Instant,
        mut run: impl FnMut(&Self, Instant) -> Result<Vec<u8>, Error>,
    ) -> Result<Core, Error> {
        let Answer::Unsat(Purpose::Width, mut sites) = self.read(reply, 0)? else {
            return Err(Error::Core);
        };
        let mut probe = |labels: &[usize]| {
            let q = self.core_sites(labels)?;
            if calls == 0 || Instant::now() >= deadline {
                return Err(Error::Budget);
            }
            calls -= 1;
            let raw = run(&q, deadline)?;
            let answer = q.read(&raw, 0)?;
            if Instant::now() >= deadline {
                return Err(Error::Budget);
            }
            Ok(answer)
        };
        if !matches!(probe(&sites)?, Answer::Unsat(..)) {
            return Err(Error::Core);
        }
        let mut i = 0;
        while i < sites.len() {
            let mut trial = sites.clone();
            trial.remove(i);
            match probe(&trial) {
                Ok(Answer::Unsat(..)) => sites = trial,
                Ok(Answer::Candidate(..)) => i += 1,
                Ok(Answer::Unknown) | Err(Error::Budget) => {
                    return Ok(Core {
                        sites,
                        minimal: false,
                    });
                }
                Err(e) => return Err(e),
            }
        }
        Ok(Core {
            sites,
            minimal: true,
        })
    }
}
