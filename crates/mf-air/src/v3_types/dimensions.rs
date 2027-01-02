//! Sections 4.4 and 5. A normal form belongs to a comparison only.
use super::*;
use Comparison::{False, True, Unknown};
use std::collections::{BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Value {
    Number(i128),
    Variable(u64),
    Sum(Box<Value>, Box<Value>),
    Division(Box<Value>, i64, bool),
    Product(i128, Vec<Value>),
}
impl Value {
    fn product(values: impl IntoIterator<Item = Self>) -> Result<Self> {
        let mut factors = vec![];
        let (mut size, mut coefficient) = (1_i64, 1_i128);
        for v in values {
            let n = match v {
                Self::Number(n) => n,
                Self::Product(n, xs) => {
                    factors.extend(xs);
                    n
                }
                x => {
                    factors.push(x);
                    1
                }
            };
            size = size
                .checked_mul(i64::try_from(n.unsigned_abs().max(1)).map_err(|_| LARGE)?)
                .ok_or(LARGE)?;
            coefficient *= n;
        }
        Ok(if coefficient == 0 || factors.is_empty() {
            Self::Number(coefficient)
        } else if coefficient == 1 && factors.len() == 1 {
            factors.remove(0)
        } else {
            factors.sort_unstable();
            Self::Product(coefficient, factors)
        })
    }
    fn compare(&self, other: &Self) -> Comparison {
        if self == other {
            True
        } else if matches!((self, other), (Self::Number(_), Self::Number(_))) {
            False
        } else {
            Unknown
        }
    }
    fn le(&self, other: &Self) -> Comparison {
        match (self, other) {
            (Self::Number(a), Self::Number(b)) => {
                if a <= b {
                    True
                } else {
                    False
                }
            }
            _ => self.compare(other),
        }
    }
}
impl Dim {
    fn value(&self, depth: usize) -> Result<Value> {
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        let go = |x: &Dim| x.value(depth + 1);
        Ok(match self {
            Self::Length(k) => Value::Variable(*k),
            Self::Literal(n) => Value::Number((*n).into()),
            Self::Scale(..) | Self::Product(..) => {
                let mut factors = vec![];
                self.factors(depth, &mut factors)?;
                Value::product(factors)?
            }
            Self::Add(a, b) => match (go(a)?, go(b)?) {
                (Value::Number(a), Value::Number(b)) => {
                    Value::Number(a.checked_add(b).ok_or(LARGE)?)
                }
                (a, b) => Value::Sum(Box::new(a), Box::new(b)),
            },
            Self::Quotient(a, b) | Self::Remainder(a, b) => {
                if *b < 1 {
                    return Err(SHAPE);
                }
                let rem = matches!(self, Self::Remainder(..));
                match go(a)? {
                    Value::Number(n) => Value::Number(if rem {
                        n.rem_euclid((*b).into())
                    } else {
                        n.div_euclid((*b).into())
                    }),
                    x => Value::Division(Box::new(x), *b, rem),
                }
            }
        })
    }
    /// Evaluate a closed normal form without specialising any variable.
    pub(crate) fn constant(&self) -> Result<Option<i64>> {
        match self.value(1)? {
            Value::Number(n) => Ok(Some(i64::try_from(n).map_err(|_| LARGE)?)),
            _ => Ok(None),
        }
    }
    pub fn compare(&self, other: &Self) -> Result<Comparison> {
        self.compare_indexed(other).map_err(|(_, e)| e)
    }
    pub(crate) fn compare_indexed(
        &self,
        other: &Self,
    ) -> std::result::Result<Comparison, (usize, Refusal)> {
        let left = self.value(1).map_err(|e| (0, e))?;
        let right = other.value(1).map_err(|e| (1, e))?;
        Ok(left.compare(&right))
    }
    pub fn specialise(shape: &[Dim], lengths: &[i64]) -> std::result::Result<(), Stop> {
        let concrete = shape
            .iter()
            .map(|x| x.at(lengths))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self::check_product(&concrete)?)
    }
    fn at(&self, lengths: &[i64]) -> Result<Dim> {
        self.replace(
            &|k| {
                let &n = lengths.get(index(k)?).ok_or(UNBOUND)?;
                if n < 0 {
                    return Err(SHAPE);
                }
                Ok(Self::Literal(n))
            },
            1,
        )
    }
    pub fn extent(&self, lengths: &[i64]) -> Result<i64> {
        match self.at(lengths)?.value(1)? {
            Value::Number(n) if n < 0 => Err(SHAPE),
            Value::Number(n) => i64::try_from(n).map_err(|_| LARGE),
            _ => Err(UNBOUND),
        }
    }
    pub(super) fn replace(&self, f: &impl Fn(u64) -> Result<Dim>, depth: usize) -> Result<Self> {
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        let go = |x: &Dim| x.replace(f, depth + 1).map(Box::new);
        Ok(match self {
            Self::Length(k) => f(*k)?,
            Self::Literal(n) => Self::Literal(*n),
            Self::Add(a, b) => Self::Add(go(a)?, go(b)?),
            Self::Product(a, b) => Self::Product(go(a)?, go(b)?),
            Self::Scale(n, x) => Self::Scale(*n, go(x)?),
            Self::Quotient(x, n) => Self::Quotient(go(x)?, *n),
            Self::Remainder(x, n) => Self::Remainder(go(x)?, *n),
        })
    }
    fn children(&self) -> impl Iterator<Item = &Dim> {
        match self {
            Self::Add(a, b) | Self::Product(a, b) => [Some(&**a), Some(&**b)],
            Self::Scale(_, x) | Self::Quotient(x, _) | Self::Remainder(x, _) => [Some(&**x), None],
            _ => [None, None],
        }
        .into_iter()
        .flatten()
    }
    pub(super) fn variables(&self) -> Result<BTreeSet<u64>> {
        let mut out = BTreeSet::new();
        let mut todo = vec![(self, 1)];
        while let Some((x, d)) = todo.pop() {
            if d > crate::MAX_TYPE_DEPTH {
                return Err(LIMIT);
            }
            if let Self::Length(k) = x {
                out.insert(*k);
            }
            todo.extend(x.children().map(|c| (c, d + 1)));
        }
        Ok(out)
    }
    // Keep each original product, including products inside sums or
    // quotients. A sum by itself is not an element count.
    pub(super) fn keep_products(&self, checks: &mut Checks) -> Result<()> {
        if matches!(self, Self::Scale(..) | Self::Product(..)) {
            return checks.shape(std::slice::from_ref(self));
        }
        for child in self.children() {
            child.keep_products(checks)?;
        }
        Ok(())
    }
    pub(super) fn negative(&self) -> bool {
        matches!(self,Self::Literal(n)|Self::Scale(n,_) if *n<0)
            || self.children().any(Self::negative)
    }
    fn bad_divisor(&self) -> bool {
        matches!(self,Self::Quotient(_,n)|Self::Remainder(_,n) if *n<=0)
            || self.children().any(Self::bad_divisor)
    }
    fn open_product(&self, bounded: &BTreeSet<u64>) -> Result<bool> {
        let Self::Product(a, b) = self else {
            return Ok(false);
        };
        let (x, y) = (a.variables()?, b.variables()?);
        Ok(!x.is_empty() && !y.is_empty() && (!x.is_subset(bounded) || !y.is_subset(bounded)))
    }
    fn products(&self, bounded: &BTreeSet<u64>, allowed: &[&Dim], whole: bool) -> Result<()> {
        if self.open_product(bounded)? {
            if whole {
                return Ok(());
            }
            for other in allowed {
                if self.compare(other)? == True {
                    return Ok(());
                }
            }
            return Err(SHAPE);
        }
        for x in self.children() {
            x.products(bounded, allowed, false)?
        }
        Ok(())
    }
    /// The element-count check also sees factors beside a zero axis.
    pub fn check_product(dims: &[Dim]) -> Result<()> {
        Self::check_product_indexed(dims).map_err(|(_, e)| e)
    }
    // Failure to evaluate a dimension belongs to that member. The final
    // range check belongs to the product as a whole.
    pub(crate) fn check_product_indexed(
        dims: &[Dim],
    ) -> std::result::Result<(), (Option<usize>, Refusal)> {
        let mut factors = vec![];
        for (i, d) in dims.iter().enumerate() {
            d.factors(1, &mut factors).map_err(|e| (Some(i), e))?;
        }
        Value::product(factors).map_err(|e| (None, e))?;
        Ok(())
    }
    // Flatten before normalising. A zero must not hide a different factor
    // from the size check in an enclosing product.
    fn factors(&self, depth: usize, out: &mut Vec<Value>) -> Result<()> {
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        match self {
            Self::Scale(n, x) => {
                out.push(Value::Number((*n).into()));
                x.factors(depth + 1, out)?;
            }
            Self::Product(a, b) => {
                a.factors(depth + 1, out)?;
                b.factors(depth + 1, out)?;
            }
            _ => out.push(self.value(depth)?),
        }
        Ok(())
    }
}
impl Comparison {
    fn and(self, b: Self) -> Self {
        match (self, b) {
            (False, _) | (_, False) => False,
            (True, True) => True,
            _ => Unknown,
        }
    }
}
impl Range {
    pub(super) fn keep_products(&self, checks: &mut Checks) -> Result<()> {
        for d in self.ends() {
            d.keep_products(checks)?;
        }
        Ok(())
    }
    pub(super) fn ends(&self) -> Vec<&Dim> {
        std::iter::once(&self.low).chain(&self.high).collect()
    }
    pub(super) fn check(&self) -> Result<()> {
        if let Some(high) = &self.high
            && self.low.value(1)?.le(&high.value(1)?) == False
        {
            return Err(EMPTY);
        }
        Ok(())
    }
    pub(super) fn replace(&self, f: &impl Fn(u64) -> Result<Dim>) -> Result<Self> {
        Ok(Self {
            low: self.low.replace(f, 1)?,
            high: self.high.as_ref().map(|x| x.replace(f, 1)).transpose()?,
        })
    }
}
impl Constraint {
    fn sides(&self) -> Vec<&Dim> {
        match self {
            Self::Equal(a, b)
            | Self::Conditioned {
                left: a, right: b, ..
            } => vec![a, b],
            Self::Divisible(x, _) => vec![x],
            Self::Within(x, r) => {
                let mut v = vec![x];
                v.extend(r.ends());
                v
            }
        }
    }
    pub(super) fn replace(&self, f: &impl Fn(u64) -> Result<Dim>, depth: usize) -> Result<Self> {
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        let go = |x: &Dim| x.replace(f, 1);
        Ok(match self {
            Self::Equal(a, b) => Self::Equal(go(a)?, go(b)?),
            Self::Divisible(a, n) => Self::Divisible(go(a)?, *n),
            Self::Within(a, r) => Self::Within(go(a)?, r.replace(f)?),
            Self::Conditioned {
                left,
                right,
                premises,
            } => Self::Conditioned {
                left: go(left)?,
                right: go(right)?,
                premises: premises
                    .iter()
                    .map(|p| p.replace(f, depth + 1))
                    .collect::<Result<_>>()?,
            },
        })
    }
    pub(super) fn keep_products(&self, checks: &mut Checks) -> Result<()> {
        for d in self.sides() {
            d.keep_products(checks)?;
        }
        if let Self::Conditioned { premises, .. } = self {
            for p in premises {
                p.keep_products(checks)?;
            }
        }
        Ok(())
    }
    pub fn compare(&self) -> Result<Comparison> {
        self.answer(1)
    }
    fn answer(&self, depth: usize) -> Result<Comparison> {
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        Ok(match self {
            Self::Equal(a, b) => a.compare(b)?,
            Self::Divisible(x, d) => {
                if *d <= 0 {
                    return Err(SHAPE);
                }
                match x.value(1)? {
                    Value::Number(n) => {
                        if n % i128::from(*d) == 0 {
                            True
                        } else {
                            False
                        }
                    }
                    _ => Unknown,
                }
            }
            Self::Within(x, r) => {
                let x = x.value(1)?;
                let lo = r.low.value(1)?.le(&x);
                let hi = r
                    .high
                    .as_ref()
                    .map(|h| Ok(x.le(&h.value(1)?)))
                    .transpose()?
                    .unwrap_or(True);
                r.check()?;
                lo.and(hi)
            }
            Self::Conditioned {
                left,
                right,
                premises,
            } => {
                let mut ok = True;
                for p in premises {
                    ok = ok.and(p.answer(depth + 1)?);
                }
                match (ok, left.compare(right)?) {
                    (False, _) | (_, True) => True,
                    (True, False) => False,
                    _ => Unknown,
                }
            }
        })
    }
    pub(super) fn enforce(&self, lengths: &[i64], fault: Fault) -> std::result::Result<(), Stop> {
        match self.holds(lengths) {
            Ok(true) => Ok(()),
            Err(e) if e == LARGE || e == LIMIT => Err(Stop::Limit),
            _ => Err(Stop::Fault(fault)),
        }
    }
    pub fn holds(&self, lengths: &[i64]) -> Result<bool> {
        let c = self.replace(
            &|k| {
                let &n = lengths.get(index(k)?).ok_or(UNBOUND)?;
                if n < 0 {
                    return Err(SHAPE);
                }
                Ok(Dim::Literal(n))
            },
            1,
        )?;
        Ok(c.compare()? == True)
    }
}
impl Scope {
    // Propagate finite upper bounds. A cycle without a seed never enters the queue.
    pub(super) fn bounded(&self, entry: &[Constraint]) -> Result<BTreeSet<u64>> {
        let mut edges = Vec::new();
        for (i, l) in self.lengths.iter().enumerate() {
            if let Length::Open(Some(r)) | Length::Fresh(r) = l
                && let Some(h) = &r.high
            {
                edges.push((i as u64, h))
            }
        }
        for c in &self.constraints {
            if let Constraint::Within(Dim::Length(k), Range { high: Some(h), .. }) = c {
                edges.push((*k, h))
            }
        }
        for c in self.constraints.iter().chain(entry) {
            if let Constraint::Equal(a, b) = c {
                for (x, y) in [(a, b), (b, a)] {
                    if let Dim::Length(k) = x {
                        edges.push((*k, y))
                    }
                }
            }
        }
        let mut waiting = std::collections::BTreeMap::<_, Vec<usize>>::new();
        let mut pending = vec![];
        let mut ready = VecDeque::new();
        for (i, (k, h)) in edges.iter().enumerate() {
            let vars = h.variables()?;
            pending.push(vars.len());
            if vars.is_empty() {
                ready.push_back(*k)
            }
            for v in vars {
                waiting.entry(v).or_default().push(i)
            }
        }
        let mut done = BTreeSet::new();
        while let Some(k) = ready.pop_front() {
            if !done.insert(k) {
                continue;
            }
            for i in waiting.remove(&k).unwrap_or_default() {
                pending[i] -= 1;
                if pending[i] == 0 {
                    ready.push_back(edges[i].0)
                }
            }
        }
        Ok(done)
    }
    fn references(&self, dims: &[&Dim], entry: bool) -> Result<()> {
        let mut fresh = None;
        for x in dims {
            for k in x.variables()? {
                let length = self
                    .lengths
                    .get(index(k)?)
                    .ok_or_else(|| DANGLING.at(k, &[]))?;
                if entry && matches!(length, Length::Fresh(_)) {
                    // A dangling reference anywhere in this check takes priority.
                    fresh.get_or_insert(k);
                }
            }
        }
        if let Some(k) = fresh {
            return Err(UNBOUND.at(k, &[]));
        }
        if dims.iter().any(|x| x.bad_divisor()) {
            return Err(SHAPE);
        }
        Ok(())
    }
    pub fn check_shape(&self, dims: &[Dim]) -> Result<()> {
        self.check_axes(dims, &[])
    }
    pub fn check_axes(&self, dims: &[Dim], entry: &[Constraint]) -> Result<()> {
        if dims.len() > 256 {
            return Err(LIMIT);
        }
        self.references(&dims.iter().collect::<Vec<_>>(), false)?;
        Dim::check_product(dims)?;
        let bounded = self.bounded(entry)?;
        let mut allowed = vec![];
        for c in &self.constraints {
            if let Constraint::Conditioned { left, right, .. } = c {
                for x in [left, right] {
                    if x.open_product(&bounded)? && x.value(1).is_ok() {
                        allowed.push(x)
                    }
                }
            }
        }
        for d in dims {
            d.products(&bounded, &allowed, false)?;
        }
        if dims.iter().any(|x| matches!(x,Dim::Literal(n) if *n<0)) {
            return Err(SHAPE);
        }
        Ok(())
    }
    /// Scope declarations may rely on entry bounds. The reader checks
    /// the predicates themselves at the interface, after starts and resets.
    pub(crate) fn validate_scope(&self, entry: &[Constraint]) -> Result<()> {
        self.validate_sets(entry, &[])
    }
    pub fn validate(&self, entry: &[Constraint]) -> Result<()> {
        self.validate_sets(entry, entry)
    }
    fn validate_sets(&self, entry: &[Constraint], predicates: &[Constraint]) -> Result<()> {
        if self.lengths.len() > 65536 || self.constraints.len() > 65536 || entry.len() > 65536 {
            return Err(LIMIT);
        }
        let bounded = self.bounded(entry)?;
        for l in &self.lengths {
            if let Length::Open(Some(r)) | Length::Fresh(r) = l {
                let ends = r.ends();
                self.references(&ends, matches!(l, Length::Open(_)))?;
                for d in &ends {
                    d.value(1)?;
                }
                for d in &ends {
                    d.products(&bounded, &[], false)?;
                }
                if ends.iter().any(|d| matches!(d,Dim::Literal(n) if *n<0)) {
                    return Err(SHAPE);
                }
                r.check()?;
                if matches!(l, Length::Open(_))
                    && r.high.as_ref() == Some(&r.low)
                    && !matches!(r.low, Dim::Literal(_))
                {
                    return Err(SPELLING);
                }
            }
        }
        for (set, given) in [(self.constraints.as_slice(), false), (predicates, true)] {
            for c in set {
                self.predicate(c, given, &bounded, 1)?;
            }
        }
        Ok(())
    }
    fn predicate(
        &self,
        c: &Constraint,
        given: bool,
        bounded: &BTreeSet<u64>,
        depth: usize,
    ) -> Result<()> {
        use Constraint::*;
        if depth > crate::MAX_TYPE_DEPTH {
            return Err(LIMIT);
        }
        if let Conditioned { premises, .. } = c {
            for p in premises {
                self.predicate(p, given, bounded, depth + 1)?;
            }
        }
        let dims = c.sides();
        self.references(&dims, given)?;
        if matches!(c,Divisible(_,n) if *n<1) {
            return Err(SHAPE);
        }
        for x in &dims {
            x.value(1)?;
        }
        let mut open = false;
        let mut closed = true;
        for x in &dims {
            x.products(bounded, &[], matches!(c, Conditioned { .. }))?;
            open |= x.open_product(bounded)?;
            closed &= x.variables()?.is_empty();
        }
        let single = matches!(
            c,
            Within(Dim::Length(_), _) | Equal(Dim::Length(_), _) | Equal(_, Dim::Length(_))
        );
        if single && dims.iter().any(|x| matches!(x,Dim::Literal(n) if *n<0)) {
            return Err(SHAPE);
        }
        if let Within(_, r) = c {
            r.check()?;
            if r.high.as_ref() == Some(&r.low) {
                return Err(SPELLING);
            }
        }
        if given
            && depth == 1
            && single
            && (matches!(c, Within(..)) || dims.iter().any(|x| matches!(x, Dim::Literal(_))))
        {
            return Err(SPELLING);
        }
        if let Conditioned { premises, .. } = c {
            if premises.is_empty() && !open {
                return Err(SPELLING);
            }
        } else if closed {
            return Err(if c.compare()? == False {
                SHAPE
            } else {
                SPELLING
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scope_uses_entry_bounds_but_reports_bad_starts_before_bad_predicates() {
        use Dim::{Length as Var, Literal, Product};
        let scope = Scope {
            lengths: vec![
                Length::Open(None),
                Length::Open(Some(Range {
                    low: Literal(0),
                    high: Some(Literal(4)),
                })),
            ],
            constraints: vec![Constraint::Divisible(
                Product(Box::new(Var(0)), Box::new(Var(1))),
                2,
            )],
        };
        let entry = [
            Constraint::Equal(Var(0), Var(1)),
            Constraint::Divisible(Var(0), 0),
        ];
        // The reader checks starts between the scope and the interface.
        let region = |starts: Result<()>| {
            scope.validate_scope(&entry)?;
            starts?;
            scope.validate(&entry)
        };
        assert_eq!(scope.validate_scope(&[]), Err(SHAPE));
        assert_eq!(scope.validate(&entry[..1]), Ok(()));
        assert_eq!(region(Err(STATE)), Err(STATE));
        assert_eq!(region(Ok(())), Err(SHAPE));
    }
}
