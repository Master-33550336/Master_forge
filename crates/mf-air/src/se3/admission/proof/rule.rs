use super::*;
pub(super) enum Instruction {
    Let(Expr),
    Need(Expr),
    Gives(Expr),
    Open,
    Emit(Vec<Argument>),
}
pub(super) enum Argument {
    View(usize, Expr),
    Scalar(DType, Expr),
}
impl Instruction {
    pub(super) fn decode(inst: &[u8]) -> Self {
        let a = arg(inst, 0);
        match tag(inst) {
            0 => Self::Let(decode::expr(a)),
            1 => Self::Need(decode::expr(a)),
            2 => Self::Gives(decode::expr(a)),
            3 => Self::Open,
            4 => Self::Emit(
                items(arg(inst, 1))
                    .map(|v| {
                        let x = decode::expr(arg(v, 1));
                        let t = arg(v, 0);
                        if tag(v) == 0 {
                            Argument::View(unsigned(t) as usize, x)
                        } else {
                            Argument::Scalar(decode::dtype(t), x)
                        }
                    })
                    .collect(),
            ),
            _ => unreachable!(),
        }
    }
}
fn location(f: impl Fn(&[u8]) -> &[u8]) -> impl Fn(&[u8]) -> &[u8] {
    f
}
fn instructions(m: &[u8]) -> &[u8] {
    field(arg(field(m, 6), 0), 1)
}

