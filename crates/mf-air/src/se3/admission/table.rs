//! Evaluate the expressions of registered tables. Unknown dimensions keep
//! their identity when copied through lists, locals and products.
use super::*;
mod meter;
use crate::v3_types::Comparison::{False, True, Unknown};
use meter::Meter;
use std::rc::Rc;
#[cfg(test)]
fn invalid() -> Error {
    error("DefinitionInvalid", "rule")
}

// Section 5.7. Only an undecided value can be used to build a symbolic
// expression. A failed calculation under a condition has no identity.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum State<T> {
    Known(T),
    Undecided,
    NoValue,
}
use State::{Known, Undecided};
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Number(Dim),
    Bool(bool),
    List(Vec<Item>),
    // A reached part had no value, but the entries still exist for
    // iteration, product admission and logical storage (§13.4).
    PartialList(Vec<Item>),
    Digit(Box<Item>, Box<Item>),
    // Section 5.7: compare open operations by their evaluated children.
    Term(std::mem::Discriminant<Expr>, Rc<[Item]>),
    Entry(usize),
    Factors(Rc<[Item]>),
    Open,
    // A reached calculation under an undecided condition failed. Unlike
    // an open term this value has no identity, even with itself (§5.7).
    NoValue,
}
use Item::{Bool, Digit, Entry, Factors, List, NoValue, Number, Open, PartialList, Term};
fn term(e: &Expr, args: impl Into<Rc<[Item]>>) -> Item {
    Term(std::mem::discriminant(e), args.into())
}
fn identical(a: &[Item], b: &[Item], cursor: &mut Cursor) -> Checked<bool> {
    if a.len() != b.len() {
        return Ok(false);
    }
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        if cursor.within(RuleSite::Child(i), |c| x.compare(y, c))? != Known(true) {
            return Ok(false);
        }
    }
    Ok(true)
}
fn same_factors(a: &[Item], b: &[Item], cursor: &mut Cursor) -> Checked<bool> {
    if a.len() != b.len() {
        return Ok(false);
    }
    // Keep original positions when a matched factor is swapped out.
    let mut right = b.iter().enumerate().collect::<Vec<_>>();
    for (left, x) in a.iter().enumerate() {
        let mut found = None;
        for (i, &(j, y)) in right.iter().enumerate() {
            if cursor.within(RuleSite::Member(left), |c| {
                c.within(RuleSite::Member(j), |c| x.compare(y, c))
            })? == Known(true)
            {
                found = Some(i);
                break;
            }
        }
        let Some(index) = found else {
            return Ok(false);
        };
        right.swap_remove(index);
    }
    Ok(true)
}

