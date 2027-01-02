//! Command handlers for proof and finite checks.

use crate::mf_verify::{
    policy::Preset,
    smt::{Answer, Commands, Engine, Pipeline, Purpose, Question, ReplayError},
};
use mf_platform::supervisor::{self, Origin, Output, PlacementRequest, Tier};
use mf_wire::record::{Call, Control, Meter};
use std::{collections::BTreeSet, fmt, time::Instant};

mod supervised;

#[cfg(test)]
mod tests;

/// Ask for the isolated judge before staging any foreign proof. A placement
/// refusal leaves the proof unchecked. There is no host fallback.
pub fn place_judge() -> Result<supervisor::Placed, supervisor::Refused> {
    supervisor::place(judge_placement())
}

fn judge_placement() -> PlacementRequest {
    PlacementRequest {
        tier: Tier::Vm,
        origin: Origin::Foreign,
        needs: vec![
            Control::TreeStop,
            Control::HardMemory,
            Control::WallTime,
            Control::CpuTime,
            Control::ProcessCount,
            Control::Disk,
            Control::OutputSize,
            Control::NoNetwork,
            Control::FileScope,
            Control::HandleScope,
            Control::EmptyEnvironment,
        ],
    }
}

#[derive(Clone, Copy)]
pub struct SearchLimits {
    pub deadline: Instant,
    pub command_bytes: usize,
    pub reply_bytes: usize,
    pub enumeration_points: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SearchIssue {
    Timeout,
    Budget(Meter),
    Unavailable,
    SolverUnknown(Option<String>),
    SolverBudget(String),
    WrongReply,
    Replay(ReplayError),
}

impl fmt::Display for SearchIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => {
                f.write_str("The check ran out of time. Retry with a longer deadline.")
            }
            Self::Budget(meter) => write!(
                f,
                "The {meter:?} limit stopped the check. Review the budget before retrying."
            ),
            Self::Unavailable => f.write_str(
                "The solver is unavailable. Check the pinned installation and placement.",
            ),
            Self::SolverBudget(_) => f.write_str(
                "The solver reached its own resource limit. Check the recorded reason before retrying.",
            ),
            Self::WrongReply => f.write_str(
                "The reply does not match this question and attempt. Discard it and start a fresh check.",
            ),
            Self::SolverUnknown(_) => f.write_str(
                "The solver gave no decision. Keep the question open and try another check.",
            ),
            Self::Replay(error) => error.fmt(f),
        }
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SecondCheck {
    Core,
    Enumeration,
    Cvc5,
}

type Observation = Result<Answer, SearchIssue>;

/// Search observations only. No solver decision is a proof or permission.
#[derive(Debug, PartialEq, Eq)]
pub enum SearchOutcome<'a> {
    SingleDecision,
    SameDecision,
    SolverDisagreement,
    Inconclusive(&'a SearchIssue),
}

#[must_use]
pub struct SearchReport<'q, 'a> {
    question: &'q Question<'a>,
    primary: Observation,
    used: BTreeSet<u64>,
    second: Option<(SecondCheck, Observation)>,
}

impl SearchReport<'_, '_> {
    pub fn question(&self) -> &Question<'_> {
        self.question
    }

    pub fn primary(&self) -> &Observation {
        &self.primary
    }

    pub fn second(&self) -> Option<(SecondCheck, &Observation)> {
        self.second.as_ref().map(|(kind, answer)| (*kind, answer))
    }

    pub fn outcome(&self) -> SearchOutcome<'_> {
        let a = match &self.primary {
            Err(reason) => return SearchOutcome::Inconclusive(reason),
            Ok(answer) => answer,
        };
        let b = match &self.second {
            None => return SearchOutcome::SingleDecision,
            Some((_, Err(reason))) => return SearchOutcome::Inconclusive(reason),
            Some((_, Ok(answer))) => answer,
        };
        if matches!(a, Answer::Candidate(..)) == matches!(b, Answer::Candidate(..)) {
            SearchOutcome::SameDecision
        } else {
            SearchOutcome::SolverDisagreement
        }
    }

    pub fn independent_check(&self) -> bool {
        self.outcome() == SearchOutcome::SameDecision
    }

    pub fn alert(&self) -> Option<&'static str> {
        (self.outcome() == SearchOutcome::SolverDisagreement)
            .then_some("The checks disagree. Keep both results and request independent review.")
    }
}

