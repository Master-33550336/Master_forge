//! Independent arithmetic replay of solver search results.
//! JOIN: opening mf-solver crate. Only the root dispatches supervised jobs.

use mf_air::v3_types::{Constraint, Dim, Length, Refusal, Scope};
use std::fmt;

#[cfg(test)]
mod tests;

/// A checked substitution into one arithmetic problem. It carries no proof
/// status and cannot stand for another problem or for the quantified family.
#[derive(Debug)]
pub struct WidthWitness<'a> {
    scope: &'a Scope,
    values: Vec<i64>,
}

impl WidthWitness<'_> {
    pub fn scope(&self) -> &Scope {
        self.scope
    }

    pub fn values(&self) -> &[i64] {
        &self.values
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReplayError {
    Malformed,
    Arity,
    Produced(usize),
    Invalid(Refusal),
    Domain(usize),
    Law(usize),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => f.write_str(
                "Expected one complete width model. Discard this reply and check the solver output."
            ),
            Self::Arity => f.write_str("Supply one width for each declared length in order."),
            Self::Produced(i) => write!(
                f,
                "Length {i} is produced at runtime. Check its value at the producing visit."
            ),
            Self::Invalid(e) => write!(f, "Width check could not finish. {e}"),
            Self::Domain(i) => write!(
                f,
                "Length {i} is outside its domain. Check the original bounds."
            ),
            Self::Law(i) => write!(
                f,
                "The model fails constraint {i}. Discard it and check the original equation."
            ),
        }
    }
}

impl std::error::Error for ReplayError {}

/// Replay the *original* open width scope, including its ranges, against a
/// complete model in binder order. Never evaluate a reduced core in its place.
fn replay_widths(scope: &Scope, values: &[i64]) -> Result<(), ReplayError> {
    if values.len() != scope.lengths.len() {
        return Err(ReplayError::Arity);
    }
    scope.validate(&[]).map_err(ReplayError::Invalid)?;
    for (i, length) in scope.lengths.iter().enumerate() {
        let Length::Open(range) = length else {
            return Err(ReplayError::Produced(i));
        };
        if values[i] < 0 {
            return Err(ReplayError::Domain(i));
        }
        if let Some(range) = range {
            let guard = Constraint::Within(Dim::Length(i as u64), range.clone());
            if !guard.holds(values).map_err(ReplayError::Invalid)? {
                return Err(ReplayError::Domain(i));
            }
        }
    }
    for (i, constraint) in scope.constraints.iter().enumerate() {
        if !constraint.holds(values).map_err(ReplayError::Invalid)? {
            return Err(ReplayError::Law(i));
        }
    }
    Ok(())
}

/// Read a successful SMT-LIB check followed by the requested get-value
/// pairs. The caller handles other solver outcomes separately. Each binder
/// occurs once in declaration order. No solver term is evaluated here.
pub fn replay_reply<'a>(scope: &'a Scope, reply: &[u8]) -> Result<WidthWitness<'a>, ReplayError> {
    // A get-value request requires at least one term. Ground checks go
    // through direct evaluation, without asking for an empty substitution.
    if scope.lengths.is_empty() {
        return Err(ReplayError::Malformed);
    }
    let mut input = Model(std::str::from_utf8(reply).map_err(|_| ReplayError::Malformed)?);
    input.expect("sat")?;
    input.expect("(")?;
    let mut values = Vec::new();
    for i in 0..scope.lengths.len() {
        input.expect("(")?;
        input.expect(&format!("d{i}"))?;
        let numeral = input.token();
        if numeral.is_empty()
            || !numeral.bytes().all(|b| b.is_ascii_digit())
            || (numeral.len() > 1 && numeral.starts_with('0'))
        {
            return Err(ReplayError::Malformed);
        }
        values.push(numeral.parse::<i64>().map_err(|_| ReplayError::Malformed)?);
        input.expect(")")?;
    }
    input.expect(")")?;
    input.expect("")?;
    replay_widths(scope, &values)?;
    Ok(WidthWitness { scope, values })
}

struct Model<'a>(&'a str);

impl<'a> Model<'a> {
    fn token(&mut self) -> &'a str {
        let rest = self.0.trim_start_matches([' ', '\t', '\n', '\r']);
        let len = match rest.find(['(', ')', ' ', '\t', '\n', '\r']) {
            Some(0) => 1,
            Some(n) => n,
            None => rest.len(),
        };
        let (token, rest) = rest.split_at(len);
        self.0 = rest;
        token
    }

    fn expect(&mut self, expected: &str) -> Result<(), ReplayError> {
        if self.token() == expected {
            Ok(())
        } else {
            Err(ReplayError::Malformed)
        }
    }
}
