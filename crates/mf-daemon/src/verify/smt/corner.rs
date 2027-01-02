//! Finite slices of one declared dimension. Enclosures may ignore a
//! restriction but never add one. All counterexamples go through AIR.
use super::{Corner, CostBound, ReplayError, problems::monotone, replay_widths};
use mf_air::v3_types::{
    Constraint::{Divisible, Equal, Within},
    Dim::{self, Add, Length, Literal, Product, Quotient, Remainder, Scale},
    Length as Binder, Range,
};

fn upper(b: &Binder) -> Option<i64> {
    match b {
        Binder::Open(Some(Range {
            high: Some(Literal(n)),
            ..
        })) => Some(*n),
        _ => None,
    }
}
fn cap(slot: &mut Option<i64>, value: i64) {
    *slot = Some(slot.map_or(value, |old| old.min(value)));
}
fn covered(d: &Dim, top: &[Option<i64>]) -> bool {
    match d {
        Length(i) => top[*i as usize].is_some(),
        Literal(_) => true,
        Add(a, b) | Product(a, b) => covered(a, top) && covered(b, top),
        Scale(_, x) | Quotient(x, _) | Remainder(x, _) => covered(x, top),
    }
}

impl CostBound {
    /// Divide by a declared width. On each slice, propagate only actual
    /// equalities and activation bounds of the original chain. Unsupported
    /// restrictions leave a larger enclosure or require a solver search.
    pub fn partitioned_corner(
        &self,
        point: &[i64],
        axis: usize,
        budget: usize,
    ) -> Result<Corner, ReplayError> {
        self.validate()?;
        replay_widths(&self.domain, point)?;
        if !self.charges.iter().all(|(_, d)| monotone(d)) {
            return Ok(Corner::Search);
        }
        if self.total(point)? > self.bound {
            return Ok(Corner::Violation(point.to_vec()));
        }
        let laws = &self.domain.constraints;
        let Some(Binder::Open(Some(Range {
            low: Literal(lo),
            high: Some(Literal(hi)),
        }))) = self.domain.lengths.get(axis)
        else {
            return Ok(Corner::Search);
        };
        let step = laws
            .iter()
            .filter_map(|c| match c {
                Divisible(Length(i), m) if *i as usize == axis => Some(*m),
                _ => None,
            })
            .max()
            .unwrap_or(1);
        let first = lo
            .checked_add((step - lo.rem_euclid(step)) % step)
            .ok_or(ReplayError::Budget)?;
        let mut maximum = 0;
        let mut width = first;
        let mut pieces = 0;
        while width <= *hi {
            if pieces == budget {
                return Ok(Corner::Search);
            }
            pieces += 1;
            let mut top: Vec<_> = self.domain.lengths.iter().map(upper).collect();
            top[axis] = Some(width);
            for law in laws {
                match law {
                    Equal(Length(k), Literal(n))
                    | Equal(Literal(n), Length(k))
                    | Within(
                        Length(k),
                        Range {
                            high: Some(Literal(n)),
                            ..
                        },
                    ) => cap(&mut top[*k as usize], *n),
                    Equal(Length(a), Length(b)) => {
                        let (i, j) = (*a as usize, *b as usize);
                        if let Some(n) = top[i] {
                            cap(&mut top[j], n);
                        }
                        if let Some(n) = top[j] {
                            cap(&mut top[i], n);
                        }
                    }
                    Within(
                        Product(a, b),
                        Range {
                            high: Some(Literal(limit)),
                            ..
                        },
                    ) if width > 0 && *limit >= 0 => {
                        if let (Length(i), Length(j)) = (&**a, &**b) {
                            if *i as usize == axis {
                                cap(&mut top[*j as usize], limit / width);
                            }
                            if *j as usize == axis {
                                cap(&mut top[*i as usize], limit / width);
                            }
                        }
                    }
                    _ => (),
                }
            }
            for law in laws {
                if let Divisible(Length(k), m) = law
                    && let Some(n) = &mut top[*k as usize]
                {
                    *n -= *n % *m;
                }
            }
            if !self.charges.iter().all(|(_, d)| covered(d, &top)) {
                return Ok(Corner::Search);
            }
            let values = top
                .into_iter()
                .map(Option::unwrap_or_default)
                .collect::<Vec<_>>();
            let Ok(total) = self.total(&values) else {
                return Ok(Corner::Search);
            };
            if total > self.bound {
                return Ok(Corner::Search);
            }
            maximum = maximum.max(total);
            let Some(next) = width.checked_add(step) else {
                break;
            };
            width = next;
        }
        Ok(Corner::Upper(maximum))
    }
}