/// JOIN: the root supplies a fresh supervised run for each command, with
/// the same outer deadline. It supplies distinct reserved attempt IDs
/// before dispatch and returns the complete supervisor output.
pub fn search<'q, 'a>(
    question: &'q Question<'a>,
    preset: Preset,
    limits: SearchLimits,
    mut attempts: impl Iterator<Item = u64>,
    mut run: impl FnMut(Engine, &Commands, &[Call; 2], Instant) -> Result<Output, SearchIssue>,
) -> SearchReport<'q, 'a> {
    let mut used = BTreeSet::new();
    let mut solve = |q: &Question<'_>, engine| {
        supervised::solve(q, engine, limits, &mut attempts, &mut used, &mut run)
    };
    let primary = solve(question, Engine::Z3);
    let second = match (&primary, preset) {
        (Ok(Answer::Unsat(Purpose::Width, sites)), Preset::Strict) => {
            let observation = question
                .core_sites(sites)
                .map_err(SearchIssue::Replay)
                .and_then(|core| solve(&core, Engine::Cvc5));
            Some((SecondCheck::Core, observation))
        }
        (Ok(_), Preset::Strict) => Some(match question.small_lengths() {
            Some((pipeline, count)) => {
                (SecondCheck::Enumeration, enumerate(pipeline, count, limits))
            }
            None => (SecondCheck::Cvc5, solve(question, Engine::Cvc5)),
        }),
        _ => None,
    };
    SearchReport {
        question,
        primary,
        used,
        second,
    }
}

fn enumerate(pipeline: &Pipeline, count: usize, limits: SearchLimits) -> Observation {
    if count > limits.enumeration_points {
        return Err(SearchIssue::Budget(Meter::Fuel));
    }
    let mut first = None;
    for index in 0..count {
        if Instant::now() >= limits.deadline {
            return Err(SearchIssue::Timeout);
        }
        // The index bound ensures even the final sum fits the declared end.
        let n = pipeline.first + index as i64 * pipeline.step;
        if pipeline.violates(n).map_err(SearchIssue::Replay)? && first.is_none() {
            first = Some(n);
        }
    }
    if Instant::now() >= limits.deadline {
        return Err(SearchIssue::Timeout);
    }
    Ok(match first {
        Some(n) => Answer::Candidate(Purpose::LengthViolation, vec![n]),
        None => Answer::Unsat(Purpose::LengthViolation, vec![]),
    })
}

impl SearchLimits {
    fn check_time(self) -> Result<(), SearchIssue> {
        if Instant::now() >= self.deadline {
            Err(SearchIssue::Timeout)
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Core {
    pub sites: Vec<usize>,
    /// Inclusion minimal under the deletion checks, not minimum cost.
    pub minimal: bool,
    pub stopped: Option<SearchIssue>,
}

impl SearchReport<'_, '_> {
    /// Start only from a checked primary reply for this question. Verify
    /// the proposed sites before any deletion, under a separate budget.
    pub fn minimal_core(
        &mut self,
        mut calls: usize,
        limits: SearchLimits,
        mut attempts: impl Iterator<Item = u64>,
        mut run: impl FnMut(Engine, &Commands, &[Call; 2], Instant) -> Result<Output, SearchIssue>,
    ) -> Result<Core, SearchIssue> {
        if self.outcome() == SearchOutcome::SolverDisagreement {
            return Err(SearchIssue::Replay(ReplayError::Core));
        }
        let Ok(Answer::Unsat(Purpose::Width, labels)) = &self.primary else {
            return Err(SearchIssue::Replay(ReplayError::Core));
        };
        let mut sites = labels.clone();
        let mut probe = |labels: &[usize]| {
            limits.check_time()?;
            calls = calls
                .checked_sub(1)
                .ok_or(SearchIssue::Budget(Meter::Fuel))?;
            let q = self
                .question
                .core_sites(labels)
                .map_err(SearchIssue::Replay)?;
            supervised::solve(
                &q,
                Engine::Z3,
                limits,
                &mut attempts,
                &mut self.used,
                &mut run,
            )
        };
        if !matches!(probe(&sites)?, Answer::Unsat(..)) {
            return Err(SearchIssue::Replay(ReplayError::Core));
        }
        let mut i = 0;
        while i < sites.len() {
            let mut trial = sites.clone();
            trial.remove(i);
            match probe(&trial) {
                Ok(Answer::Unsat(..)) => sites = trial,
                Ok(Answer::Candidate(..)) => i += 1,
                Err(
                    reason @ (SearchIssue::SolverUnknown(_)
                    | SearchIssue::SolverBudget(_)
                    | SearchIssue::Timeout
                    | SearchIssue::Budget(_)
                    | SearchIssue::Unavailable
                    | SearchIssue::Replay(ReplayError::Budget)),
                ) => {
                    return Ok(Core {
                        sites,
                        minimal: false,
                        stopped: Some(reason),
                    });
                }
                Err(e) => return Err(e),
                Ok(Answer::Unknown(reason)) => return Err(SearchIssue::SolverUnknown(reason)),
            }
        }
        Ok(Core {
            sites,
            minimal: true,
            stopped: None,
        })
    }
}