impl Run<'_> {
    pub(super) fn repeat_count(&mut self, p: &Plan, fixed: bool) -> Step<Option<Value>> {
        self.multiplicity(p.repeat, fixed).map_err(|stop| {
            self.at_expression(stop, p.meaning, |m| arg(field(field(field(m, 4), 2), 0), 1))
                .site(RuleSite::Repeat)
        })
    }
    pub(super) fn emit_count(&mut self, p: &Plan, fixed: bool) -> Step<Option<Value>> {
        self.multiplicity(p.emit.as_ref(), fixed).map_err(|stop| {
            self.at_expression(stop, p.meaning, |m| {
                arg(arg(items(instructions(m)).last().unwrap(), 0), 0)
            })
            .site(RuleSite::EmitCount)
        })
    }
    pub(super) fn multiplicity(&mut self, e: Option<&Expr>, fixed: bool) -> Step<Option<Value>> {
        let Some(e) = e else { return Ok(None) };
        let v = self.eval(e)?;
        v.within(Span(1, wire::limit_named("results").into()), count())?;
        if fixed {
            v.fixed()?;
        }
        Ok(Some(v))
    }
    fn agree(&mut self, x: &Value, y: &Value) -> Step<()> {
        let equal = self.equal(x, y)?;
        x.dep.or(y.dep).check(equal == Some(true), count())
    }
    pub(super) fn counts(&mut self, p: &Plan) -> Step<()> {
        self.settings(p)?;
        let repeat = self.repeat_count(p, false)?;
        let rounds = self.emit_count(p, false)?;
        let n = match repeat {
            Some(v) if p.data != 0 => v,
            _ => self.int(p.data as i128),
        };
        let yields = if let Some(r) = rounds {
            self.agree(&n, &r)?;
            self.int(1)
        } else {
            n
        };
        if let Some(body) = p.body {
            let actual = self.int(body as i128);
            self.agree(&yields, &actual)?;
        }
        Ok(())
    }
    fn gives(&mut self, v: &Value) -> Step<()> {
        if !matches!(v.kind, Kind::List(_, _, true)) {
            for (i, x) in v.items()?.iter().enumerate() {
                self.charge()?;
                x.within(AXIS, error("NegativeGivenAxis", "gives axis"))
                    .map_err(|s| s.site(RuleSite::Member(i)))?;
            }
        }
        for i in 0..self.results.len() {
            self.charge()?;
            if self.equal(v, &self.results[i].clone())? == Some(false) {
                return Err(Stop::Excluded);
            }
        }
        Ok(())
    }
    fn view(&mut self, source: &Value, groups: &Value) -> Step<()> {
        let list = groups.items()?;
        let mut shape = vec![];
        for group in list {
            let extents = group.items()?.iter().map(|v| &v.digit()[0]);
            shape.push(self.product(extents, group.dep)?);
        }
        self.product(&shape, groups.dep)?;
        let size = self.product(source.items()?, source.dep)?;
        let d = source.dep.or(groups.dep);
        let mut empty = false;
        let mut uncertain = false;
        for group in list {
            for v in group.items()? {
                self.charge()?;
                let n = v.digit()[0].span();
                empty |= n.1 == 0;
                uncertain |= n.0 == 0;
            }
        }
        if empty {
            return Ok(());
        }
        d.check(!uncertain, invalid())?;
        let mut upper = 0i128;
        for group in list {
            for v in group.items()? {
                self.charge()?;
                let [extent, step] = v.digit();
                upper = upper.saturating_add((extent.span().1 - 1) * step.span().1);
            }
        }
        d.check(upper < size.span().0, invalid())
    }
    pub(super) fn emit(
        &mut self,
        args: &[Argument],
        rounds: Option<&Value>,
        meaning: Option<&[u8]>,
    ) -> Step<()> {
        for round in 0..rounds.map_or(1, |v| v.span().0) {
            if let Some(r) = rounds {
                self.charge()?;
                let i = self.num(Span::point(round), r.dep);
                self.locals.push(i);
            }
            for (index, argument) in args.iter().enumerate() {
                let at = location(|m| {
                    let emit = items(instructions(m)).last().unwrap();
                    field(arg(emit, 1), index)
                });
                self.charge()?;
                let expr = match argument {
                    Argument::View(_, e) | Argument::Scalar(_, e) => e,
                };
                let in_round = |s: Stop| {
                    if rounds.is_some() {
                        s.site(RuleSite::Round(round as usize))
                    } else {
                        s
                    }
                };
                let value = self
                    .eval(expr)
                    .map_err(|s| in_round(self.at_expression(s, meaning, |m| arg(at(m), 1))))?;
                match argument {
                    Argument::View(i, _) => {
                        self.view(&self.operands[*i].clone(), &value).map_err(|s| {
                            in_round(
                                self.at_expression(s, meaning, at)
                                    .site(RuleSite::View(index)),
                            )
                        })?
                    }
                    Argument::Scalar(dtype, _) => self
                        .fit(&value, domain::limits(*dtype))
                        .map_err(|s| in_round(self.at_expression(s, meaning, at)))?,
                }
            }
            self.charge()?;
            if rounds.is_some() {
                self.locals.pop();
            }
        }
        Ok(())
    }
    fn direct(&mut self, elementwise: bool) -> Step<()> {
        self.charge()?;
        if elementwise {
            let all = self
                .operands
                .iter()
                .chain(&self.results)
                .cloned()
                .collect::<Vec<_>>();
            for (i, x) in all.iter().enumerate() {
                for y in &all[i + 1..] {
                    match self.equal(x, y)? {
                        Some(true) => (),
                        Some(false) => return Err(Stop::Excluded),
                        None => return Err(Stop::Check(x.dep.or(y.dep), invalid())),
                    }
                }
            }
            for shape in all {
                self.product(shape.items()?, shape.dep)?;
            }
        }
        self.charge()
    }
    pub(super) fn rule(&mut self, p: &Plan) -> Step<()> {
        let rounds = self.prefix(p)?;
        let original = self.operands.len();
        if matches!(p.form, 1 | 2) {
            self.direct(p.form == 2)?
        }
        for (i, inst) in p.instructions.iter().enumerate() {
            let at = location(|m| arg(field(instructions(m), i), 0));
            self.charge()?;
            match inst {
                Instruction::Let(e) => {
                    let v = self
                        .eval(e)
                        .map_err(|s| self.at_expression(s, p.meaning, at))?;
                    self.locals.push(v);
                }
                Instruction::Need(e) => {
                    if !self
                        .eval(e)
                        .map_err(|s| self.at_expression(s, p.meaning, at))?
                        .decide()?
                    {
                        return Err(Stop::Excluded);
                    }
                }
                Instruction::Gives(e) => {
                    let shape = self
                        .eval(e)
                        .map_err(|s| self.at_expression(s, p.meaning, at))?;
                    self.gives(&shape).map_err(|s| {
                        self.at_expression(s, p.meaning, |m| field(instructions(m), i))
                    })?;
                }
                Instruction::Open => {
                    let two = self.int(2);
                    let shape = self.list(vec![two], NONE);
                    self.operands.push(shape);
                }
                Instruction::Emit(args) => self.emit(args, rounds.as_ref(), p.meaning)?,
            }
        }
        self.operands.truncate(original);
        self.locals.clear();
        if let Some(e) = &p.reduction {
            self.charge()?;
            self.eval(e)
                .and_then(|v| v.within(AXIS, error("NegativeReductionLength", "reduction length")))
                .map_err(|s| self.at_expression(s, p.meaning, |m| arg(field(m, 10), 0)))?;
        }
        Ok(())
    }
}
