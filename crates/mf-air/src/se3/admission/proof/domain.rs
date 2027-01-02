use super::*;

// Reserve independent address ranges so that shrinking an earlier list or
// group never moves a later coordinate to a different box.
pub(super) const SETTINGS: u64 = 1 << 48;
const LENGTHS: u64 = 2 << 48;
pub(super) const INPUTS: u64 = 3 << 48;
pub(super) const OUTPUTS: u64 = 4 << 48;

pub(super) fn limits(d: DType) -> Span {
    match d {
        DType::Bool => Span(0, 1),
        DType::I8 | DType::I16 | DType::I32 | DType::I64 => {
            let top = 1i128 << (d.bits() - 1);
            Span(-top, top - 1)
        }
        _ => Span(0, (1i128 << d.bits()) - 1),
    }
}
// Bounds are integral. For a finite interval on one side of zero,
// round its smaller magnitude up to the dtype's next representable integer.
fn has_number(dtype: DType, low: Option<i64>, high: Option<i64>) -> bool {
    if !dtype.floating() {
        let Span(a, b) = limits(dtype);
        return a.max(low.unwrap_or(i64::MIN).into()) <= high.map_or(b, |n| b.min(n.into()));
    }
    if matches!(dtype, DType::F8E4M3 | DType::F8E5M2) {
        // Use the setting reader's own rule for these description-only formats.
        return (0..=255).any(|byte| {
            settings::matches(
                &SettingType::Number(dtype, low, high),
                &Setting::Number(dtype, vec![byte]),
            )
        });
    }
    let (Some(lo), Some(hi)) = (low, high) else {
        // With one bound there is always an infinity on the allowed side.
        return true;
    };
    if lo > hi {
        return false;
    }
    if lo <= 0 && hi >= 0 {
        return true;
    }
    let (a, b) = if lo > 0 {
        (lo as u64, hi as u64)
    } else {
        (hi.unsigned_abs(), lo.unsigned_abs())
    };
    let precision = match dtype {
        DType::F16 if a > 65504 => return false,
        DType::F16 => 11,
        DType::BF16 => 8,
        DType::F32 => 24,
        DType::F64 => 53,
        _ => unreachable!(),
    };
    let shift = (64 - a.leading_zeros()).saturating_sub(precision);
    a.next_multiple_of(1 << shift) <= b
}
impl Run<'_> {
    fn coordinate(&mut self, key: u64, initial: Span, pick: i128) -> Step<Value> {
        self.charge()?;
        if initial.0 > initial.1 {
            return Err(Stop::Excluded);
        }
        let s = *self.bounds.get(&key).unwrap_or(&initial);
        let (s, d) = if self.replay {
            (Span::point(pick.clamp(s.0, s.1)), NONE)
        } else if s.single() {
            (s, NONE)
        } else {
            (s, Dependency(key, s))
        };
        self.first = self.first.or(d);
        Ok(self.num(s, d))
    }
    fn sequence(&mut self, key: u64, axis: bool, range: Span) -> Step<Value> {
        let limit = wire::limit_named(if axis { "axes" } else { "setting_items" });
        let n = self.coordinate(key, Span(0, limit.into()), i128::from(axis))?;
        let mut d = n.dep;
        let mut entries = vec![];
        for i in 0..n.span().1 as u64 {
            let v = self.coordinate(key + 1 + i, range, if axis { 2 } else { range.0 })?;
            d = d.or(v.dep);
            entries.push(v);
        }
        Ok(self.value(Kind::List(n.span(), entries.into(), axis), d))
    }
    pub(super) fn settings(&mut self, p: &Plan) -> Step<()> {
        for (i, s) in p.sig.settings.iter().enumerate() {
            self.charge()?;
            let mut key = SETTINGS + ((i as u64) << 16);
            if p.optional.contains(&i) {
                let present = match *s {
                    SettingType::Number(d, lo, hi) => has_number(d, lo, hi),
                    _ => true,
                };
                let presence = self.coordinate(key, Span(0, i128::from(present)), 0)?;
                // Optional slots cannot occur in expressions. Only a length
                // supplying the signature can be required by another check.
                if !matches!(s, SettingType::Length(_)) || presence.span().1 == 0 {
                    if matches!(s, SettingType::Length(_)) {
                        self.absent.insert(i);
                    }
                    self.settings.push(presence);
                    continue;
                }
                key += 1;
            }
            let value = match *s {
                // Section 5.4: a setting can precede its source in binding order.
                SettingType::Length(k) => match self.length_settings.get(&k) {
                    Some(v) => v.clone(),
                    None => {
                        let v = self.coordinate(key, AXIS, 2)?;
                        self.length_settings.insert(k, v.clone());
                        v
                    }
                },
                SettingType::Number(d, lo, hi) if !d.floating() => {
                    let Span(mut a, mut b) = limits(d);
                    if let Some(n) = lo {
                        a = a.max(n.into())
                    }
                    if let Some(n) = hi {
                        b = b.min(n.into())
                    }
                    if p.split && i == 0 {
                        a = 1;
                        b = wire::limit_named("split")
                            .min(wire::limit_named("results"))
                            .into()
                    }
                    let n = self.coordinate(key, Span(a, b), a)?;
                    if d == DType::Bool {
                        self.value(
                            Kind::Truth(n.span().single().then(|| n.span().0 == 1)),
                            n.dep,
                        )
                    } else {
                        n
                    }
                }
                SettingType::Number(d, lo, hi) if !has_number(d, lo, hi) => {
                    return Err(Stop::Excluded);
                }
                SettingType::Numbers(d) if !d.floating() => {
                    if d == DType::U64 {
                        self.wide.insert(i);
                    }
                    self.sequence(key, false, limits(d))?
                }
                SettingType::Axes => {
                    let list = self.sequence(key, false, Span(0, 255))?;
                    if list.dep.0 == NONE.0 {
                        let mut seen = BTreeSet::new();
                        for item in list.items(&self.cursor)? {
                            self.charge()?;
                            if !seen.insert(item.fixed(&self.cursor)?) {
                                return Err(Stop::Excluded);
                            }
                        }
                    }
                    list
                }
                _ => self.int(0),
            };
            self.settings.push(value);
        }
        Ok(())
    }
    fn dimension(&mut self, dim: &Dim) -> Step<Value> {
        self.charge()?;
        use Dim::*;
        let result = match dim {
            Length(i) => return Ok(self.lengths[*i as usize].clone()),
            Literal(n) => self.int((*n).into()),
            Add(a, b) => {
                let (x, y) = (self.dimension(a)?, self.dimension(b)?);
                let (a, b) = (x.span(), y.span());
                self.num(Span(a.0 + b.0, a.1 + b.1), x.dep.or(y.dep))
            }
            Product(a, b) => {
                let (x, y) = (self.dimension(a)?, self.dimension(b)?);
                self.product([&x, &y], x.dep.or(y.dep))?
            }
            Scale(k, x) => {
                let a = self.int((*k).into());
                let b = self.dimension(x)?;
                self.product([&a, &b], b.dep)?
            }
            Quotient(x, k) | Remainder(x, k) => {
                let v = self.dimension(x)?;
                let n = v.fixed(&self.cursor)?;
                let k = i128::from(*k);
                let n = if matches!(dim, Quotient(..)) {
                    n.div_euclid(k)
                } else {
                    n.rem_euclid(k)
                };
                self.num(Span::point(n), v.dep)
            }
        };
        self.fit(&result, Span(MIN, MAX))?;
        Ok(result)
    }
    pub(super) fn fit(&self, v: &Value, allowed: Span) -> Step<()> {
        let s = v.span();
        if s.1 < allowed.0 || s.0 > allowed.1 {
            return Err(Stop::Excluded);
        }
        v.within(allowed, self.cursor.invalid("fit"))
    }
    fn shape(&mut self, ty: &Type, key: &mut u64, seen: &mut [usize]) -> Step<Value> {
        match ty {
            Type::Shaped(_) => {
                let shape = self.sequence(*key, true, AXIS)?;
                *key += 512;
                if self.replay {
                    self.product(shape.items(&self.cursor)?, shape.dep)?;
                }
                Ok(shape)
            }
            Type::Tensor(_, axes) => {
                let mut values = vec![];
                for axis in axes {
                    let v = self.dimension(&axis.dim)?;
                    self.fit(&v, AXIS)?;
                    if let Dim::Length(i) = axis.dim {
                        let n = &mut seen[i as usize];
                        for _ in 0..=*n {
                            self.charge()?;
                        }
                        *n += 1;
                    }
                    values.push(v)
                }
                let mut shape = self.list(values, NONE);
                if let Kind::List(_, _, input) = &mut shape.kind {
                    *input = true;
                }
                self.product(shape.items(&self.cursor)?, shape.dep)?;
                Ok(shape)
            }
            Type::State(t) | Type::Set(t) | Type::Distribution(t) => self.shape(t, key, seen),
            Type::Tuple(ts) => {
                for t in ts {
                    self.shape(t, key, seen)?;
                }
                Ok(self.list(vec![], NONE))
            }
            _ => Ok(self.list(vec![], NONE)),
        }
    }
    fn ports(&mut self, sig: &Signature, copies: usize) -> Step<()> {
        let mut seen = vec![0; sig.lengths.len()];
        let mut key = INPUTS;
        for (i, r) in sig.operands.iter().enumerate() {
            match r {
                OperandRule::One(p) => {
                    self.charge()?;
                    let shape = self.shape(&p.ty, &mut key, &mut seen)?;
                    self.operands.push(shape);
                }
                OperandRule::Group(k) => self.group(key, *k, i, "ports")?,
            }
        }
        key = OUTPUTS;
        for (i, r) in sig.results.iter().enumerate() {
            match r {
                ResultRule::One(p) | ResultRule::Repeat(p, _) => {
                    for _ in 0..copies {
                        self.charge()?;
                        let shape = self.shape(&p.ty, &mut key, &mut seen)?;
                        self.results.push(shape);
                    }
                }
                ResultRule::Group(k) => self.group(key, *k, i, "results")?,
            }
        }
        Ok(())
    }
    fn group(&mut self, key: u64, min: u64, prior: usize, limit: &str) -> Step<()> {
        let n = self.coordinate(
            key,
            Span(
                min.into(),
                i128::from(wire::limit_named(limit)) - prior as i128,
            ),
            min.into(),
        )?;
        for _ in 0..n.fixed(&self.cursor)? {
            self.charge()?;
        }
        Ok(())
    }
    pub(super) fn prefix(&mut self, p: &Plan) -> Step<Option<Value>> {
        let sig = p.sig;
        for (i, var) in sig.elements.iter().enumerate() {
            self.coordinate(i as u64, Span(0, var.domain.len() as i128 - 1), 0)?;
        }
        self.settings(p)?;
        let n = self
            .repeat_count(p, true)?
            .map(|x| x.span().0 as usize)
            .unwrap_or(1);
        let rounds = self.emit_count(p, true)?;
        for (i, sources) in sig.lengths.iter().enumerate() {
            self.charge()?;
            let source = &sources[0];
            if let Source::Setting(k) = source
                && self.absent.contains(&(*k as usize))
            {
                return Err(Stop::Excluded);
            }
            let v = if let Some(v) = self.length_settings.get(&(i as u64)) {
                v.clone()
            } else {
                self.coordinate(LENGTHS + i as u64, AXIS, 2)?
            };
            self.lengths.push(v.clone());
            if let Source::Fresh(Fresh::Builtin { range, .. }) = source {
                let bounds = self.range(range)?;
                self.charge()?;
                self.empty(&bounds)?;
                self.member(&v, &bounds)?.require(&self.cursor)?;
            }
        }
        self.ports(sig, n)?;
        for c in &sig.constraints {
            let pred = self.predicate(c)?;
            self.second(c, &pred)?;
            self.truth_test(&pred)?.require(&self.cursor)?;
        }
        Ok(rounds)
    }
}

