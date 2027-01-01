//! Composition may use assumptions. The comparison saved on the row cannot.
use super::*;
use crate::lengths::{Answer, Number, Sizes, fit};
use crate::slots::Conditions;
use crate::validate::{Domain, Ranges};
use crate::{BoundedDim, Dim as Legacy};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unknown {
    SolverUnknown,
    Budget,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    Inconsistent,
    /// Assumptions of this proof, including the premises of substitutions.
    Implied(Vec<Constraint>),
    RuntimeSpecialised,
    Unknown(Unknown),
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub outcome: Outcome,
    pub guard: Option<Constraint>,
    limits: Checks,
}
impl Decision {
    pub fn run(&self, lengths: &[i64]) -> std::result::Result<(), Stop> {
        self.limits.run(lengths)?;
        if self.outcome == Outcome::Inconsistent {
            return Err(Stop::Fault(Fault::ShapeMismatch));
        }
        if let Some(c) = &self.guard {
            c.enforce(lengths, Fault::ShapeMismatch)?;
        }
        Ok(())
    }
}
fn legacy(d: &Dim, ranges: &Ranges) -> Option<Legacy> {
    use Dim::*;
    let go = |x| legacy(x, ranges).map(Box::new);
    let bounded = |x: &Dim| {
        let Length(n) = x else { return None };
        let name = n.to_string();
        let &(min, max) = ranges.get(&name)?;
        Some(BoundedDim { name, min, max })
    };
    Some(match d {
        Literal(n) => Legacy::Lit((*n).try_into().ok()?),
        Length(k) => Legacy::Var(k.to_string()),
        Add(a, b) => Legacy::Add(go(a)?, go(b)?),
        Scale(n, a) => Legacy::Scale(*n, go(a)?),
        Quotient(a, n) => legacy(a, ranges)?.floor_div(*n).ok()?,
        Remainder(a, n) => legacy(a, ranges)?.modulo(*n).ok()?,
        Product(a, b) => Legacy::Product(bounded(a)?, bounded(b)?),
    })
}
impl Scope {
    pub fn compose(&self, a: &Dim, b: &Dim, budget: usize) -> Result<Decision> {
        self.compose_with_entry(a, b, budget, &[])
    }
    pub fn compose_with_entry(
        &self,
        a: &Dim,
        b: &Dim,
        budget: usize,
        entry: &[Constraint],
    ) -> Result<Decision> {
        self.validate(entry)?;
        self.check_axes(std::slice::from_ref(a), entry)?;
        self.check_axes(std::slice::from_ref(b), entry)?;
        let comparison = a.compare(b)?;
        let outcome = match comparison {
            Comparison::False => Outcome::Inconsistent,
            _ => self
                .prove(a, b, budget, entry)?
                .unwrap_or(Outcome::Unknown(Unknown::SolverUnknown)),
        };
        let guard = (comparison == Comparison::Unknown || matches!(outcome, Outcome::Unknown(_)))
            .then(|| Constraint::Equal(a.clone(), b.clone()));
        let mut limits = Checks::default();
        for dim in [a, b] {
            limits.shape(std::slice::from_ref(dim))?;
        }
        for c in self.constraints.iter().chain(entry) {
            c.keep_products(&mut limits)?;
        }
        for l in &self.lengths {
            if let Length::Open(Some(r)) | Length::Fresh(r) = l {
                for d in r.ends() {
                    d.keep_products(&mut limits)?;
                }
            }
        }
        Ok(Decision {
            outcome,
            guard,
            limits,
        })
    }
    fn prove(
        &self,
        a: &Dim,
        b: &Dim,
        mut fuel: usize,
        entry: &[Constraint],
    ) -> Result<Option<Outcome>> {
        use Constraint::*;
        use Outcome::*;
        let mut assumptions = self.constraints.clone();
        // A proof inside the region may rely on successful entry. This
        // does not change the check at entry or any stored comparison.
        assumptions.extend_from_slice(entry);
        for (i, length) in self.lengths.iter().enumerate() {
            if let Length::Open(Some(r)) | Length::Fresh(r) = length {
                assumptions.push(Within(Dim::Length(i as u64), r.clone()));
            }
        }
        let mut ranges = Ranges::new();
        let mut supported = true;
        for c in &assumptions {
            if let Within(
                Dim::Length(k),
                Range {
                    low: Dim::Literal(l),
                    high: Some(Dim::Literal(h)),
                },
            ) = c
            {
                let (Ok(lo), Ok(hi)) = (u32::try_from(*l), u32::try_from(*h)) else {
                    return Ok(None);
                };
                let x = ranges.entry(k.to_string()).or_insert((lo, hi));
                *x = (x.0.max(lo), x.1.min(hi));
                if x.0 > x.1 {
                    return Ok(Some(Inconsistent));
                }
            }
        }
        // Substitute a whole side only when every premise is established.
        // Never send an unbounded nonlinear equality to the witness search.
        let mut substitution = false;
        let mut equations = vec![];
        for c in &assumptions {
            match c {
                Conditioned {
                    left: x,
                    right: y,
                    premises,
                } => {
                    let mut applies = true;
                    for p in premises {
                        applies &= assumptions.contains(p) || p.compare()? == Comparison::True;
                    }
                    if applies {
                        for (p, q) in [(x, y), (y, x)] {
                            if a.compare(p)? == Comparison::True
                                && b.compare(q)? == Comparison::True
                            {
                                substitution = true;
                                break;
                            }
                        }
                    }
                    supported = false;
                }
                Equal(x, y) => equations.push((x.clone(), y.clone())),
                Divisible(x, d) => {
                    equations.push((Dim::Remainder(Box::new(x.clone()), *d), Dim::Literal(0)))
                }
                Within(
                    Dim::Length(_),
                    Range {
                        low: Dim::Literal(_),
                        high: Some(Dim::Literal(_)),
                    },
                ) => (),
                Within(..) => supported = false,
            }
        }
        let direct = substitution
            || a.compare(b)? == Comparison::True
            || equations.iter().any(|(x, y)| {
                [(x, y), (y, x)].iter().any(|(x, y)| {
                    a.compare(x) == Ok(Comparison::True) && b.compare(y) == Ok(Comparison::True)
                })
            });
        if direct && equations.is_empty() {
            return Ok(Some(Implied(assumptions)));
        }
        if !direct && !supported {
            return Ok(None);
        }
        // Sizes has a lower bound of zero. Applying it to a signed
        // equation can quietly throw away satisfying assignments.
        if equations.iter().any(|(x, y)| x.negative() || y.negative())
            || (!direct && (a.negative() || b.negative()))
        {
            return Ok(None);
        }
        let (left, right) = if direct {
            (&Dim::Literal(0), &Dim::Literal(0))
        } else {
            (a, b)
        };
        let Some((a, b)) = legacy(left, &ranges).zip(legacy(right, &ranges)) else {
            return Ok(None);
        };
        let Some(eq) = equations
            .iter()
            .map(|(x, y)| legacy(x, &ranges).zip(legacy(y, &ranges)))
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        let bounded = assumptions
            .iter()
            .flat_map(|c| match c {
                Equal(a, b) => vec![a, b],
                Divisible(x, _) => vec![x],
                _ => vec![],
            })
            .chain([left, right])
            .all(|x| {
                x.variables()
                    .is_ok_and(|v| v.iter().all(|k| ranges.contains_key(&k.to_string())))
            });
        // A witness in the older u32 domain is a witness in the larger one.
        // An exhausted u32 domain alone cannot rule out larger lengths.
        let budget = Outcome::Unknown(super::Unknown::Budget);
        if fuel == 0 {
            return Ok(Some(budget));
        }
        // Use the same module conditions as the original builder. In this
        // profile the scope supplies explicit equations instead of slot names.
        let conditions = Conditions {
            dims: vec![&a, &b],
            slots: Ok(eq.iter().map(|(x, y)| BTreeSet::from([x, y])).collect()),
            needs: BTreeSet::new(),
        };
        let domain = Domain::of([conditions], &[], ranges);
        let none = || bounded.then_some(Inconsistent);
        match domain.possible(0, &mut fuel) {
            Answer::No => return Ok(none()),
            Answer::Unknown => return Ok(Some(budget)),
            Answer::Yes(()) => (),
        }
        let sets: BTreeSet<_> = domain
            .limits
            .iter()
            .cloned()
            .map(|set| Sizes::from(0, set))
            .collect();
        let mut joint = sets.clone();
        joint.insert(Sizes::from(0, BTreeSet::from([&a, &b])));
        match fit(&joint, None, &domain.ranges, &mut fuel) {
            Answer::No => return Ok(none()),
            Answer::Unknown => return Ok(Some(budget)),
            Answer::Yes(_) => (),
        }
        if crate::Type::f32([a.clone()]).compatible(&crate::Type::f32([b.clone()])) {
            return Ok(Some(Implied(assumptions)));
        }
        for (x, y) in [(&a, &b), (&b, &a)] {
            let difference = Number(vec![(1, vec![x]), (-1, vec![y])]);
            match fit(&sets, Some(&difference), &domain.ranges, &mut fuel) {
                Answer::Yes(_) => return Ok(Some(RuntimeSpecialised)),
                Answer::Unknown => return Ok(Some(budget)),
                Answer::No => (),
            }
        }
        Ok(bounded.then_some(Implied(assumptions)))
    }
}
