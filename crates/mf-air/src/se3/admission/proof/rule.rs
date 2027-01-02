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
// Resolve only the byte offset here. All occurrence information was
// captured by the check, including on synthetic plans with no M bytes.
fn offset(stop: Stop, meaning: Option<&[u8]>) -> Stop {
    let Some(m) = meaning else { return stop };
    let Stop::Check(d, mut err) = stop else {
        return stop;
    };
    let mut part = m;
    let mut path = err.place.iter().rev();
    match path.next() {
        Some(RuleSite::Repeat) => part = arg(field(field(field(m, 4), 2), 0), 1),
        Some(RuleSite::EmitCount) => {
            part = arg(
                arg(items(field(arg(field(m, 6), 0), 1)).last().unwrap(), 0),
                0,
            )
        }
        Some(RuleSite::Reduction) => part = arg(field(m, 10), 0),
        Some(RuleSite::Instruction(i)) => {
            part = field(field(arg(field(m, 6), 0), 1), *i);
            if tag(part) != 4 && err.name != "NegativeGivenAxis" {
                part = arg(part, 0);
            }
        }
        _ => (),
    }
    for site in path {
        match *site {
            RuleSite::View(i) | RuleSite::Scalar(i) => {
                part = field(arg(part, 1), i);
                if err.place.first() != Some(&RuleSite::Check("view bound")) {
                    part = arg(part, 1);
                }
            }
            RuleSite::Child(i) if tag(part) == 5 => part = field(arg(part, 1), i),
            RuleSite::Child(i) => part = arg(part, i),
            _ => (),
        }
    }
    err = err.at(m, part);
    Stop::Check(d, err)
}