fn int(x: i64) -> Item {
    Number(Dim::Literal(x))
}
impl Item {
    fn has_value(&self) -> bool {
        match self {
            NoValue | PartialList(_) => false,
            Digit(n, s) => n.has_value() && s.has_value(),
            Number(_) | Bool(_) | List(_) | Term(..) | Entry(_) | Factors(_) | Open => true,
        }
    }
    fn incomplete(self) -> Self {
        match self {
            List(xs) | PartialList(xs) => PartialList(xs),
            Digit(n, s) if !n.has_value() || !s.has_value() => Digit(n, s),
            Number(_) | Bool(_) | Term(..) | Entry(_) | Factors(_) | Open | NoValue | Digit(..) => {
                NoValue
            }
        }
    }
    fn compare(&self, rhs: &Self, cursor: &mut Cursor) -> Checked<State<bool>> {
        if !self.has_value() || !rhs.has_value() {
            return Ok(State::NoValue);
        }
        let mismatch = || match rhs {
            Term(..) | Entry(_) | Factors(_) | Open => Ok(Undecided),
            Number(_) | List(_) | Digit(..) | Bool(_) => Err(cursor.invalid("comparison")),
            NoValue | PartialList(_) => Ok(State::NoValue),
        };
        Ok(match self {
            Number(a) => {
                let Number(b) = rhs else { return mismatch() };
                match a.compare_indexed(b).map_err(|(i, e)| {
                    cursor.within(RuleSite::Child(i), |c| {
                        c.type_error("dimension comparison", e)
                    })
                })? {
                    True => Known(true),
                    False => Known(false),
                    Unknown => Undecided,
                }
            }
            List(a) => {
                let List(b) = rhs else { return mismatch() };
                if a.len() != b.len() {
                    return Ok(Known(false));
                }
                let mut ans = Known(true);
                for (i, (x, y)) in a.iter().zip(b).enumerate() {
                    match cursor.within(RuleSite::Member(i), |c| x.compare(y, c))? {
                        Known(false) => return Ok(Known(false)),
                        Known(true) => (),
                        Undecided => ans = Undecided,
                        State::NoValue => return Ok(State::NoValue),
                    }
                }
                ans
            }
            Term(x, a) => {
                if let Term(y, b) = rhs
                    && x == y
                    && identical(a, b, cursor)?
                {
                    Known(true)
                } else {
                    Undecided
                }
            }
            Entry(i) => {
                if let Entry(j) = rhs
                    && i == j
                {
                    Known(true)
                } else {
                    Undecided
                }
            }
            Factors(a) => {
                if let Factors(b) = rhs
                    && same_factors(a, b, cursor)?
                {
                    Known(true)
                } else {
                    Undecided
                }
            }
            Open => Undecided,
            NoValue | PartialList(_) => State::NoValue,
            Bool(a) => {
                let Bool(b) = rhs else { return mismatch() };
                Known(a == b)
            }
            Digit(a, b) => {
                let Digit(c, d) = rhs else { return mismatch() };
                let x = cursor.within(RuleSite::Child(0), |at| a.compare(c, at))?;
                let y = cursor.within(RuleSite::Child(1), |at| b.compare(d, at))?;
                if x == State::NoValue || y == State::NoValue {
                    State::NoValue
                } else if x == Known(false) || y == Known(false) {
                    Known(false)
                } else if x == Known(true) && y == Known(true) {
                    Known(true)
                } else {
                    Undecided
                }
            }
        })
    }
    fn integer(&self, cursor: &Cursor) -> Checked<State<i64>> {
        match self {
            Number(Dim::Literal(x)) => Ok(Known(*x)),
            Number(d) => Ok(cursor
                .checked("dimension value", d.constant())?
                .map_or(Undecided, Known)),
            NoValue => Ok(State::NoValue),
            Open | Term(..) | Entry(_) | Factors(_) => Ok(Undecided),
            List(_) | PartialList(_) | Bool(_) | Digit(..) => Err(cursor.invalid("integer")),
        }
    }
    fn flag(&self, cursor: &Cursor) -> Checked<State<bool>> {
        match self {
            Bool(x) => Ok(Known(*x)),
            NoValue => Ok(State::NoValue),
            Open | Term(..) | Entry(_) => Ok(Undecided),
            List(_) | PartialList(_) | Number(_) | Digit(..) | Factors(_) => {
                Err(cursor.invalid("condition"))
            }
        }
    }
    fn list(&self, cursor: &Cursor) -> Checked<State<&[Item]>> {
        match self {
            List(l) | PartialList(l) => Ok(Known(l)),
            NoValue => Ok(State::NoValue),
            Open | Term(..) | Entry(_) => Ok(Undecided),
            Bool(_) | Number(_) | Digit(..) | Factors(_) => Err(cursor.invalid("list value")),
        }
    }
}
impl Cursor {
    fn argument(
        &mut self,
        operation: &'static str,
        index: usize,
        item: &Item,
    ) -> Checked<State<i64>> {
        self.within(RuleSite::Check(operation), |c| {
            c.within(RuleSite::Child(index), |c| item.integer(c))
        })
    }
    fn product(
        &mut self,
        check: &'static str,
        values: &[Item],
        position: impl Fn(usize) -> RuleSite,
    ) -> Checked<Item> {
        let mut factors = vec![];
        let mut positions = vec![];
        let mut other = vec![];
        for (i, item) in values.iter().enumerate() {
            let terms = match item {
                Factors(f) => f.as_ref(),
                NoValue | Open | Number(_) | List(_) | PartialList(_) | Bool(_) | Entry(_)
                | Digit(..) | Term(..) => std::slice::from_ref(item),
            };
            for (j, v) in terms.iter().enumerate() {
                match v {
                    Number(x) => {
                        factors.push(x.clone());
                        positions.push((i, matches!(item, Factors(_)).then_some(j)));
                    }
                    Term(..) | Entry(_) | Open | NoValue => other.push(v.clone()),
                    Factors(_) | List(_) | PartialList(_) | Bool(_) | Digit(..) => {
                        return Err(self.invalid(check));
                    }
                }
            }
        }
        Dim::check_product_indexed(&factors).map_err(|(index, e)| {
            let Some(k) = index else {
                return self.type_error(check, e);
            };
            let (i, nested) = positions[k];
            self.within(position(i), |c| match nested {
                Some(j) => c.within(RuleSite::Member(j), |c| c.type_error(check, e)),
                None => c.type_error(check, e),
            })
        })?;
        let value = dimension_product(factors, self, check)?;
        if other.contains(&NoValue) {
            return Ok(NoValue);
        }
        if other.contains(&Open) {
            return Ok(Open);
        }
        if other.is_empty() {
            return Ok(value);
        }
        // Section 5.7: only simplify after admitting the entire product.
        match value.integer(self)? {
            Known(0) => return Ok(int(0)),
            Known(1) => (),
            Known(_) | Undecided => other.push(value),
            State::NoValue => return Ok(NoValue),
        }
        if other.len() == 1 {
            return Ok(other.pop().unwrap());
        }
        Ok(Factors(other.into()))
    }
}
fn dimension_product(factors: Vec<Dim>, cursor: &Cursor, check: &'static str) -> Checked<Item> {
    let mut coefficient = 1i64;
    let mut other = vec![];
    for factor in factors {
        if let Dim::Literal(n) = factor {
            coefficient = coefficient
                .checked_mul(n)
                .ok_or_else(|| cursor.large(check))?
        } else {
            other.push(factor)
        }
    }
    if coefficient == 0 || other.is_empty() {
        return Ok(int(coefficient));
    }
    // Avoid making a rank-sized chain of multiplication nodes.
    while other.len() > 1 {
        let mut terms = other.into_iter();
        other = vec![];
        while let Some(a) = terms.next() {
            other.push(if let Some(b) = terms.next() {
                Dim::Product(Box::new(a), Box::new(b))
            } else {
                a
            })
        }
    }
    let x = other.pop().unwrap();
    Ok(Number(if coefficient == 1 {
        x
    } else {
        Dim::Scale(coefficient, Box::new(x))
    }))
}
fn shape(t: &Type, cursor: &Cursor) -> Checked<Item> {
    if matches!(t, Type::Key(..)) {
        return Ok(List(vec![]));
    }
    let Type::Tensor(_, axes) = t else {
        return Err(cursor.shape("port shape"));
    };
    Ok(List(axes.iter().map(|a| Number(a.dim.clone())).collect()))
}
struct Eval<'a> {
    body: Option<(&'a region::Summary, &'a mut Checks)>,
    meter: Meter,
    settings: &'a [Option<Setting>],
    locals: Vec<Item>,
    open_depth: usize,
    missing_part: bool,
    operands: Vec<Item>,
    declared: Item,
}
impl Eval<'_> {
    fn setting(&mut self, k: u64) -> Checked<Item> {
        let read = |cursor: &Cursor, d, b: &[u8]| {
            settings::number(d, b)
                .and_then(|x| i64::try_from(x).ok())
                .map(int)
                .ok_or_else(|| cursor.invalid("number"))
        };
        let Some(value) = self
            .settings
            .get(k as usize)
            .ok_or_else(|| self.meter.cursor.invalid("setting"))?
        else {
            return Ok(Open);
        };
        match value {
            Setting::Number(DType::Bool, b) => Ok(Bool(b == &[1])),
            Setting::Number(d, b) => read(&self.meter.cursor, *d, b),
            Setting::Numbers(d, v) => {
                let mut values = vec![];
                for (i, b) in v.iter().enumerate() {
                    self.meter.cursor.enter(RuleSite::Member(i));
                    let item = read(&self.meter.cursor, *d, b);
                    self.meter.cursor.leave();
                    values.push(item?);
                }
                Ok(List(values))
            }
            Setting::Axes(v) => Ok(List(v.iter().map(|&n| int(n.into())).collect())),
            Setting::Length(d) => Ok(Number(d.clone())),
            _ => Err(self.meter.cursor.invalid("setting type")),
        }
    }
    fn eval(&mut self, e: &Expr) -> Checked<Item> {
        // Each frame sees only its own reached children. Keep constructed
        // lists intact so that product admission still sees all factors.
        let outer = std::mem::take(&mut self.missing_part);
        let value = self.measured(e);
        self.missing_part = outer;
        value
    }
    fn calculate(&mut self, e: &Expr, extra: &mut u64) -> Checked<Item> {
        let value = self.compute(e, extra)?;
        Ok(if self.missing_part {
            value.incomplete()
        } else {
            value
        })
    }
    fn measured(&mut self, e: &Expr) -> Checked<Item> {
        // Section 13.1 step 5 enforces generated-list lengths but the
        // three expansion counters start at step 11, after constraints.
        if self.meter.arity_only {
            return self.calculate(e, &mut 0);
        }
        let base = self.meter.live;
        self.meter.visit()?;
        self.meter.hold(8)?;
        let mut extra = 0;
        let result = self.calculate(e, &mut extra);
        if let Ok(value) = &result {
            let bytes = value.bytes(&self.meter.cursor)?;
            if matches!(
                e,
                Expr::Local(_)
                    | Expr::Setting(_)
                    | Expr::Declared
                    | Expr::Shape(_)
                    | Expr::List(..)
                    | Expr::Range(_)
            ) {
                extra = value.len();
            }
            self.meter.extra(extra)?;
            self.meter.hold(bytes)?;
            self.meter.live = base + bytes;
        } else {
            self.meter.live = base;
        }
        result
    }

    // A row points at a node in the exchange. Keep the operation inside
    // the invoked table as a separate path, even for identical subtrees.
    fn child(&mut self, e: &Expr, index: usize) -> Checked<Item> {
        self.meter.cursor.enter(RuleSite::Child(index));
        let value = self.eval(e);
        self.meter.cursor.leave();
        let value = value?;
        self.missing_part |= !value.has_value();
        Ok(value)
    }

    // An undecided branch can contain a calculation with no value. Its
    // completed work still counts, and a limit is never a branch result.
    fn arm(&mut self, expr: &Expr, index: usize) -> Checked<Item> {
        match self.child(expr, index) {
            Err(e) if matches!(e.name, "DefinitionInvalid" | "ProductTooLarge") => {
                self.missing_part = true;
                Ok(NoValue)
            }
            other => other,
        }
    }

    fn compute(&mut self, e: &Expr, extra: &mut u64) -> Checked<Item> {
        Ok(match e {
            Expr::Int(n) => int(*n),
            Expr::Local(i) => self
                .locals
                .get(*i as usize)
                .ok_or_else(|| self.meter.cursor.invalid("local"))?
                .clone(),
            Expr::Setting(k) => self.setting(*k)?,
            Expr::Declared => self.declared.clone(),
            Expr::Shape(k) => self
                .operands
                .get(*k as usize)
                .ok_or_else(|| self.meter.cursor.invalid("shape"))?
                .clone(),
            Expr::List(_, v) if v.len() as u64 > wire::limit_named("rule_items") => {
                return Err(self.meter.cursor.limit("list"));
            }
            Expr::List(_, v) => List(
                v.iter()
                    .enumerate()
                    .map(|(i, x)| self.child(x, i))
                    .collect::<Checked<_>>()?,
            ),
            Expr::Range(x) => {
                let end = self.child(x, 0)?;
                let n = match self.meter.cursor.argument("range", 0, &end)? {
                    Known(n) => n,
                    Undecided => return Ok(term(e, [end])),
                    State::NoValue => return Ok(NoValue),
                };
                if n < 0 {
                    return Err(self.meter.cursor.invalid("range end"));
                }
                if n as u64 > wire::limit_named("rule_items") {
                    return Err(self.meter.cursor.range_limit());
                }
                List((0..n).map(int).collect())
            }
            Expr::Each(xs, body) | Expr::Keep(xs, body) => {
                let values = self.child(xs, 0)?;
                *extra = values.len();
                let entries = match values.list(&self.meter.cursor)? {
                    Known(entries) => entries,
                    State::NoValue => return Ok(NoValue),
                    Undecided => {
                        if !self.meter.arity_only {
                            self.meter.hold(8)?;
                        }
                        self.locals.push(Entry(self.open_depth));
                        self.open_depth += 1;
                        let result = self.arm(body, 1);
                        self.open_depth -= 1;
                        self.locals.pop();
                        if !self.meter.arity_only {
                            self.meter.live -= 8;
                        }
                        return Ok(term(e, [values, result?]));
                    }
                };
                let mut unknown = false;
                let mut missing = false;
                let mut tests = vec![];
                let mut out = vec![];
                for (i, x) in entries.iter().enumerate() {
                    if !self.meter.arity_only {
                        self.meter.hold(8)?;
                    }
                    self.locals.push(x.clone());
                    self.meter.cursor.enter(RuleSite::Iteration(i));
                    let entry = self.child(body, 1);
                    self.meter.cursor.leave();
                    self.locals.pop();
                    if !self.meter.arity_only {
                        self.meter.live -= 8;
                    }
                    let entry = entry?;
                    if matches!(e, Expr::Each(..)) {
                        out.push(entry)
                    } else {
                        let flag = entry.flag(&self.meter.cursor)?;
                        tests.push(entry);
                        match flag {
                            Known(true) => out.push(x.clone()),
                            Known(false) => (),
                            Undecided => unknown = true,
                            State::NoValue => missing = true,
                        }
                    }
                }
                if missing {
                    NoValue
                } else if unknown {
                    term(e, [values, List(tests)])
                } else {
                    List(out)
                }
            }
            Expr::At(xs, i) | Expr::Stride(xs, i) => {
                let values = self.child(xs, 0)?;
                if matches!(e, Expr::Stride(..)) {
                    *extra = values.len();
                }
                let index = self.child(i, 1)?;
                let i = match self.meter.cursor.argument("index", 1, &index)? {
                    Known(i) => i,
                    Undecided => return Ok(term(e, [values, index])),
                    State::NoValue => return Ok(NoValue),
                };
                let l = match values.list(&self.meter.cursor)? {
                    Known(entries) => entries,
                    Undecided => return Ok(term(e, [values, index])),
                    State::NoValue => return Ok(NoValue),
                };
                let index_error = || {
                    self.meter.cursor.invalid(if matches!(e, Expr::Stride(..)) {
                        "stride index"
                    } else {
                        "at index"
                    })
                };
                let i = usize::try_from(i).map_err(|_| index_error())?;
                let item = l.get(i).ok_or_else(index_error)?;
                if matches!(e, Expr::Stride(..)) {
                    let tail = &l[i + 1..];
                    *extra = extra
                        .checked_add(tail.len() as u64)
                        .ok_or_else(|| self.meter.cursor.limit("stride operations"))?;
                    self.meter
                        .cursor
                        .product("stride", tail, |j| RuleSite::Member(i + 1 + j))?
                } else {
                    item.clone()
                }
            }
            Expr::Count(xs) | Expr::Product(xs) | Expr::Permutation(xs) => {
                let values = self.child(xs, 0)?;
                let l = match values.list(&self.meter.cursor)? {
                    Known(entries) => entries,
                    Undecided => return Ok(term(e, [values])),
                    State::NoValue => return Ok(NoValue),
                };
                if !matches!(e, Expr::Count(_)) {
                    *extra = values.len();
                }
                match e {
                    Expr::Count(_) => int(l.len() as i64),
                    Expr::Product(_) => {
                        self.meter.cursor.product("product", l, RuleSite::Member)?
                    }
                    _ => {
                        let mut seen = BTreeSet::new();
                        for (index, x) in l.iter().enumerate() {
                            let i = match self
                                .meter
                                .cursor
                                .within(RuleSite::Member(index), |c| x.integer(c))?
                            {
                                Known(i) => i,
                                State::NoValue => return Ok(NoValue),
                                Undecided => return Ok(term(e, [values])),
                            };
                            if i < 0 || i as usize >= l.len() || !seen.insert(i) {
                                return Ok(Bool(false));
                            }
                        }
                        Bool(true)
                    }
                }
            }
            Expr::Find(xs, value) => {
                let l = self.child(xs, 0)?;
                let v = self.child(value, 1)?;
                let entries = match l.list(&self.meter.cursor)? {
                    Known(entries) => entries,
                    Undecided => return Ok(term(e, [l, v])),
                    State::NoValue => return Ok(NoValue),
                };
                for (i, x) in entries.iter().enumerate() {
                    *extra = i as u64 + 1;
                    match self
                        .meter
                        .cursor
                        .within(RuleSite::Member(i), |c| x.compare(&v, c))?
                    {
                        Known(true) => return Ok(int(i as i64)),
                        Known(false) => (),
                        Undecided => return Ok(term(e, [l, v])),
                        State::NoValue => return Ok(NoValue),
                    }
                }
                return Err(self.meter.cursor.invalid("find"));
            }
            Expr::Add(a, b)
            | Expr::Sub(a, b)
            | Expr::Mul(a, b)
            | Expr::Mod(a, b)
            | Expr::Power(a, b)
            | Expr::Less(a, b) => {
                let a = self.child(a, 0)?;
                let b = self.child(b, 1)?;
                if matches!(e, Expr::Mul(..)) {
                    return self.meter.cursor.product("mul", &[a, b], RuleSite::Child);
                }
                if let (Known(x), Known(y)) = (
                    self.meter.cursor.argument("binary", 0, &a)?,
                    self.meter.cursor.argument("binary", 1, &b)?,
                ) {
                    let (value, check) = match e {
                        Expr::Add(..) => (x.checked_add(y), "add"),
                        Expr::Sub(..) => (x.checked_sub(y), "subtract"),
                        Expr::Mod(..) => ((y > 0).then(|| x.rem_euclid(y)), "mod divisor"),
                        Expr::Power(..) if y >= 0 => (super::power(x, y), "power result"),
                        Expr::Power(..) => (None, "power exponent"),
                        Expr::Less(..) => return Ok(Bool(x < y)),
                        _ => unreachable!(),
                    };
                    int(value.ok_or_else(|| self.meter.cursor.invalid(check))?)
                } else if let (Expr::Add(..), Number(x), Number(y)) = (e, &a, &b) {
                    Number(Dim::Add(Box::new(x.clone()), Box::new(y.clone())))
                } else {
                    term(e, [a, b])
                }
            }
            Expr::Equal(a, b) => {
                let left = self.child(a, 0)?;
                let right = self.child(b, 1)?;
                *extra = left.pairs(&right);
                match left.compare(&right, &mut self.meter.cursor)? {
                    Undecided => term(e, [left, right]),
                    State::NoValue => NoValue,
                    Known(result) => Bool(result),
                }
            }
            Expr::And(a, b) | Expr::Or(a, b) => {
                let stop = matches!(e, Expr::Or(..));
                let x = self.child(a, 0)?;
                match x.flag(&self.meter.cursor)? {
                    Known(v) if v == stop => Bool(stop),
                    Known(_) => {
                        let y = self.child(b, 1)?;
                        match y.flag(&self.meter.cursor)? {
                            Known(v) => Bool(v),
                            Undecided => term(e, [x, y]),
                            State::NoValue => NoValue,
                        }
                    }
                    State::NoValue => {
                        self.child(b, 1)?;
                        NoValue
                    }
                    Undecided => {
                        let y = self.arm(b, 1)?;
                        match y.flag(&self.meter.cursor)? {
                            Known(v) if v == stop => Bool(stop),
                            Known(_) | Undecided => term(e, [x, y]),
                            State::NoValue => NoValue,
                        }
                    }
                }
            }
            Expr::Not(x) => {
                let v = self.child(x, 0)?;
                match v.flag(&self.meter.cursor)? {
                    Known(b) => Bool(!b),
                    Undecided => term(e, [v]),
                    State::NoValue => NoValue,
                }
            }
            Expr::Choose(c, a, b) => {
                let test = self.child(c, 0)?;
                match test.flag(&self.meter.cursor)? {
                    Known(true) => self.child(a, 1)?,
                    Known(false) => self.child(b, 2)?,
                    Undecided => term(e, [test, self.arm(a, 1)?, self.arm(b, 2)?]),
                    State::NoValue => NoValue,
                }
            }
            Expr::Bits(x, i, n) => {
                let args = [self.child(x, 0)?, self.child(i, 1)?, self.child(n, 2)?];
                let (Known(x), Known(i), Known(n)) = (
                    self.meter.cursor.argument("bits", 0, &args[0])?,
                    self.meter.cursor.argument("bits", 1, &args[1])?,
                    self.meter.cursor.argument("bits", 2, &args[2])?,
                ) else {
                    return Ok(term(e, args));
                };
                for (bad, check) in [
                    (x < 0, "negative field"),
                    (i < 0, "negative start"),
                    (n < 0, "negative count"),
                    (i >= 64, "bits start"),
                    (n > 64i64.saturating_sub(i), "bits count"),
                ] {
                    if bad {
                        return Err(self.meter.cursor.invalid(check));
                    }
                }
                int(((x as u64 >> i) & (u64::MAX.checked_shr((64 - n) as u32).unwrap_or(0))) as i64)
            }
            Expr::Digit(a, b) => {
                let x = self.child(a, 0)?;
                let y = self.child(b, 1)?;
                for (i, (item, check)) in [(&x, "digit extent"), (&y, "digit step")]
                    .into_iter()
                    .enumerate()
                {
                    if let Known(v) = self.meter.cursor.argument("digit", i, item)?
                        && v < 0
                    {
                        return Err(self.meter.cursor.invalid(check));
                    }
                }
                Digit(Box::new(x), Box::new(y))
            }
        })
    }
}
pub(super) fn emit_count(table: &[u8]) -> Checked<Option<Expr>> {
    let mut cursor = Cursor::default();
    cursor.start(RuleSite::EmitCount);
    let emit = items(field(table, 1))
        .last()
        .ok_or_else(|| cursor.invalid("missing emit"))?;
    if tag(emit) != 4 {
        return Err(cursor.invalid("expected emit"));
    }
    Ok(some(arg(emit, 0)).map(decode::expr))
}
impl Cursor {
    fn check_count(&self, count: i64) -> Checked<usize> {
        if count < 1 || count as u64 > wire::limit_named("results") {
            return Err(self.count("count range"));
        }
        Ok(count as usize)
    }
}
pub(super) fn arity(e: &Expr, settings: &[Option<Setting>]) -> Result<usize> {
    arity_at(e, settings, None).map_err(Into::into)
}
pub(super) fn arity_at(
    e: &Expr,
    settings: &[Option<Setting>],
    required: Option<(RuleSite, usize)>,
) -> Checked<usize> {
    let mut cursor = Cursor::default();
    if let Some((site, _)) = required {
        cursor.start(site);
    }
    let mut eval = Eval {
        body: None,
        meter: Meter {
            arity_only: true,
            cursor,
            ..Meter::default()
        },
        settings,
        locals: vec![],
        open_depth: 0,
        missing_part: false,
        operands: vec![],
        declared: Open,
    };
    let count = match eval.eval(e)?.integer(&eval.meter.cursor)? {
        Known(n) => n,
        Undecided => return Err(eval.meter.cursor.open_count()),
        State::NoValue => return Err(eval.meter.cursor.count("no value")),
    };
    let count = eval.meter.cursor.check_count(count)?;
    if required.is_some_and(|(_, expected)| count != expected) {
        return Err(eval.meter.cursor.count("required arity"));
    }
    Ok(count)
}

