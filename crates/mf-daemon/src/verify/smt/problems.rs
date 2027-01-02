//! Independent checks on the original subjects, before any proof route.
use super::*;
use ReplayError as Error;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    Exact(i64),
    Ceil(i64),
    Window { width: i64, stride: i64, pad: i64 },
}
/// The progression starts at first and stops at the inclusive upper limit.
#[derive(Debug)]
pub struct Pipeline {
    pub first: i64,
    pub last: Option<i64>,
    pub step: i64,
    pub ops: Vec<Op>,
}
impl Op {
    // Exact pooling checks divisibility separately. For an upper bound
    // its floor still bounds every divisible input in the interval.
    fn next(self, n: i64) -> Result<Option<i64>, Error> {
        Ok(Some(match self {
            Self::Exact(k) => n / k,
            Self::Ceil(k) => n / k + i64::from(n % k != 0),
            Self::Window { width, stride, pad } => {
                let padded = i128::from(n) + 2 * i128::from(pad);
                if padded < i128::from(width) {
                    return Ok(None);
                }
                let result = (padded - i128::from(width)) / i128::from(stride) + 1;
                i64::try_from(result).map_err(|_| Error::Question(
                    "The window result exceeds the machine width. Reduce the length or padding.",
                ))?
            }
        }))
    }
}

impl Pipeline {
    pub(super) fn validate(&self) -> Result<(), Error> {
        if self.first < 0 || self.last.is_some_and(|n| n < self.first) || self.step <= 0 {
            return Err(Error::Question(
                "Supply a nonempty length progression with positive step.",
            ));
        }
        for op in &self.ops {
            let bad = match *op {
                Op::Exact(k) | Op::Ceil(k) => k <= 0,
                Op::Window { width, stride, pad } => width <= 0 || stride <= 0 || pad < 0,
            };
            if bad {
                return Err(Error::Question(
                    "Use positive widths and strides and nonnegative padding.",
                ));
            }
        }
        // Each operation is nondecreasing on inputs that pass its guard.
        // Check every intermediate size, even before a later reduction.
        let span = self.last.unwrap_or(i64::MAX) - self.first;
        let mut high = self.first + span / self.step * self.step;
        for op in &self.ops {
            let Some(next) = op.next(high)? else { break };
            high = next;
        }
        Ok(())
    }
    pub fn violates(&self, n: i64) -> Result<bool, Error> {
        self.validate()?;
        if n < self.first
            || self.last.is_some_and(|limit| n > limit)
            || (n - self.first) % self.step != 0
        {
            return Err(Error::Domain(0));
        }
        let mut length = n;
        for op in &self.ops {
            if let Op::Exact(k) = *op
                && length % k != 0
            {
                return Ok(true);
            }
            let Some(next) = op.next(length)? else {
                return Ok(true);
            };
            length = next;
        }
        Ok(length < 1)
    }
}

#[derive(Debug)]
pub struct CostBound {
    pub domain: Scope,
    /// Ordered occurrences required by the original chain, before costing.
    pub owners: Vec<u64>,
    pub charges: Vec<(u64, Dim)>,
    pub bound: u128,
}
#[derive(Debug, PartialEq, Eq)]
pub enum Corner {
    Upper(u128),
    Violation(Vec<i64>),
    Search,
}
pub(super) fn monotone(d: &Dim) -> bool {
    match d {
        Dim::Length(_) => true,
        Dim::Literal(n) => *n >= 0,
        Dim::Add(a, b) | Dim::Product(a, b) => monotone(a) && monotone(b),
        Dim::Scale(n, a) => *n >= 0 && monotone(a),
        Dim::Quotient(a, n) => *n > 0 && monotone(a),
        Dim::Remainder(..) => false,
    }
}