impl Run<'_> {
    pub(super) fn repeat_count(&mut self, p: &Plan, fixed: bool) -> Step<Option<Value>> {
        self.cursor.start(RuleSite::Repeat);
        self.multiplicity(p.repeat, fixed)
    }
    pub(super) fn emit_count(&mut self, p: &Plan, fixed: bool) -> Step<Option<Value>> {
        self.cursor.start(RuleSite::EmitCount);
        self.multiplicity(p.emit.as_ref(), fixed)
    }
    pub(super) fn multiplicity(&mut self, e: Option<&Expr>, fixed: bool) -> Step<Option<Value>> {
        let Some(e) = e else { return Ok(None) };
        let v = self.eval(e)?;
        v.within(
            Span(1, wire::limit_named("results").into()),
            self.cursor.count("proof count range"),
        )?;
        if fixed {
            v.fixed(&self.cursor)?;
        }
        Ok(Some(v))
    }
    fn agree(&mut self, x: &Value, y: &Value, check: &'static str) -> Step<()> {
        let equal = self.equal(x, y)?;
        x.dep
            .or(y.dep)
            .check(equal == Some(true), self.cursor.count(check))
    }
    pub(super) fn counts(&mut self, p: &Plan) -> Step<()> {
        self.compare_counts(p)
            .map_err(|s| offset(s, p.meaning.filter(|_| self.replay)))
    }
    fn compare_counts(&mut self, p: &Plan) -> Step<()> {
        self.settings(p)?;
        let repeat = self.repeat_count(p, false)?;
        let rounds = self.emit_count(p, false)?;
        let n = match repeat {
            Some(v) if p.data != 0 => v,
            _ => self.int(p.data as i128),
        };
        let yields = if let Some(r) = rounds {
            self.cursor.clear();
            self.agree(&n, &r, "signature and emit")?;
            self.int(1)
        } else {
            n
        };
        if let Some(body) = p.body {
            let actual = self.int(body as i128);
            self.cursor.clear();
            self.agree(&yields, &actual, "body yields")?;
        }
        Ok(())
    }
    fn gives(&mut self, v: &Value) -> Step<()> {
        if !matches!(v.kind, Kind::List(_, _, true)) {
            for (i, x) in v.items(&self.cursor)?.iter().enumerate() {
                self.charge()?;
                self.cursor.enter(RuleSite::Member(i));
                x.within(AXIS, self.cursor.error("NegativeGivenAxis", "gives axis"))?;
                self.cursor.leave();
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
        let list = groups.items(&self.cursor)?;
        let mut shape = vec![];
        for group in list {
            let extents = group.items(&self.cursor)?.iter().map(|v| &v.digit()[0]);
            shape.push(self.product(extents, group.dep)?);
        }
        self.product(&shape, groups.dep)?;
        let size = self.product(source.items(&self.cursor)?, source.dep)?;
        let d = source.dep.or(groups.dep);
        let mut empty = false;
        let mut uncertain = false;
        for group in list {
            for v in group.items(&self.cursor)? {
                self.charge()?;
                let n = v.digit()[0].span();
                empty |= n.1 == 0;
                uncertain |= n.0 == 0;
            }
        }
        if empty {
            return Ok(());
        }
        d.check(!uncertain, self.cursor.invalid("view emptiness"))?;
        let mut upper = 0i128;
        for group in list {
            for v in group.items(&self.cursor)? {
                self.charge()?;
                let [extent, step] = v.digit();
                upper = upper.saturating_add((extent.span().1 - 1) * step.span().1);
            }
        }
        d.check(upper < size.span().0, self.cursor.invalid("view bound"))
    }
    pub(super) fn emit(&mut self, args: &[Argument], rounds: Option<&Value>) -> Step<()> {
        for round in 0..rounds.map_or(1, |v| v.span().0) {
            if let Some(r) = rounds {
                self.charge()?;
                self.cursor.enter(RuleSite::Round(round as usize));
                let i = self.num(Span::point(round), r.dep);
                self.locals.push(i);
            }
            for (index, argument) in args.iter().enumerate() {
                self.charge()?;
                match argument {
                    Argument::View(i, expr) => {
                        self.cursor.enter(RuleSite::View(index));
                        let value = self.eval(expr)?;
                        self.view(&self.operands[*i].clone(), &value)?;
                    }
                    Argument::Scalar(dtype, expr) => {
                        self.cursor.enter(RuleSite::Scalar(index));
                        let value = self.eval(expr)?;
                        self.fit(&value, domain::limits(*dtype))?;
                    }
                }
                self.cursor.leave();
            }
            self.charge()?;
            if rounds.is_some() {
                self.cursor.leave();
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
                        None => {
                            return Err(Stop::Check(
                                x.dep.or(y.dep),
                                self.cursor.invalid("elementwise comparison"),
                            ));
                        }
                    }
                }
            }
            for shape in all {
                self.product(shape.items(&self.cursor)?, shape.dep)?;
            }
        }
        self.charge()
    }
    pub(super) fn rule(&mut self, p: &Plan) -> Step<()> {
        self.check_rule(p)
            .map_err(|s| offset(s, p.meaning.filter(|_| self.replay)))
    }
    fn check_rule(&mut self, p: &Plan) -> Step<()> {
        let rounds = self.prefix(p)?;
        let original = self.operands.len();
        if matches!(p.form, 1 | 2) {
            self.direct(p.form == 2)?
        }
        for (i, inst) in p.instructions.iter().enumerate() {
            self.cursor.start(RuleSite::Instruction(i));
            self.charge()?;
            match inst {
                Instruction::Let(e) => {
                    let v = self.eval(e)?;
                    self.locals.push(v);
                }
                Instruction::Need(e) => {
                    if !self.eval(e)?.decide(&self.cursor)? {
                        return Err(Stop::Excluded);
                    }
                }
                Instruction::Gives(e) => {
                    let shape = self.eval(e)?;
                    self.gives(&shape)?;
                }
                Instruction::Open => {
                    let two = self.int(2);
                    let shape = self.list(vec![two], NONE);
                    self.operands.push(shape);
                }
                Instruction::Emit(args) => self.emit(args, rounds.as_ref())?,
            }
        }
        self.operands.truncate(original);
        self.locals.clear();
        if let Some(e) = &p.reduction {
            self.charge()?;
            self.cursor.start(RuleSite::Reduction);
            self.eval(e)?.within(
                AXIS,
                self.cursor
                    .error("NegativeReductionLength", "reduction length"),
            )?;
        }
        Ok(())
    }
}