impl Cursor {
    fn view(&mut self, groups: &Item, shape: &Item) -> Checked<Vec<Item>> {
        // Sections 6.6.1 and 13.4. Inspect all represented products before
        // emptiness or span. A symbolic group or digit has no closed span.
        let Known(groups) = groups.list(self)? else {
            return Ok(vec![]);
        };
        let mut axes = vec![];
        let mut known = true;
        for (i, group) in groups.iter().enumerate() {
            self.enter(RuleSite::Member(i));
            let axis = match group.list(self)? {
                Undecided => {
                    known = false;
                    Open
                }
                State::NoValue => {
                    known = false;
                    NoValue
                }
                Known(digits) => {
                    let mut extents = vec![];
                    for (j, d) in digits.iter().enumerate() {
                        self.enter(RuleSite::Member(j));
                        extents.push(match d {
                            Digit(n, _) => n.as_ref().clone(),
                            Open | Term(..) | Entry(_) | NoValue => {
                                known = false;
                                d.clone()
                            }
                            List(_) | PartialList(_) | Bool(_) | Number(_) | Factors(_) => {
                                return Err(self.invalid("view digit"));
                            }
                        });
                        self.leave();
                    }
                    self.product("view group", &extents, RuleSite::Member)?
                }
            };
            axes.push(axis);
            self.leave();
        }
        self.product("view shape", &axes, RuleSite::Member)?;
        let Known(source) = shape.list(self)? else {
            return Ok(axes);
        };
        let size = self
            .product("view source", source, RuleSite::Member)?
            .integer(self)?;
        // Section 6.6.1: a later zero or unresolved extent can rule out
        // the entire offset pass, including the first digit's subtraction.
        let mut offsets = vec![];
        let mut empty = false;
        for (i, group) in groups.iter().enumerate() {
            self.enter(RuleSite::Member(i));
            if let Known(digits) = group.list(self)? {
                for (j, d) in digits.iter().enumerate() {
                    if let Digit(n, step) = d {
                        let extent =
                            self.within(RuleSite::Member(j), |c| c.argument("digit", 0, n))?;
                        match extent {
                            Known(0) => empty = true,
                            Known(n) => offsets.push((i, j, n, step)),
                            Undecided | State::NoValue => known = false,
                        }
                    }
                }
            }
            self.leave();
        }
        if empty || !known {
            return Ok(axes);
        }
        let mut span = 0i128;
        for (i, j, n, step) in offsets {
            let stride = self.within(RuleSite::Member(i), |c| {
                c.within(RuleSite::Member(j), |c| c.argument("digit", 1, step))
            })?;
            match stride {
                Known(step) => {
                    debug_assert!(n > 0, "offset requires a nonempty view");
                    span = span.saturating_add((i128::from(n) - 1) * i128::from(step));
                }
                Undecided | State::NoValue => known = false,
            }
        }
        if known
            && let Known(n) = size
            && span >= i128::from(n)
        {
            return Err(self.invalid("view span"));
        }
        Ok(axes)
    }
}
#[cfg(test)]
fn view(groups: &Item, shape: &Item) -> Result<Vec<Item>> {
    Cursor::default().view(groups, shape).map_err(Into::into)
}
fn frame<'a>(
    inputs: &[Type],
    outputs: &[Type],
    settings: &'a [Option<Setting>],
) -> Checked<Eval<'a>> {
    let mut meter = Meter::initial(inputs, outputs, settings)?;
    let mut operands = vec![];
    for (i, input) in inputs.iter().enumerate() {
        meter.cursor.start(RuleSite::Member(i));
        operands.push(if matches!(input, Type::Key(..)) {
            Open
        } else {
            shape(input, &meter.cursor)?
        });
    }
    meter.cursor.start(RuleSite::Check("declared"));
    let declared = outputs
        .first()
        .map(|t| shape(t, &meter.cursor))
        .transpose()?
        .unwrap_or(Open);
    meter.cursor.clear();
    Ok(Eval {
        body: None,
        meter,
        locals: vec![],
        open_depth: 0,
        missing_part: false,
        settings,
        operands,
        declared,
    })
}

