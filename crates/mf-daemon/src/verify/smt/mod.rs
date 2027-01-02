//! Independent arithmetic replay of solver search results.
//! JOIN: opening mf-solver crate. Only the root dispatches supervised jobs.

use mf_air::v3_types::{Constraint, Dim, Length, Refusal, Scope};
use std::fmt;

mod corner;
mod emit;
mod problems;
mod search;
pub use emit::{Commands, Engine};
pub use problems::{Corner, CostBound, Op, Pipeline, Relation, Test};
pub use search::{
    Answer, Purpose, Question, RepairClass, Site, SiteKind, check_cost_bound, check_lengths,
    check_widths, vacuity,
};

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
    Question(&'static str),
    Budget,
    NeedProof(Vec<i64>),
    NotWitness,
    Core,
    Arity,
    Produced(usize),
    Invalid(Refusal),
    Domain(usize),
    Law(usize),
}

impl fmt::Display for ReplayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Question(reason) => f.write_str(reason),
            Self::Budget => f.write_str("The check exceeded its budget. Keep the original query and request more resources."),
            Self::NeedProof(_) => f.write_str("The output domain cannot be exhausted here. Supply a checked proof."),
            Self::NotWitness => f.write_str("The answer does not witness the original question. Discard the reply."),
            Self::Core => f.write_str("The listed sites do not form a checked diagnostic core. Repeat the unsatisfiable query."),
            Self::Malformed => f.write_str(
                "Expected one complete solver reply. Discard this reply and check the solver output."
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
pub fn replay_reply<'a>(
    scope: &'a Scope,
    reply: &[u8],
    reply_bytes: usize,
) -> Result<WidthWitness<'a>, ReplayError> {
    let mut input = Model::new(reply, reply.len(), reply_bytes, reply_bytes)?;
    // A get-value request requires at least one term. Ground checks go
    // through direct evaluation, without asking for an empty substitution.
    if scope.lengths.is_empty() {
        return Err(ReplayError::Malformed);
    }
    input.expect("sat")?;
    let values = input.values(scope.lengths.len(), false)?;
    input.expect("")?;
    replay_widths(scope, &values)?;
    Ok(WidthWitness { scope, values })
}

// Consume the supervisor's verified stream a token at a time. A token
// may cross any number of read boundaries, including inside a numeral.
struct Model<R> {
    reader: std::io::Take<R>,
    token_bytes: usize,
}

impl<R: std::io::BufRead> Model<R> {
    fn new(
        reader: R,
        length: usize,
        budget: usize,
        token_bytes: usize,
    ) -> Result<Self, ReplayError> {
        if length > budget {
            return Err(ReplayError::Budget);
        }
        Ok(Self {
            reader: reader.take(length as u64),
            token_bytes,
        })
    }

    fn peek(&mut self) -> Result<Option<u8>, ReplayError> {
        use std::io::BufRead;
        let next = self
            .reader
            .fill_buf()
            .map_err(|_| ReplayError::Malformed)?
            .first()
            .copied();
        if next.is_none() && self.reader.limit() != 0 {
            return Err(ReplayError::Malformed);
        }
        Ok(next)
    }

    fn space(&mut self) -> Result<(), ReplayError> {
        use std::io::BufRead;
        loop {
            let buf = self.reader.fill_buf().map_err(|_| ReplayError::Malformed)?;
            let n = buf
                .iter()
                .take_while(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
                .count();
            if n == 0 {
                return Ok(());
            }
            self.reader.consume(n);
        }
    }

    fn token(&mut self) -> Result<String, ReplayError> {
        use std::io::BufRead;
        self.space()?;
        let Some(first) = self.peek()? else {
            return Ok(String::new());
        };
        if matches!(first, b'(' | b')') {
            self.reader.consume(1);
            return Ok(char::from(first).to_string());
        }
        let quoted = first == b'"';
        let mut bytes = Vec::new();
        while let Some(b) = self.peek()? {
            if !quoted && matches!(b, b'(' | b')' | b' ' | b'\t' | b'\r' | b'\n') {
                break;
            }
            if bytes.len() >= self.token_bytes {
                return Err(ReplayError::Budget);
            }
            bytes.push(b);
            self.reader.consume(1);
            if quoted && bytes.len() > 1 && b == b'"' {
                break;
            }
        }
        String::from_utf8(bytes).map_err(|_| ReplayError::Malformed)
    }

    fn reason(&mut self) -> Result<Option<String>, ReplayError> {
        match self.token()?.as_str() {
            "" => return Ok(None),
            "(" => (),
            _ => return Err(ReplayError::Malformed),
        }
        self.expect(":reason-unknown")?;
        let token = self.token()?;
        let reason = if let Some(rest) = token.strip_prefix('"') {
            rest.strip_suffix('"').ok_or(ReplayError::Malformed)?
        } else {
            &token
        };
        if matches!(reason, "" | "(" | ")") || reason.chars().any(char::is_control) {
            return Err(ReplayError::Malformed);
        }
        self.expect(")")?;
        Ok(Some(reason.to_owned()))
    }

    fn values(&mut self, count: usize, signed: bool) -> Result<Vec<i64>, ReplayError> {
        if count == 0 {
            return Ok(Vec::new());
        }
        self.expect("(")?;
        let mut values = Vec::new();
        for i in 0..count {
            self.expect("(")?;
            self.expect(&format!("d{i}"))?;
            let mut numeral = self.token()?;
            let negative = signed && numeral == "(";
            if negative {
                self.expect("-")?;
                numeral = self.token()?;
                self.expect(")")?;
            }
            if numeral.is_empty()
                || !numeral.bytes().all(|b| b.is_ascii_digit())
                || (numeral.starts_with('0') && (negative || numeral.len() > 1))
            {
                return Err(ReplayError::Malformed);
            }
            let n = numeral.parse::<u64>().map_err(|_| ReplayError::Malformed)?;
            let v = if negative {
                -i128::from(n)
            } else {
                i128::from(n)
            };
            values.push(i64::try_from(v).map_err(|_| ReplayError::Malformed)?);
            self.expect(")")?;
        }
        self.expect(")")?;
        Ok(values)
    }
    fn expect(&mut self, expected: &str) -> Result<(), ReplayError> {
        if self.token()? == expected {
            Ok(())
        } else {
            Err(ReplayError::Malformed)
        }
    }
}

#[cfg(test)]
mod search_tests;
