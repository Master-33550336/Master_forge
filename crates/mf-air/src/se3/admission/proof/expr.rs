use super::*;

impl Run<'_> {
    fn read_setting(&mut self, i: usize) -> Step<Value> {
        let v = self.settings[i].clone();
        if self.wide.contains(&i) {
            for (i, x) in v.items(&self.cursor)?.iter().enumerate() {
                self.charge()?;
                self.cursor.enter(RuleSite::Member(i));
                x.within(AXIS, self.cursor.error("RuleItemOverflow", "setting item"))?;
                self.cursor.leave();
            }
        } else if matches!(v.kind, Kind::Number(_)) {
            v.within(
                Span(MIN, MAX),
                self.cursor.error("RuleSettingOverflow", "setting"),
            )?;
        }
        Ok(v)
    }
    fn append(&mut self, v: &mut Vec<Value>, item: Value, d: Dependency) -> Step<()> {
        self.charge()?;
        if v.len() >= wire::limit_named("rule_items") as usize {
            self.cursor.enter(RuleSite::Member(v.len()));
            return Err(Stop::Check(d, self.cursor.limit("append")));
        }
        v.push(item);
        Ok(())
    }
    fn child(&mut self, e: &Expr, index: usize) -> Step<Value> {
        self.cursor.enter(RuleSite::Child(index));
        let value = self.eval(e);
        self.cursor.leave();
        value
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
                for (i, x) in xs.iter().enumerate() {
                    let item = self.child(x, i)?;
                    self.append(&mut values, item, NONE)?;
                }
                self.list(values, NONE)
            }
            Range(x) => {
                let v = self.child(x, 0)?;
                v.within(AXIS, self.cursor.error("NegativeRangeEnd", "range end"))?;
                v.within(
                    Span(0, i128::from(wire::limit_named("rule_items"))),
                    self.cursor.range_limit(),
                )?;
                let mut values = vec![];
                for i in 0..v.fixed(&self.cursor)? {
                    let item = self.int(i);
                    self.append(&mut values, item, v.dep)?;
                }
                self.list(values, v.dep)
            }
            Each(l, b) | Keep(l, b) => self.iterate(l, b, matches!(e, Keep(..)))?,
            Choose(c, x, y) => {
                let test = self.child(c, 0)?;
                let mut value = if test.decide(&self.cursor)? {
                    self.child(x, 1)?
                } else {
                    self.child(y, 2)?
                };
                value.dep = test.dep.or(value.dep);
                value
            }
            And(x, y) | Or(x, y) => {
                let a = self.child(x, 0)?;
                if a.decide(&self.cursor)? == matches!(e, And(..)) {
                    let b = self.child(y, 1)?;
                    self.value(Kind::Truth(b.truth()), a.dep.or(b.dep))
                } else {
                    self.value(Kind::Truth(a.truth()), a.dep)
                }
            }
            Not(x) => {
                let a = self.child(x, 0)?;
                self.value(Kind::Truth(a.truth().map(|b| !b)), a.dep)
            }
            Bits(x, i, n) => self.bits(x, i, n)?,
            Count(l) | Product(l) | Permutation(l) => {
                let a = self.child(l, 0)?;
                match e {
                    Count(_) => self.num(a.len(), a.dep),
                    Product(_) => self.product(a.items(&self.cursor)?, a.dep)?,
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
                let a = self.child(x, 0)?;
                let b = self.child(y, 1)?;
                self.binary(e, a, b)?
            }
        })
    }
    fn iterate(&mut self, source: &Expr, body: &Expr, keep: bool) -> Step<Value> {
        let list = self.child(source, 0)?;
        let mut dep = list.dep;
        let mut out = vec![];
        for (i, item) in list.items(&self.cursor)?.iter().enumerate() {
            self.charge()?;
            self.locals.push(item.clone());
            self.cursor.enter(RuleSite::Iteration(i));
            let v = self.child(body, 1)?;
            self.locals.pop();
            dep = dep.or(v.dep);
            if !keep {
                self.append(&mut out, v, dep)?
            } else if v.decide(&self.cursor)? {
                self.append(&mut out, item.clone(), dep)?
            }
            self.cursor.leave();
        }
        Ok(self.list(out, dep))
    }
    fn permutation(&mut self, a: &Value) -> Step<Value> {
        let items = a.items(&self.cursor)?;
        let mut seen = BTreeSet::new();
        for item in items {
            self.charge()?;
            let v = item.fixed(&self.cursor)?;
            if v < 0 || v >= items.len() as i128 || !seen.insert(v) {
                return Ok(self.value(Kind::Truth(Some(false)), a.dep));
            }
        }
        Ok(self.value(Kind::Truth(Some(true)), a.dep))
    }
    fn bits(&mut self, x: &Expr, i: &Expr, n: &Expr) -> Step<Value> {
        let field = self.child(x, 0)?;
        let at = self.child(i, 1)?;
        let width = self.child(n, 2)?;
        let (x, i, n) = (
            field.fixed(&self.cursor)?,
            at.fixed(&self.cursor)?,
            width.fixed(&self.cursor)?,
        );
        field
            .dep
            .check(x >= 0, self.cursor.error("NegativeBitField", "bits field"))?;
        at.dep
            .check(i >= 0, self.cursor.error("NegativeBitStart", "bits start"))?;
        width
            .dep
            .check(n >= 0, self.cursor.error("NegativeBitCount", "bits count"))?;
        at.dep
            .check(i < 64, self.cursor.error("BitStartOutside", "bits start"))?;
        let d = at.dep.or(width.dep);
        d.check(
            n <= 64 - i,
            self.cursor.error("BitCountOutside", "bits count"),
        )?;
        Ok(self.num(Span::point((x >> i) & ((1i128 << n) - 1)), field.dep.or(d)))
    }
    fn binary(&mut self, e: &Expr, a: Value, b: Value) -> Step<Value> {
        use Expr::*;
        let d = a.dep.or(b.dep);
        Ok(match e {
            At(..) | Stride(..) => {
                let items = a.items(&self.cursor)?;
                let i = b.fixed(&self.cursor)?;
                let stride = matches!(e, Stride(..));
                d.check(
                    i >= 0 && i < items.len() as i128,
                    if stride {
                        self.cursor.error("StrideIndexOutside", "stride index")
                    } else {
                        self.cursor.error("RuleIndexOutside", "at index")
                    },
                )?;
                if stride {
                    self.product(&items[i as usize + 1..], d)?
                } else {
                    items[i as usize].clone()
                }
            }
            Find(..) => {
                for (i, v) in a.items(&self.cursor)?.iter().enumerate() {
                    match self.equal(v, &b)? {
                        Some(true) => return Ok(self.num(Span::point(i as i128), d)),
                        Some(false) => (),
                        None => {
                            return Err(Stop::Check(
                                v.dep.or(b.dep),
                                self.cursor.invalid("find comparison"),
                            ));
                        }
                    }
                }
                return Err(Stop::Check(
                    d,
                    self.cursor.error("RuleValueNotFound", "find"),
                ));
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
                a.within(
                    AXIS,
                    self.cursor.error("NegativeDigitExtent", "digit extent"),
                )?;
                b.within(AXIS, self.cursor.error("NegativeDigitStep", "digit step"))?;
                self.value(Kind::Digit(Rc::new([a, b])), d)
            }
            Add(..) | Sub(..) => {
                let (x, y) = (a.span(), b.span());
                let (s, err) = if matches!(e, Add(..)) {
                    (
                        Span(x.0 + y.0, x.1 + y.1),
                        self.cursor.error("RuleAddOverflow", "add"),
                    )
                } else {
                    (
                        Span(x.0 - y.1, x.1 - y.0),
                        self.cursor.error("RuleSubtractOverflow", "sub"),
                    )
                };
                d.check(s.0 >= MIN && s.1 <= MAX, err)?;
                self.num(s, d)
            }
            Mul(..) => self.product([&a, &b], d)?,
            Mod(..) => {
                let (x, y) = (a.fixed(&self.cursor)?, b.fixed(&self.cursor)?);
                b.dep.check(
                    y > 0,
                    self.cursor.error("RuleDivisorInvalid", "mod divisor"),
                )?;
                self.num(Span::point(x.rem_euclid(y)), d)
            }
            Power(..) => {
                let (x, y) = (a.fixed(&self.cursor)? as i64, b.fixed(&self.cursor)?);
                b.dep.check(
                    y >= 0,
                    self.cursor.error("NegativeExponent", "power exponent"),
                )?;
                let power = power(x, y as i64).ok_or(Stop::Check(
                    d,
                    self.cursor.error("RulePowerOverflow", "power result"),
                ))?;
                self.num(Span::point(i128::from(power)), d)
            }
            _ => unreachable!(),
        })
    }
}