struct RangeValues(Value, Option<Value>);
enum Predicate {
    Equal(Value, Value, Vec<Predicate>),
    Divisible(Value, i64),
    Within(Value, RangeValues),
}
#[derive(Clone, Copy, Debug)]
enum Answer {
    True,
    False,
    Unknown(Dependency),
}
use Answer::*;
impl Answer {
    fn require(self, cursor: &Cursor) -> Step<()> {
        match self {
            True => Ok(()),
            False => Err(Stop::Excluded),
            Unknown(d) => Err(Stop::Check(d, cursor.invalid("predicate"))),
        }
    }
}
impl Run<'_> {
    fn le(&mut self, x: &Value, y: &Value) -> Step<Answer> {
        self.charge()?;
        Ok(if x.id == y.id || x.span().1 <= y.span().0 {
            True
        } else if x.span().0 > y.span().1 {
            False
        } else {
            Unknown(x.dep.or(y.dep))
        })
    }
    fn range(&mut self, r: &Range) -> Step<RangeValues> {
        self.charge()?;
        Ok(RangeValues(
            self.dimension(&r.low)?,
            r.high.as_ref().map(|x| self.dimension(x)).transpose()?,
        ))
    }
    fn empty(&mut self, r: &RangeValues) -> Step<()> {
        if let Some(high) = &r.1 {
            self.le(&r.0, high)?.require(&self.cursor)?
        }
        Ok(())
    }
    fn member(&mut self, v: &Value, r: &RangeValues) -> Step<Answer> {
        let lo = self.le(&r.0, v).map_err(|s| s.at_bound(Bound::Lower))?;
        if matches!(lo, False) {
            return Ok(False);
        }
        let Some(high) = &r.1 else { return Ok(lo) };
        Ok(
            match self.le(v, high).map_err(|s| s.at_bound(Bound::Upper))? {
                False => False,
                hi if matches!(lo, True) => hi,
                _ => lo,
            },
        )
    }
    fn predicate(&mut self, c: &Constraint) -> Step<Predicate> {
        self.charge()?;
        use Constraint::*;
        Ok(match c {
            Equal(a, b) => Predicate::Equal(self.dimension(a)?, self.dimension(b)?, vec![]),
            Divisible(a, k) => Predicate::Divisible(self.dimension(a)?, *k),
            Within(v, r) => Predicate::Within(self.dimension(v)?, self.range(r)?),
            Conditioned {
                left,
                right,
                premises,
            } => Predicate::Equal(
                self.dimension(left)?,
                self.dimension(right)?,
                premises
                    .iter()
                    .map(|p| self.predicate(p))
                    .collect::<Step<_>>()?,
            ),
        })
    }
    fn revisit(&mut self, d: &Dim) -> Step<()> {
        self.charge()?;
        match d {
            Dim::Product(a, b) | Dim::Add(a, b) => {
                self.revisit(a)?;
                self.revisit(b)
            }
            Dim::Scale(_, x) | Dim::Quotient(x, _) | Dim::Remainder(x, _) => self.revisit(x),
            _ => Ok(()),
        }
    }
    fn second(&mut self, c: &Constraint, p: &Predicate) -> Step<()> {
        self.charge()?;
        use Constraint::*;
        match (c, p) {
            (Within(a, r), Predicate::Within(_, values)) => {
                self.revisit(a)?;
                self.charge()?;
                self.revisit(&r.low)?;
                if let Some(h) = &r.high {
                    self.revisit(h)?
                }
                self.empty(values)?
            }
            (Divisible(a, _), _) => self.revisit(a)?,
            (Equal(a, b), _) => {
                self.revisit(a)?;
                self.revisit(b)?;
            }
            (
                Conditioned {
                    left,
                    right,
                    premises,
                },
                Predicate::Equal(_, _, children),
            ) => {
                self.revisit(left)?;
                self.revisit(right)?;
                for (c, p) in premises.iter().zip(children) {
                    self.second(c, p)?
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }
    fn truth_test(&mut self, p: &Predicate) -> Step<Answer> {
        self.charge()?;
        Ok(match p {
            Predicate::Within(v, r) => self.member(v, r)?,
            Predicate::Divisible(v, k) => {
                if !v.span().single() {
                    Unknown(v.dep)
                } else if v.span().0 % i128::from(*k) == 0 {
                    True
                } else {
                    False
                }
            }
            Predicate::Equal(x, y, premises) => {
                let mut first = None;
                for premise in premises {
                    match self.truth_test(premise)? {
                        False => return Ok(True),
                        Unknown(d) if first.is_none() => first = Some(d),
                        _ => (),
                    }
                }
                match self.equal(x, y)? {
                    Some(true) => True,
                    eq => match first {
                        Some(d) => Unknown(d),
                        None if eq.is_none() => Unknown(x.dep.or(y.dep)),
                        _ => False,
                    },
                }
            }
        })
    }
}

#[cfg(test)]
pub(super) fn vector(c: &super::tests::vectors::Case) -> String {
    use super::tests::vectors::{array, get, stopped};
    let start = get(c, "start").parse().unwrap_or(0);
    let mut m = Meter {
        cap: wire::limit_named("proof_steps"),
        used: start,
    };
    let b = Bounds::new();
    let mut r = Run::new(&mut m, &b, get(c, "mode") == "replay");
    let result = if c["test"] == "constraint truth" {
        let s = Span(0, 3);
        r.lengths = vec![r.num(s, Dependency(0, s)), r.num(s, Dependency(1, s))];
        let premise = super::tests::vectors::cases::condition(array(c["premises"])[0]);
        let mut premises = vec![premise];
        if array(c["premises"]).len() == 2 {
            premises.push(Constraint::Equal(Dim::Literal(0), Dim::Literal(1)))
        }
        let x = Constraint::Conditioned {
            left: Dim::Literal(0),
            right: Dim::Literal(1),
            premises,
        };
        let pred = r.predicate(&x).unwrap();
        r.second(&x, &pred).unwrap();
        r.truth_test(&pred)
    } else {
        let low = r.int(c["low"].parse().unwrap());
        let high = c["high"].parse().ok().map(|x| r.int(x));
        let range = RangeValues(low, high);
        let value = if c["test"] == "range emptiness" {
            r.empty(&range).map(|_| False)
        } else {
            let v = if c["N"].starts_with('[') {
                let s = Span(2, 4);
                r.num(s, Dependency(0, s))
            } else {
                r.int(c["N"].parse().unwrap())
            };
            r.member(&v, &range)
        };
        if let Err(Stop::Exhausted(bound)) = &value {
            let place = match bound {
                Some(Bound::Lower) => "lower",
                Some(Bound::Upper) => "upper",
                None => panic!("no membership bound"),
            };
            assert_eq!(place, c["place"]);
        }
        assert_eq!(m.used - start, c["pairs"].parse::<u64>().unwrap());
        value
    };
    match result {
        Ok(True) => "true".into(),
        Ok(False) => "false".into(),
        Ok(Unknown(_)) => "unknown".into(),
        Err(e) => stopped::<()>(Err(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn membership_charges_only_reached_tests() {
        for replay in [true, false] {
            for n in [2, 3, 6] {
                for cap in [1, 2] {
                    let mut meter = Meter { used: 0, cap };
                    let bounds = Bounds::new();
                    let mut run = Run::new(&mut meter, &bounds, replay);
                    let range = RangeValues(run.int(3), Some(run.int(5)));
                    let value = run.int(n);
                    let answer = run.member(&value, &range);
                    if n > 2 && cap == 1 {
                        assert!(matches!(answer, Err(Stop::Exhausted(_))))
                    } else {
                        assert_eq!(matches!(answer, Ok(True)), n == 3)
                    }
                    assert_eq!(meter.used, if n == 2 { 1 } else { cap });
                }
            }
        }
        for high in [true, false] {
            let bounds = Bounds::new();
            let mut meter = Meter { used: 0, cap: 3 };
            let mut run = Run::new(&mut meter, &bounds, false);
            let range = RangeValues(run.int(3), high.then(|| run.int(5)));
            let v = run.num(Span(2, 4), Dependency(0, Span(2, 4)));
            run.empty(&range).unwrap();
            assert_eq!(run.meter.used, u64::from(high));
            assert!(matches!(run.member(&v, &range), Ok(Unknown(_))));
            assert_eq!(meter.used, if high { 3 } else { 1 });
        }
    }
    #[test]
    fn later_false_comparisons_discard_earlier_unknowns() {
        let mut meter = Meter { cap: 100, used: 0 };
        let bounds = Bounds::new();
        let mut r = Run::new(&mut meter, &bounds, false);
        let x = r.num(Span(0, 3), Dependency(0, Span(0, 3)));
        let a = r.int(1);
        let b = r.int(2);
        for decisive in [false, true] {
            let mut premises = vec![Predicate::Equal(x.clone(), a.clone(), vec![])];
            let mut left = vec![x.clone()];
            let mut right = vec![a.clone()];
            if decisive {
                premises.push(Predicate::Equal(a.clone(), b.clone(), vec![]));
                left.push(a.clone());
                right.push(b.clone());
            }
            let pred = Predicate::Equal(a.clone(), b.clone(), premises);
            assert_eq!(matches!(r.truth_test(&pred), Ok(True)), decisive);
            let (l, h) = (r.list(left, NONE), r.list(right, NONE));
            assert_eq!(r.equal(&l, &h).unwrap(), decisive.then_some(false));
        }
    }
}