impl CostBound {
    pub(super) fn validate(&self) -> Result<(), Error> {
        search::validate_scope(&self.domain)?;
        if self
            .owners
            .iter()
            .copied()
            .ne(self.charges.iter().map(|(owner, _)| *owner))
            || self.owners.iter().collect::<BTreeSet<_>>().len() != self.owners.len()
        {
            return Err(Error::Question(
                "Charge every original occurrence once in chain order.",
            ));
        }
        for (_, term) in &self.charges {
            self.domain
                .check_shape(std::slice::from_ref(term))
                .map_err(Error::Invalid)?;
        }
        Ok(())
    }
    pub(super) fn total(&self, values: &[i64]) -> Result<u128, Error> {
        self.charges.iter().try_fold(0u128, |sum, (_, term)| {
            let charge = term.extent(values).map_err(Error::Invalid)?;
            sum.checked_add(charge as u128).ok_or(Error::Budget)
        })
    }
    /// Require a real point even for an enclosing upper bound. Never use
    /// an infeasible box corner as a counterexample.
    pub fn corner(&self, point: &[i64]) -> Result<Corner, Error> {
        self.validate()?;
        replay_widths(&self.domain, point)?;
        if !self.charges.iter().all(|(_, d)| monotone(d)) {
            return Ok(Corner::Search);
        }
        let mut top = Vec::new();
        for length in &self.domain.lengths {
            let Length::Open(Some(mf_air::v3_types::Range {
                high: Some(Dim::Literal(n)),
                ..
            })) = length
            else {
                return Ok(Corner::Search);
            };
            top.push(*n);
        }
        let Ok(upper) = self.total(&top) else {
            return Ok(Corner::Search);
        };
        if upper <= self.bound {
            return Ok(Corner::Upper(upper));
        }
        if replay_widths(&self.domain, &top).is_ok() {
            Ok(Corner::Violation(top))
        } else {
            Ok(Corner::Search)
        }
    }
}

/// Contract variables are integers, including signed outputs. Dimensions
/// in an input predicate may refer only to the input prefix.
#[derive(Debug)]
pub enum Test {
    Equal(Dim, Dim),
    AtMost(Dim, Dim),
    Different(Dim, Dim),
}
#[derive(Debug)]
pub struct Relation {
    pub inputs: Vec<Option<(i64, i64)>>,
    pub outputs: Vec<Option<(i64, i64)>>,
    pub pre: Vec<Test>,
    pub assumptions: Vec<Test>,
    pub post: Vec<Test>,
}

