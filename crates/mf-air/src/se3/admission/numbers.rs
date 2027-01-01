//! First-use order, followed by the bounded search over tied lengths (§5.1).
use super::*;
use boundary::{Projection, list, option, sum};
#[derive(Default)]
pub(super) struct Order {
    numbers: BTreeMap<u64, u64>,
    seen: Vec<u64>,
}
fn numbering() -> Error {
    error("NotCanonical", "numbering")
}
impl Order {
    pub fn port(&mut self, p: &Port) {
        for d in ports::axes(&p.ty) {
            self.dim(d)
        }
    }
    pub fn dim(&mut self, d: &Dim) {
        let mut pending = vec![d];
        while let Some(d) = pending.pop() {
            match d {
                Dim::Length(k) => {
                    let n = self.seen.len() as u64;
                    self.numbers.entry(*k).or_insert_with(|| {
                        self.seen.push(*k);
                        n
                    });
                }
                Dim::Literal(_) => (),
                Dim::Product(a, b) | Dim::Add(a, b) => pending.extend([b.as_ref(), a.as_ref()]),
                Dim::Scale(_, a) | Dim::Quotient(a, _) | Dim::Remainder(a, _) => pending.push(a),
            }
        }
    }
    pub fn check(self, b: &Boundary) -> Result<()> {
        let order = self.canonical(b)?;
        if order.iter().copied().ne(0..order.len()) {
            return Err(numbering());
        }
        Ok(())
    }
    pub fn canonical(mut self, b: &Boundary) -> Result<Vec<usize>> {
        let scope = &b.scope;
        let mut i = 0;
        while i < self.seen.len() {
            let l = scope
                .lengths
                .get(self.seen[i] as usize)
                .ok_or_else(dangling)?;
            if let Length::Open(Some(r)) | Length::Fresh(r) = l {
                self.dim(&r.low);
                if let Some(h) = &r.high {
                    self.dim(h)
                }
            }
            i += 1;
        }
        let n = scope.lengths.len();
        if (n - i) as u64 > wire::limit_named("constraint_only_lengths") {
            return Err(error("LimitExceeded", "tied lengths"));
        }
        let mut tied = (0..n)
            .filter(|k| !self.numbers.contains_key(&(*k as u64)))
            .collect::<Vec<_>>();
        let mut order = self
            .seen
            .into_iter()
            .map(|v| v as usize)
            .chain(tied.iter().copied())
            .collect::<Vec<_>>();
        if tied.len() < 2 {
            return Ok(order);
        }
        let mut best = order.clone();
        let mut original = project(b, &order)?;
        while let Some(j) = (1..tied.len()).rev().find(|&j| tied[j - 1] < tied[j]) {
            let k = (j..tied.len())
                .rev()
                .find(|&k| tied[j - 1] < tied[k])
                .unwrap();
            tied.swap(j - 1, k);
            tied[j..].reverse();
            order[i..].copy_from_slice(&tied);
            let candidate = project(b, &order)?;
            if candidate < original {
                best.clone_from(&order);
                original = candidate;
            }
        }
        Ok(best)
    }
}
fn project(b: &Boundary, order: &[usize]) -> Result<(Vec<u8>, Vec<u8>)> {
    let indices = order.iter().copied();
    let mut p = Projection {
        numbers: Some(
            indices
                .clone()
                .enumerate()
                .map(|(a, b)| (b as u64, a as u64))
                .collect(),
        ),
    };
    let lengths = indices
        .map(|k| p.length(&b.scope.lengths[k]))
        .collect::<Result<Vec<_>>>()?;
    Ok((
        tuple(&[&list(&lengths), &p.set(&b.scope.constraints)?]),
        p.set(&b.entry)?,
    ))
}
impl Projection {
    fn range(&mut self, r: &Range, depth: u64) -> Result<Vec<u8>> {
        let lo = self.dim(&r.low, depth)?;
        let high = r.high.as_ref().map(|x| self.dim(x, depth)).transpose()?;
        Ok(tuple(&[&lo, &option(high.as_deref())]))
    }
    pub(in crate::se3) fn length(&mut self, l: &Length) -> Result<Vec<u8>> {
        Ok(match l {
            Length::Open(r) => sum(
                0,
                &[&option(
                    r.as_ref().map(|r| self.range(r, 1)).transpose()?.as_deref(),
                )],
            ),
            Length::Fresh(r) => sum(1, &[&self.range(r, 1)?]),
        })
    }
    pub(super) fn constraint(&mut self, c: &Constraint, depth: u64) -> Result<Vec<u8>> {
        Ok(match c {
            Constraint::Equal(a, b)
            | Constraint::Conditioned {
                left: a, right: b, ..
            } => {
                let mut x = self.dim(a, depth + 1)?;
                let mut y = self.dim(b, depth + 1)?;
                if x > y {
                    std::mem::swap(&mut x, &mut y)
                }
                if let Constraint::Conditioned { premises, .. } = c {
                    sum(3, &[&x, &y, &self.nested_set(premises, depth + 1)?])
                } else {
                    sum(0, &[&x, &y])
                }
            }
            Constraint::Divisible(x, n) => sum(1, &[&self.dim(x, depth + 1)?, &n.to_le_bytes()]),
            Constraint::Within(x, r) => {
                sum(2, &[&self.dim(x, depth + 1)?, &self.range(r, depth + 1)?])
            }
        })
    }
    pub(in crate::se3) fn set(&mut self, cs: &[Constraint]) -> Result<Vec<u8>> {
        self.nested_set(cs, 1)
    }
    fn nested_set(&mut self, cs: &[Constraint], depth: u64) -> Result<Vec<u8>> {
        if cs.len() as u64 > wire::limit_named("constraints")
            || (!cs.is_empty() && depth > wire::limit_named("length_depth"))
        {
            return Err(limit());
        }
        let mut values = cs
            .iter()
            .map(|c| self.constraint(c, depth))
            .collect::<Result<Vec<_>>>()?;
        values.sort_unstable();
        wire::order(values.iter())?;
        Ok(list(&values))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tied_lengths_are_minimized_together() {
        let mut b = Boundary::default();
        b.scope.lengths = vec![Length::Open(None); 2];
        b.scope
            .constraints
            .push(Constraint::Divisible(Dim::Length(1), 2));
        assert_eq!(Order::default().check(&b), Err(numbering()));
        b.scope.constraints[0] = Constraint::Divisible(Dim::Length(0), 2);
        Order::default().check(&b).unwrap();
        let mut order = Order::default();
        order.dim(&Dim::Length(1));
        assert_eq!(order.check(&b), Err(numbering()));
        b.scope.lengths.resize(7, Length::Open(None));
        assert_eq!(
            Order::default().check(&b).unwrap_err().reason,
            "tied lengths"
        );
    }
}
