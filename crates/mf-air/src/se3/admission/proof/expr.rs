use super::*;

impl Run<'_> {
    fn read_setting(&mut self, i: usize) -> Step<Value> {
        let v = self.settings[i].clone();
        if self.wide.contains(&i) {
            for x in v.items()? {
                self.charge()?;
                x.within(AXIS, error("RuleItemOverflow", "setting item"))?;
            }
        } else if matches!(v.kind, Kind::Number(_)) {
            v.within(Span(MIN, MAX), error("RuleSettingOverflow", "setting"))?;
        }
        Ok(v)
    }
    fn append(&mut self, v: &mut Vec<Value>, item: Value, d: Dependency) -> Step<()> {
        self.charge()?;
        d.check(v.len() < wire::limit_named("rule_items") as usize, limit())?;
        v.push(item);
        Ok(())
    }
    pub(super) fn eval(&mut self, e: &Expr) -> Step<Value> {
        use Expr::*;
        self.charge()?;
        Ok(match e {
            Int(n) => self.int(i128::from(*n)),
            Setting(i) => self.read_setting(*i as usize)?,
            Shape(i) => self.operands[*i as usize].clone(),
            Declared => self.results[0].clone(),
            Local(i) => self.locals[*i as usize].clone(),
            List(_, xs) => {
                let mut values = vec![];
                for x in xs {
                    let item = self.eval(x)?;
                    self.append(&mut values, item, NONE)?;
                }
                self.list(values, NONE)
            }
            Range(x) => {
                let v = self.eval(x)?;
                v.within(AXIS, error("NegativeRangeEnd", "range end"))?;
                v.within(
                    Span(0, i128::from(wire::limit_named("rule_items"))),
                    limit(),
                )?;
                let mut values = vec![];
                for i in 0..v.fixed()? {
                    let item = self.int(i);
                    self.append(&mut values, item, v.dep)?;
                }
                self.list(values, v.dep)
            }
            Each(l, b) | Keep(l, b) => self.iterate(l, b, matches!(e, Keep(..)))?,
            Choose(c, x, y) => {
                let test = self.eval(c)?;
                let mut value = self.eval(if test.decide()? { x } else { y })?;
                value.dep = test.dep.or(value.dep);
                value
            }
            And(x, y) | Or(x, y) => {
                let a = self.eval(x)?;
                if a.decide()? == matches!(e, And(..)) {
                    let b = self.eval(y)?;
                    self.value(Kind::Truth(b.truth()), a.dep.or(b.dep))
                } else {
                    self.value(Kind::Truth(a.truth()), a.dep)
                }
            }
            Not(x) => {
                let a = self.eval(x)?;
                self.value(Kind::Truth(a.truth().map(|b| !b)), a.dep)
            }
            Bits(x, i, n) => self.bits(x, i, n)?,
            Count(l) | Product(l) | Permutation(l) => {
                let a = self.eval(l)?;
                match e {
                    Count(_) => self.num(a.len(), a.dep),
                    Product(_) => self.product(a.items()?, a.dep)?,
                    _ => self.permutation(&a)?,
                }
            }
            At(x, y)
            | Stride(x, y)
            | Find(x, y)
            | Equal(x, y)
            | Less(x, y)
            | Add(x, y)
            | Sub(x, y)
            | Mul(x, y)
            | Mod(x, y)
            | Power(x, y)
            | Digit(x, y) => {
                let a = self.eval(x)?;
                let b = self.eval(y)?;
                self.binary(e, a, b)?
            }
        })
    }
    fn iterate(&mut self, source: &Expr, body: &Expr, keep: bool) -> Step<Value> {
        let list = self.eval(source)?;
        let mut dep = list.dep;
        let mut out = vec![];
        for item in list.items()? {
            self.charge()?;
            self.locals.push(item.clone());
            let v = self.eval(body)?;
            self.locals.pop();
            dep = dep.or(v.dep);
            if !keep {
                self.append(&mut out, v, dep)?
            } else if v.decide()? {
                self.append(&mut out, item.clone(), dep)?
            }
        }
        Ok(self.list(out, dep))
    }
    fn permutation(&mut self, a: &Value) -> Step<Value> {
        let items = a.items()?;
        let mut seen = BTreeSet::new();
        for item in items {
            self.charge()?;
            let v = item.fixed()?;
            if v < 0 || v >= items.len() as i128 || !seen.insert(v) {
                return Ok(self.value(Kind::Truth(Some(false)), a.dep));
            }
        }
        Ok(self.value(Kind::Truth(Some(true)), a.dep))
    }
    fn bits(&mut self, x: &Expr, i: &Expr, n: &Expr) -> Step<Value> {
        let field = self.eval(x)?;
        let at = self.eval(i)?;
        let width = self.eval(n)?;
        let (x, i, n) = (field.fixed()?, at.fixed()?, width.fixed()?);
        field
            .dep
            .check(x >= 0, error("NegativeBitField", "bits field"))?;
        at.dep
            .check(i >= 0, error("NegativeBitStart", "bits start"))?;
        width
            .dep
            .check(n >= 0, error("NegativeBitCount", "bits count"))?;
        at.dep
            .check(i < 64, error("BitStartOutside", "bits start"))?;
        let d = at.dep.or(width.dep);
        d.check(n <= 64 - i, error("BitCountOutside", "bits count"))?;
        Ok(self.num(Span::point((x >> i) & ((1i128 << n) - 1)), field.dep.or(d)))
    }
    fn binary(&mut self, e: &Expr, a: Value, b: Value) -> Step<Value> {
        use Expr::*;
        let d = a.dep.or(b.dep);
        Ok(match e {
            At(..) | Stride(..) => {
                let items = a.items()?;
                let i = b.fixed()?;
                let stride = matches!(e, Stride(..));
                d.check(
                    i >= 0 && i < items.len() as i128,
                    if stride {
                        error("StrideIndexOutside", "stride index")
                    } else {
                        error("RuleIndexOutside", "at index")
                    },
                )?;
                if stride {
                    self.product(&items[i as usize + 1..], d)?
                } else {
                    items[i as usize].clone()
                }
            }
            Find(..) => {
                for (i, v) in a.items()?.iter().enumerate() {
                    match self.equal(v, &b)? {
                        Some(true) => return Ok(self.num(Span::point(i as i128), d)),
                        Some(false) => (),
                        None => return Err(Stop::Check(v.dep.or(b.dep), invalid())),
                    }
                }
                return Err(Stop::Check(d, error("RuleValueNotFound", "find")));
            }
            Equal(..) => {
                let eq = self.equal(&a, &b)?;
                self.value(Kind::Truth(eq), d)
            }
            Less(..) => {
                self.charge()?;
                let (x, y) = (a.span(), b.span());
                let t = if x.1 < y.0 {
                    Some(true)
                } else if x.0 >= y.1 {
                    Some(false)
                } else {
                    None
                };
                self.value(Kind::Truth(t), d)
            }
            Digit(..) => {
                a.within(AXIS, error("NegativeDigitExtent", "digit extent"))?;
                b.within(AXIS, error("NegativeDigitStep", "digit step"))?;
                self.value(Kind::Digit(Rc::new([a, b])), d)
            }
            Add(..) | Sub(..) => {
                let (x, y) = (a.span(), b.span());
                let (s, err) = if matches!(e, Add(..)) {
                    (Span(x.0 + y.0, x.1 + y.1), error("RuleAddOverflow", "add"))
                } else {
                    (
                        Span(x.0 - y.1, x.1 - y.0),
                        error("RuleSubtractOverflow", "sub"),
                    )
                };
                d.check(s.0 >= MIN && s.1 <= MAX, err)?;
                self.num(s, d)
            }
            Mul(..) => self.product([&a, &b], d)?,
            Mod(..) => {
                let (x, y) = (a.fixed()?, b.fixed()?);
                b.dep
                    .check(y > 0, error("RuleDivisorInvalid", "mod divisor"))?;
                self.num(Span::point(x.rem_euclid(y)), d)
            }
            Power(..) => {
                let (x, y) = (a.fixed()? as i64, b.fixed()?);
                b.dep
                    .check(y >= 0, error("NegativeExponent", "power exponent"))?;
                let power = match x {
                    -1 if y % 2 == 0 => 1,
                    -1..=1 if y > 0 => x,
                    _ => u32::try_from(y)
                        .ok()
                        .and_then(|y| x.checked_pow(y))
                        .ok_or(Stop::Check(d, error("RulePowerOverflow", "power result")))?,
                };
                self.num(Span::point(i128::from(power)), d)
            }
            _ => unreachable!(),
        })
    }
}
