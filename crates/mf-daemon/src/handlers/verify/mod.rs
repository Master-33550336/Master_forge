//! Command handlers for proof and finite checks.

use crate::mf_verify::{
    policy::Preset,
    smt::{Answer, Commands, Engine, Pipeline, Purpose, Question, ReplayError},
};
use mf_wire::record::Meter;
use std::{fmt, time::Instant};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct SearchLimits {
    pub deadline: Instant,
    pub command_bytes: usize,
    pub enumeration_points: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SearchIssue {
    Timeout,
    Budget(Meter),
    Unavailable,
    SolverUnknown,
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
            Self::SolverUnknown => f.write_str(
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
/// the same outer deadline. Only the trusted question builds the text.
pub fn search<'q, 'a>(
    question: &'q Question<'a>,
    preset: Preset,
    limits: SearchLimits,
    mut run: impl FnMut(Engine, &Commands, Instant) -> Result<Vec<u8>, SearchIssue>,
) -> SearchReport<'q, 'a> {
    let mut solve = |q: &Question<'_>, engine| -> Observation {
        if Instant::now() >= limits.deadline {
            return Err(SearchIssue::Timeout);
        }
        let commands = q
            .commands(engine, limits.command_bytes)
            .map_err(SearchIssue::Replay)?;
        if Instant::now() >= limits.deadline {
            return Err(SearchIssue::Timeout);
        }
        let raw = run(engine, &commands, limits.deadline)?;
        if Instant::now() >= limits.deadline {
            return Err(SearchIssue::Timeout);
        }
        let answer = q
            .read(&raw, limits.enumeration_points)
            .map_err(SearchIssue::Replay)?;
        if Instant::now() >= limits.deadline {
            return Err(SearchIssue::Timeout);
        }
        match answer {
            Answer::Unknown => Err(SearchIssue::SolverUnknown),
            answer => Ok(answer),
        }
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