impl Test {
    pub(super) fn sides(&self) -> (&Dim, &Dim) {
        match self {
            Self::Equal(a, b) | Self::AtMost(a, b) | Self::Different(a, b) => (a, b),
        }
    }
    fn holds(&self, v: &[i64]) -> Result<bool, Error> {
        // Evaluate signed terms without interpreting negative integers as AIR extents.
        fn value(d: &Dim, v: &[i64]) -> Result<i128, Error> {
            use Dim::{Add, Length, Literal, Product, Quotient, Remainder, Scale};
            let result = match d {
                Length(k) => Some(i128::from(v[*k as usize])),
                Literal(n) => Some(i128::from(*n)),
                Add(a, b) => value(a, v)?.checked_add(value(b, v)?),
                Product(a, b) => value(a, v)?.checked_mul(value(b, v)?),
                Scale(n, a) => value(a, v)?.checked_mul(i128::from(*n)),
                Quotient(a, n) => value(a, v)?.checked_div_euclid(i128::from(*n)),
                Remainder(a, n) => value(a, v)?.checked_rem_euclid(i128::from(*n)),
            };
            result.ok_or(Error::Question(
                "Contract evaluation exceeded integer limits. Check the original terms.",
            ))
        }
        let (a, b) = self.sides();
        let (x, y) = (value(a, v)?, value(b, v)?);
        Ok(match self {
            Self::Equal(..) => x == y,
            Self::AtMost(..) => x <= y,
            Self::Different(..) => x != y,
        })
    }
}
impl Relation {
    /// Translate only the width fragment of the existing template. Full
    /// contract admission and port checks remain with the contract store.
    pub fn width_template(c: &crate::mf_verify::contracts::Contract) -> Result<Self, Error> {
        if c.domain.0 == 0 || c.guarantee.0 == 0 {
            return Err(Error::Question(
                "Use positive width endpoints in a width template.",
            ));
        }
        let span = |(a, b): (u32, u32)| Some((i64::from(a), i64::from(b)));
        let mut post = Vec::new();
        if c.preserve {
            post.push(Test::Equal(Dim::Length(0), Dim::Length(1)));
        }
        Ok(Self {
            inputs: vec![span(c.domain)],
            outputs: vec![span(c.guarantee)],
            pre: vec![],
            assumptions: vec![],
            post,
        })
    }
    pub(super) fn validate(&self) -> Result<(), Error> {
        // Track symbolic dependence and explicit finiteness, including
        // factors nested inside sums. Constant scaling needs no bounds.
        fn refs(d: &Dim, bounds: &[Option<(i64, i64)>]) -> Result<(bool, bool), Error> {
            use Dim::{Add, Length, Literal, Product, Quotient, Remainder, Scale};
            match d {
                Literal(_) => Ok((false, true)),
                Length(k) => {
                    let range = usize::try_from(*k).ok().and_then(|i| bounds.get(i)).ok_or(
                        Error::Question("Use only variables in scope at this contract clause."),
                    )?;
                    Ok((true, range.is_some()))
                }
                Add(a, b) | Product(a, b) => {
                    let (x, u) = refs(a, bounds)?;
                    let (y, v) = refs(b, bounds)?;
                    if matches!(d, Product(..)) && x && y && !(u && v) {
                        return Err(Error::Question(
                            "Supply finite bounds for nonlinear contract factors.",
                        ));
                    }
                    Ok((x || y, u && v))
                }
                Scale(_, a) | Quotient(a, _) | Remainder(a, _) => refs(a, bounds),
            }
        }
        let all: Vec<_> = self.inputs.iter().chain(&self.outputs).copied().collect();
        for (tests, bounds) in [
            (&self.pre, &self.inputs),
            (&self.assumptions, &self.inputs),
            (&self.post, &all),
        ] {
            for test in tests {
                let (a, b) = test.sides();
                for side in [a, b] {
                    side.compare(side).map_err(Error::Invalid)?;
                    refs(side, bounds)?;
                }
            }
        }
        Ok(())
    }
    pub(super) fn replay(&self, part: Purpose, values: &[i64], budget: usize) -> Result<(), Error> {
        fn inside(n: i64, b: &Option<(i64, i64)>) -> bool {
            b.is_none_or(|(lo, hi)| lo <= n && n <= hi)
        }
        let start = self.inputs.len();
        if self.inputs.iter().zip(values).any(|(b, n)| !inside(*n, b)) {
            return Err(Error::NotWitness);
        }
        for test in self.pre.iter().chain(&self.assumptions) {
            if !test.holds(values)? {
                return Err(Error::NotWitness);
            }
        }
        let satisfies = |v: &[i64]| -> Result<bool, Error> {
            for test in &self.post {
                if !test.holds(v)? {
                    return Ok(false);
                }
            }
            Ok(true)
        };
        match part {
            Purpose::Input => Ok(()),
            Purpose::Pair => {
                if self
                    .outputs
                    .iter()
                    .zip(&values[start..])
                    .any(|(b, n)| !inside(*n, b))
                    || !satisfies(values)?
                {
                    return Err(Error::NotWitness);
                }
                Ok(())
            }
            Purpose::NoOutput => {
                if self.outputs.iter().flatten().any(|(lo, hi)| lo > hi) {
                    return Ok(());
                }
                let bounds = self
                    .outputs
                    .iter()
                    .copied()
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| Error::NeedProof(values.to_vec()))?;
                let mut count = 1usize;
                let mut point = values.to_vec();
                for &(lo, hi) in &bounds {
                    let width = usize::try_from(i128::from(hi) - i128::from(lo) + 1)
                        .map_err(|_| Error::Budget)?;
                    count = count.checked_mul(width).ok_or(Error::Budget)?;
                    point.push(lo);
                }
                if count > budget {
                    return Err(Error::Budget);
                }
                for _ in 0..count {
                    if satisfies(&point)? {
                        return Err(Error::NotWitness);
                    }
                    for (n, &(lo, hi)) in point[start..].iter_mut().zip(&bounds).rev() {
                        if *n < hi {
                            *n += 1;
                            break;
                        }
                        *n = lo;
                    }
                }
                Ok(())
            }
            _ => Err(Error::NotWitness),
        }
    }
}