// Called after signature binding and constraints. Each row has new counters,
// including the two count checks and the separate reduction, if any.
pub(super) fn expand(
    row: &operation::Row<'_>,
    inputs: &[Type],
    outputs: &[Type],
    checks: &mut Checks,
) -> Result<bool> {
    expand_checked(row, inputs, outputs, checks).map_err(Into::into)
}
fn expand_checked(
    row: &operation::Row<'_>,
    inputs: &[Type],
    outputs: &[Type],
    checks: &mut Checks,
) -> Checked<bool> {
    let mut state = frame(inputs, outputs, row.settings)?;
    state.body = row
        .body
        .filter(|b| b.producers.has_ranges())
        .map(|body| (body, checks));
    if let [ResultRule::Repeat(_, count)] = row.sig.results.as_slice() {
        state.meter.cursor.start(RuleSite::Repeat);
        state.repeat(count, outputs.len())?;
    }
    let stop = state.invoke(field(row.m, 6), outputs)?;
    state.reduction(field(row.m, 10))?;
    Ok(stop)
}

impl Eval<'_> {
    fn repeat(&mut self, expr: &Expr, expected: usize) -> Checked<()> {
        let base = self.meter.live;
        self.count(expr, expected)?;
        self.meter.live = base;
        Ok(())
    }
    fn count(&mut self, expr: &Expr, expected: usize) -> Checked<()> {
        let Known(n) = self.eval(expr)?.integer(&self.meter.cursor)? else {
            return Err(self.meter.cursor.invalid("multiplicity"));
        };
        if self.meter.cursor.check_count(n)? != expected {
            return Err(self.meter.cursor.count("declared count"));
        }
        Ok(())
    }
    // Zero terms are valid, unlike zero results from a repeat or emit.
    fn reduction(&mut self, rule: &[u8]) -> Checked<Option<Dim>> {
        if tag(rule) != 1 {
            return Ok(None);
        }
        self.meter.cursor.start(RuleSite::Reduction);
        self.meter.visit()?;
        let base = self.meter.live;
        let value = self.eval(&decode::expr(arg(rule, 0)))?;
        self.meter.live = base;
        match value {
            Number(terms) => Ok(Some(terms)),
            Bool(_) | List(_) | PartialList(_) | Digit(..) | Term(..) | Entry(_) | Factors(_)
            | Open | NoValue => Err(self.meter.cursor.invalid("terms")),
        }
    }
    fn invoke(&mut self, rule: &[u8], outputs: &[Type]) -> Checked<bool> {
        self.meter.cursor.start(RuleSite::Check("invocation"));
        match tag(rule) {
            1 => {
                self.meter.visit()?;
                self.meter.visit()?;
                Ok(false)
            }
            2 => {
                self.meter.visit()?;
                let shapes = self
                    .operands
                    .iter()
                    .cloned()
                    .chain(
                        outputs
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                self.meter.cursor.enter(RuleSite::Member(i));
                                let v = shape(t, &self.meter.cursor);
                                self.meter.cursor.leave();
                                v
                            })
                            .collect::<Checked<Vec<_>>>()?,
                    )
                    .collect::<Vec<_>>();
                for (i, x) in shapes.iter().enumerate() {
                    self.meter.cursor.enter(RuleSite::Member(i));
                    for (j, y) in shapes.iter().enumerate().skip(i + 1) {
                        self.meter.cursor.enter(RuleSite::Member(j));
                        self.meter.extra(x.pairs(y))?;
                        if x.compare(y, &mut self.meter.cursor)? == Known(false) {
                            return Err(self.meter.cursor.shape("elementwise shape"));
                        }
                        self.meter.cursor.leave();
                    }
                    self.meter.cursor.leave();
                }
                for x in &shapes {
                    self.meter.extra(x.len())?;
                }
                self.meter.visit()?;
                Ok(false)
            }
            3 => self.instructions(arg(rule, 0), outputs),
            _ => Err(self.meter.cursor.error("Unsupported", "operation")),
        }
    }
    fn instructions(&mut self, t: &[u8], outputs: &[Type]) -> Checked<bool> {
        let base = self.meter.live;
        let original = self.operands.len();
        let rows = field(t, 1);
        let rounds = if let Some(expr) = emit_count(t)? {
            self.meter.cursor.start(RuleSite::EmitCount);
            self.count(&expr, outputs.len())?;
            Some(outputs.len())
        } else {
            None
        };
        let answer = self.run(rows, outputs, rounds);
        self.meter.live = base;
        self.operands.truncate(original);
        self.locals.clear();
        answer
    }
    fn run(&mut self, rows: &[u8], outputs: &[Type], count: Option<usize>) -> Checked<bool> {
        let mut stop = false;
        let mut empty_axis = false;
        for (index, inst) in items(rows).enumerate() {
            self.meter.cursor.start(RuleSite::Instruction(index));
            self.meter.visit()?;
            let first = arg(inst, 0);
            match tag(inst) {
                0 => {
                    let value = self.eval(&decode::expr(first))?;
                    self.locals.push(value)
                }
                1 => {
                    let base = self.meter.live;
                    let answer = self.eval(&decode::expr(first))?.flag(&self.meter.cursor)?;
                    self.meter.live = base;
                    let fault = decode::fault(arg(inst, 1));
                    if answer == Known(false) {
                        return match fault {
                            Fault::ShapeMismatch => {
                                Err(self.meter.cursor.error("ShapeMismatch", "shape"))
                            }
                            Fault::AxisMissing => {
                                Err(self.meter.cursor.error("AxisMissing", "axis"))
                            }
                            Fault::ElementCount => {
                                Err(self.meter.cursor.error("ElementCount", "elements"))
                            }
                            Fault::NotPermutation => {
                                Err(self.meter.cursor.error("NotPermutation", "axes"))
                            }
                            Fault::SettingInvalid => {
                                Err(self.meter.cursor.error("SettingInvalid", "type"))
                            }
                            Fault::EmptyAxis => {
                                // The registered rules still compute gives independently.
                                // Do not evaluate the guarded view or scalar arguments.
                                empty_axis = true;
                                continue;
                            }
                            _ => Err(self.meter.cursor.invalid("need")),
                        };
                    }
                    stop |= answer != Known(true);
                }
                2 => {
                    let base = self.meter.live;
                    let expected = self.eval(&decode::expr(first))?;
                    for (i, output) in outputs.iter().enumerate() {
                        self.meter.cursor.enter(RuleSite::Member(i));
                        let actual = shape(output, &self.meter.cursor)?;
                        self.meter.visit()?;
                        self.meter.extra(expected.pairs(&actual))?;
                        match expected.compare(&actual, &mut self.meter.cursor)? {
                            Known(true) => (),
                            Known(false) => {
                                return Err(self.meter.cursor.shape("given shape"));
                            }
                            Undecided | State::NoValue => stop = true,
                        }
                        self.meter.cursor.leave();
                    }
                    self.meter.live = base;
                    if empty_axis {
                        return Ok(true);
                    }
                }
                3 => {
                    self.meter.hold(16)?;
                    self.operands.push(List(vec![int(2)]))
                }
                4 => {
                    let args = items(arg(inst, 1))
                        .map(|x| (tag(x), arg(x, 0), decode::expr(arg(x, 1))))
                        .collect::<Vec<_>>();
                    for r in 0..count.unwrap_or(1) {
                        let base = self.meter.live;
                        if count.is_some() {
                            self.meter.cursor.enter(RuleSite::Round(r));
                            self.meter.hold(8)?;
                            self.locals.push(int(r as i64))
                        }
                        let mut views = BTreeMap::new();
                        for (i, (kind, data, expr)) in args.iter().enumerate() {
                            self.meter.cursor.enter(if *kind == 0 {
                                RuleSite::View(i)
                            } else {
                                RuleSite::Scalar(i)
                            });
                            self.meter.visit()?;
                            let value = self.eval(expr)?;
                            if *kind == 0 {
                                let source = self
                                    .operands
                                    .get(unsigned(data) as usize)
                                    .ok_or_else(|| self.meter.cursor.invalid("view input"))?;
                                if let Known(groups) = value.list(&self.meter.cursor)? {
                                    self.meter.extra(source.len())?;
                                    self.meter.extra(value.len())?;
                                    for group in groups {
                                        self.meter.extra(group.len())?;
                                    }
                                    let axes = self.meter.cursor.view(&value, source)?;
                                    if self.body.is_some() {
                                        views.insert(i, axes);
                                    }
                                }
                            } else {
                                stop |= match value.integer(&self.meter.cursor)? {
                                    Undecided | State::NoValue => true,
                                    Known(n) => match decode::dtype(data) {
                                        DType::I32 => i32::try_from(n).is_err(),
                                        DType::I64 => false,
                                        DType::U32 => u32::try_from(n).is_err(),
                                        DType::U64 => n < 0,
                                        _ => return Err(self.meter.cursor.invalid("scalar type")),
                                    },
                                };
                            }
                            self.meter.cursor.leave();
                        }
                        self.meter.cursor.enter(RuleSite::Check("invocation"));
                        if let Some((body, checks)) = &mut self.body {
                            let ys = if count.is_some() {
                                &outputs[r..=r]
                            } else {
                                outputs
                            };
                            self.meter.cursor.checked(
                                "body binding",
                                body.producers.check_use(
                                    checks,
                                    Some(&body.boundary),
                                    ys,
                                    |i, path| {
                                        let [axis] = path else { return None };
                                        match views.get(&i)?.get(*axis as usize)? {
                                            Number(d) => Some(d.clone()),
                                            List(_) | PartialList(_) | Digit(..) | Bool(_)
                                            | Open | NoValue | Factors(_) | Term(..) | Entry(_) => {
                                                None
                                            }
                                        }
                                    },
                                ),
                            )?;
                        }
                        self.meter.visit()?;
                        self.meter.cursor.leave();
                        self.meter.live = base;
                        if count.is_some() {
                            self.meter.cursor.leave();
                            self.locals.pop();
                        }
                    }
                }
                _ => return Err(self.meter.cursor.invalid("instruction")),
            }
        }
        Ok(stop)
    }
}
#[cfg(test)]
fn check(
    t: &[u8],
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
) -> Result<bool> {
    frame(inputs, outputs, settings)?
        .instructions(t, outputs)
        .map_err(Into::into)
}
#[cfg(test)]
fn reduction(
    rule: &[u8],
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
) -> Result<Option<Dim>> {
    frame(inputs, outputs, settings)?
        .reduction(rule)
        .map_err(Into::into)
}
#[cfg(test)]
pub(super) fn test_visits(n: u64) -> Result<()> {
    let mut m = Meter {
        visits: n - 1,
        ..Meter::default()
    };
    m.visit().map_err(Into::into)
}
#[cfg(test)]
pub(super) fn test_limits() -> [Error; 3] {
    [
        test_visits(wire::limit_named("rule_visits") + 1).unwrap_err(),
        Meter::default().extra(u64::MAX).unwrap_err().into(),
        Meter::default().hold(u64::MAX).unwrap_err().into(),
    ]
}
#[cfg(test)]
pub(super) fn test_expression(e: &Expr) -> Result<()> {
    frame(&[], &[], &[])?.eval(e).map(drop).map_err(Into::into)
}

#[cfg(test)]
pub(super) fn test_view(groups: Vec<Vec<(i64, i64)>>, source: &[Dim]) -> Result<()> {
    let gs = groups
        .into_iter()
        .map(|group| {
            List(
                group
                    .into_iter()
                    .map(|(n, s)| Digit(Box::new(int(n)), Box::new(int(s))))
                    .collect(),
            )
        })
        .collect();
    view(
        &List(gs),
        &List(source.iter().cloned().map(Number).collect()),
    )
    .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_and_short_circuiting() {
        use Expr::*;
        let constant = |x| Box::new(Int(x));
        for n in [0, 65537, 1 << 32] {
            assert_eq!(arity(&Int(n), &[]).unwrap_err().name, "PortMismatch")
        }
        assert_eq!(arity(&Int(65536), &[]), Ok(65536));
        assert_eq!(
            arity(&Power(constant(2), constant(-1)), &[]),
            Err(invalid().site(RuleSite::Check("power exponent")))
        );
        let bad = Box::new(Mod(constant(1), constant(0)));
        let yes = Box::new(Equal(constant(1), constant(1)));
        assert_eq!(arity(&Choose(yes, constant(3), bad), &[]), Ok(3));
    }
    #[test]
    fn expression_limits_apply_before_count_expansion() {
        use Expr::*;
        let end = |n| Count(Box::new(Range(Box::new(Int(n)))));
        assert_eq!(arity(&end(256), &[]), Ok(256));
        assert_eq!(
            arity(&end(257), &[]),
            Err(limit().site(RuleSite::Range).site(RuleSite::Child(0)))
        );
        assert_eq!(
            arity(
                &Count(Box::new(List(ExprType::Int, vec![Int(1); 257]))),
                &[]
            ),
            Err(limit()
                .site(RuleSite::Check("list"))
                .site(RuleSite::Child(0)))
        );
        assert_eq!(
            arity(&Local(0), &[]),
            Err(invalid().site(RuleSite::Check("local")))
        );
        assert_eq!(
            arity(&Setting(0), &[]),
            Err(invalid().site(RuleSite::Check("setting")))
        );
        assert_eq!(
            arity(&Add(Box::new(Int(i64::MAX)), Box::new(Int(1))), &[]),
            Err(invalid().site(RuleSite::Check("add")))
        );
        let over = Product(Box::new(List(
            ExprType::Int,
            vec![Int(0), Int(i64::MAX), Int(2)],
        )));
        assert_eq!(arity(&over, &[]).unwrap_err().name, "ProductTooLarge");
    }
    #[test]
    fn nonempty_view_cannot_read_past_last_element() {
        let view_groups = |n| List(vec![List(vec![Digit(Box::new(int(n)), Box::new(int(1)))])]);
        assert!(view(&view_groups(0), &List(vec![int(0)])).is_ok());
        assert!(view(&view_groups(2), &List(vec![int(2)])).is_ok());
        assert_eq!(
            view(&view_groups(3), &List(vec![int(2)])),
            Err(invalid().site(RuleSite::Check("view span")))
        );
    }
    #[test]
    fn no_step_is_read_until_all_extents_are_known_nonzero() {
        // A step which fails conversion makes any premature offset pass observable.
        let deep = (0..crate::MAX_TYPE_DEPTH).fold(Dim::Length(0), |v, _| {
            Dim::Add(Box::new(v), Box::new(Dim::Literal(0)))
        });
        let first = Digit(Box::new(int(1)), Box::new(Number(deep)));
        let groups = |n| {
            List(vec![
                List(vec![first.clone()]),
                List(vec![Digit(Box::new(n), Box::new(int(1)))]),
            ])
        };
        let source = List(vec![int(1)]);
        assert!(view(&groups(int(0)), &source).is_ok());
        assert!(view(&groups(Number(Dim::Length(0))), &source).is_ok());
        assert_eq!(
            view(&groups(int(1)), &source).unwrap_err().name,
            "LimitExceeded"
        );
    }
    fn closed() -> Eval<'static> {
        Eval {
            body: None,
            meter: Meter::default(),
            settings: &[],
            operands: vec![],
            locals: vec![],
            open_depth: 0,
            missing_part: false,
            declared: Open,
        }
    }

    #[test]
    fn only_reached_arithmetic_is_checked() {
        use Expr::*;
        let n = |v| Box::new(Int(v));
        let yes = || Box::new(Equal(n(1), n(1)));
        let no = || Box::new(Equal(n(1), n(0)));
        let bad = || Box::new(Mod(n(1), n(0)));
        let bad_flag = || Box::new(Equal(n(0), bad()));
        let mut env = closed();
        for (cond, expected) in [
            (And(no(), bad_flag()), false),
            (Or(yes(), bad_flag()), true),
        ] {
            assert_eq!(env.eval(&cond).map_err(Error::from), Ok(Bool(expected)));
        }
        for cond in [And(yes(), bad_flag()), Or(no(), bad_flag())] {
            assert_eq!(
                env.eval(&cond).map_err(Error::from),
                Err(invalid()
                    .site(RuleSite::Check("mod divisor"))
                    .site(RuleSite::Child(1))
                    .site(RuleSite::Child(1)))
            );
        }
        assert_eq!(arity(&Choose(no(), bad(), n(1)), &[]), Ok(1));
        assert_eq!(
            arity(&Choose(yes(), bad(), n(1)), &[]),
            Err(invalid()
                .site(RuleSite::Check("mod divisor"))
                .site(RuleSite::Child(1)))
        );
    }

    #[test]
    fn view_bounds_use_the_value_of_a_step_and_of_each_local() {
        use Expr::{Add, Int, Local, Sub};
        let mut env = closed();
        env.locals.push(int(1));
        for i in 0..48 {
            let a = || Box::new(Local(i));
            let next = env.eval(&Add(a(), a())).unwrap();
            env.locals.push(next);
        }
        assert_eq!(env.locals[48], int(1 << 48));
        let source = List(vec![int(2)]);
        for step in [0, 1, 2] {
            let e = Expr::Digit(
                Box::new(Int(2)),
                Box::new(Sub(Box::new(Local(48)), Box::new(Int((1 << 48) - step)))),
            );
            let groups = List(vec![List(vec![env.eval(&e).unwrap()])]);
            assert_eq!(
                view(&groups, &source),
                if step == 2 {
                    Err(invalid().site(RuleSite::Check("view span")))
                } else {
                    Ok(vec![int(2)])
                }
            );
        }
    }

    #[test]
    fn a_failure_at_the_last_permitted_setting_is_reachable() {
        use Expr::{And, Choose, Equal, Find, Int, Not, Or, Range, Stride};
        let n = |x| Box::new(Int(x));
        let is_two = || Box::new(Equal(Box::new(Expr::Setting(0)), n(2)));
        for bad in [
            Find(Box::new(Range(n(2))), n(3)),
            Stride(Box::new(Range(n(1))), n(1)),
        ] {
            let reaches_bad = || Box::new(Equal(Box::new(bad.clone()), n(0)));
            let conditions = [
                Or(is_two(), reaches_bad()),
                And(Box::new(Not(is_two())), reaches_bad()),
                Choose(is_two(), n(1), Box::new(bad.clone())),
            ];
            for condition in conditions {
                for x in [2, 3] {
                    let values = [Some(Setting::Number(DType::U8, vec![x]))];
                    let mut state = Eval {
                        settings: &values,
                        ..closed()
                    };
                    let answer = state.eval(&condition).map_err(Error::from);
                    if x == 2 {
                        answer.unwrap();
                    } else {
                        let check = if matches!(bad, Find(..)) {
                            "find"
                        } else {
                            "stride index"
                        };
                        let e = invalid().site(RuleSite::Check(check));
                        let expected = if matches!(condition, Choose(..)) {
                            e.site(RuleSite::Child(2))
                        } else {
                            e.site(RuleSite::Child(0)).site(RuleSite::Child(1))
                        };
                        assert_eq!(answer, Err(expected));
                    }
                }
            }
        }
    }

    #[test]
    fn loops_append_locals_and_restore_the_earlier_slots() {
        use Expr::{Add, Choose, Each, Equal, Find, Int, Keep, Local, Range};
        let l = |k| Box::new(Local(k));
        let n = |x| Box::new(Int(x));
        let range = || Box::new(Range(n(3)));
        let mut env = closed();
        let first = env
            .eval(&Choose(
                Box::new(Equal(n(0), n(0))),
                n(1),
                Box::new(Find(range(), n(3))),
            ))
            .unwrap();
        env.locals.push(first);
        let kept = Keep(range(), Box::new(Equal(l(1), l(0))));
        assert_eq!(env.eval(&kept), Ok(List(vec![int(1)])));
        let expr = Each(
            range(),
            Box::new(Each(Box::new(kept), Box::new(Add(l(1), l(2))))),
        );
        // Slot 1 is captured from the outer loop, so only that whole
        // group for which the outer value is 1 survives.
        assert_eq!(
            env.eval(&expr),
            Ok(List(vec![
                List(vec![]),
                List(vec![int(1), int(2), int(3)]),
                List(vec![])
            ]))
        );
        let inner = Keep(range(), Box::new(Equal(l(2), l(0))));
        let expr = Each(
            range(),
            Box::new(Each(Box::new(inner), Box::new(Add(l(1), l(2))))),
        );
        assert_eq!(
            env.eval(&expr),
            Ok(List((1..=3).map(|x| List(vec![int(x)])).collect()))
        );
        assert_eq!(env.locals, vec![int(1)]);
        assert_eq!(
            env.eval(&Local(1)).map_err(Error::from),
            Err(invalid().site(RuleSite::Check("local")))
        );
    }

    #[test]
    fn choices_at_each_level_of_a_two_word_view_are_evaluated() {
        use Expr::{Choose, Equal, Int};
        let n = |x| Box::new(Int(x));
        let choose =
            |x: Expr, y: Expr| Choose(Box::new(Equal(n(0), n(0))), Box::new(x), Box::new(y));
        let digit = |s| Expr::Digit(n(2), n(s));
        let group = |d| Expr::List(ExprType::Digit, vec![d]);
        let groups = |g| Expr::List(ExprType::List(Box::new(ExprType::Digit)), vec![g]);
        let source = List(vec![int(2)]);
        for s in [1, 2] {
            let cases = [
                groups(group(choose(digit(s), digit(3)))),
                groups(choose(group(digit(s)), group(digit(3)))),
                choose(groups(group(digit(s))), groups(group(digit(3)))),
            ];
            for expr in cases {
                let value = closed().eval(&expr).unwrap();
                assert_eq!(
                    view(&value, &source),
                    if s == 1 {
                        Ok(vec![int(2)])
                    } else {
                        Err(invalid().site(RuleSite::Check("view span")))
                    }
                );
            }
        }
    }

    #[test]
    fn unchosen_boolean_settings_need_no_expansion() {
        let mut settings = vec![None; 256];
        let branches = (1..256)
            .map(|i| {
                Expr::Choose(
                    Box::new(Expr::Or(
                        Box::new(Expr::Setting(0)),
                        Box::new(Expr::Setting(i)),
                    )),
                    Box::new(Expr::Int(1)),
                    Box::new(Expr::Int(0)),
                )
            })
            .collect();
        let choice = Expr::Product(Box::new(Expr::List(ExprType::Int, branches)));
        settings[0] = Some(Setting::Number(DType::Bool, vec![1]));
        assert_eq!(arity(&choice, &settings), Ok(1));
        settings[0] = Some(Setting::Number(DType::Bool, vec![0]));
        assert_eq!(
            arity(&choice, &settings),
            Err(error("PortMismatch", "open count").site(RuleSite::Check("open count")))
        );
    }

    #[test]
    fn the_last_round_of_a_key_split_keeps_its_actual_number() {
        let key = Type::Key("threefry2x32".into(), 1);
        let m = meaning("core.key/rng_split@1").unwrap().bytes();
        let t = arg(field(m, 6), 0);
        let outputs = vec![key.clone(); 513];
        let settings = [Some(Setting::Number(
            DType::U64,
            513u64.to_le_bytes().to_vec(),
        ))];
        assert_eq!(
            check(t, std::slice::from_ref(&key), &outputs, &settings),
            Ok(false)
        );
        use boundary::sum;
        let mut instructions = items(field(t, 1)).collect::<Vec<_>>();
        let emit = instructions.pop().unwrap();
        let args = arg(emit, 1);
        let scalar = field(args, 1);
        let round = arg(scalar, 1);
        let number = |i: i64| sum(0, &[&i.to_le_bytes()]);
        let bad = sum(18, &[&number(1), &number(0)]);
        for hit in [256, 271, 512, 513] {
            let guard = sum(20, &[round, &number(hit)]);
            let chosen = sum(25, &[&guard, &bad, round]);
            let number_arg = sum(1, &[arg(scalar, 0), &chosen]);
            let changed = sum(4, &[arg(emit, 0), &tuple(&[field(args, 0), &number_arg])]);
            let mut rows = instructions.clone();
            rows.push(&changed);
            let program = tuple(&[field(t, 0), &tuple(&rows)]);
            Value::read("table", &program).unwrap();
            let expected = if hit == 513 {
                Ok(false)
            } else {
                Err(invalid()
                    .site(RuleSite::Check("mod divisor"))
                    .site(RuleSite::Child(1))
                    .site(RuleSite::Scalar(1))
                    .site(RuleSite::Round(hit as usize))
                    .site(RuleSite::Instruction(instructions.len())))
            };
            assert_eq!(
                check(&program, std::slice::from_ref(&key), &outputs, &settings),
                expected
            );
        }
    }
    #[test]
    fn the_reduction_starts_with_no_table_locals() {
        let input = Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: None,
                unit: None,
            },
            [3, 5, 7]
                .into_iter()
                .map(|d| Axis {
                    dim: Dim::Literal(d),
                    role: AxisRole::None,
                })
                .collect(),
        );
        let sum = meaning("core.tensor/reduce_sum@1").unwrap().bytes();
        let rule = field(sum, 10);
        assert_eq!(
            reduction(
                rule,
                std::slice::from_ref(&input),
                std::slice::from_ref(&input),
                &[Some(Setting::Axes(vec![0, 2]))]
            ),
            Ok(Some(Dim::Literal(21)))
        );
        assert_eq!(
            reduction(
                rule,
                std::slice::from_ref(&input),
                std::slice::from_ref(&input),
                &[Some(Setting::Axes(vec![3]))]
            ),
            Err(invalid()
                .site(RuleSite::Check("at index"))
                .site(RuleSite::Child(1))
                .site(RuleSite::Iteration(0))
                .site(RuleSite::Child(0))
                .site(RuleSite::Reduction))
        );
        let matmul = meaning("core.tensor/matmul@1").unwrap().bytes();
        assert_eq!(
            reduction(
                field(matmul, 10),
                std::slice::from_ref(&input),
                std::slice::from_ref(&input),
                &[]
            ),
            Ok(Some(Dim::Literal(5)))
        );

        let Type::Tensor(precision, mut axes) = input else {
            unreachable!()
        };
        axes[1].dim = Dim::Literal(0);
        let empty = Type::Tensor(precision, axes);
        assert_eq!(
            reduction(
                rule,
                std::slice::from_ref(&empty),
                std::slice::from_ref(&empty),
                &[Some(Setting::Axes(vec![1]))]
            ),
            Ok(Some(Dim::Literal(0)))
        );
    }
}

#[cfg(test)]
mod counts;
