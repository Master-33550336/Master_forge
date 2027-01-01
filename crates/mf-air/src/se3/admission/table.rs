//! Evaluate the expressions of registered tables. Unknown dimensions keep
//! their identity when copied through lists, locals and products.
use super::*;
mod meter;
use crate::v3_types::Comparison::{False, True, Unknown};
use meter::Meter;
use std::rc::Rc;
fn invalid() -> Error {
    error("DefinitionInvalid", "rule")
}
fn large() -> Error {
    error("ProductTooLarge", "i64")
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Item {
    Number(Dim),
    Bool(Comparison),
    List(Vec<Item>),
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
use Item::{Bool, Digit, Entry, Factors, List, NoValue, Number, Open, Term};
fn term(e: &Expr, args: impl Into<Rc<[Item]>>) -> Item {
    Term(std::mem::discriminant(e), args.into())
}
fn identical(a: &[Item], b: &[Item]) -> Result<bool> {
    if a.len() != b.len() {
        return Ok(false);
    }
    for (x, y) in a.iter().zip(b) {
        if x.compare(y)? != True {
            return Ok(false);
        }
    }
    Ok(true)
}
fn same_factors(a: &[Item], b: &[Item]) -> Result<bool> {
    if a.len() != b.len() {
        return Ok(false);
    }
    let mut right = b.iter().collect::<Vec<_>>();
    for x in a {
        let mut found = None;
        for (i, y) in right.iter().enumerate() {
            if x.compare(y)? == True {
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
fn truth(x: bool) -> Item {
    Bool(if x { True } else { False })
}
impl Item {
    fn has_value(&self) -> bool {
        match self {
            NoValue => false,
            List(entries) => entries.iter().all(Self::has_value),
            _ => true,
        }
    }
    fn compare(&self, rhs: &Self) -> Result<Comparison> {
        if !self.has_value() || !rhs.has_value() {
            return Ok(Unknown);
        }
        Ok(match (self, rhs) {
            (Number(a), Number(b)) => a.compare(b)?,
            (List(a), List(b)) => {
                if a.len() != b.len() {
                    return Ok(False);
                }
                let mut ans = True;
                for (x, y) in a.iter().zip(b) {
                    match x.compare(y)? {
                        False => return Ok(False),
                        Unknown => ans = Unknown,
                        _ => (),
                    }
                }
                ans
            }
            (Term(x, a), Term(y, b)) if x == y && identical(a, b)? => True,
            (Entry(i), Entry(j)) if i == j => True,
            (Factors(a), Factors(b)) if same_factors(a, b)? => True,
            (Term(..) | Entry(_) | Factors(_), _) | (_, Term(..) | Entry(_) | Factors(_)) => {
                Unknown
            }
            (Open, _) | (_, Open) | (Bool(Unknown), _) | (_, Bool(Unknown)) => Unknown,
            (Bool(a), Bool(b)) => {
                if a == b {
                    True
                } else {
                    False
                }
            }
            (Digit(a, b), Digit(c, d)) => match (a.compare(c)?, b.compare(d)?) {
                (False, _) | (_, False) => False,
                (True, True) => True,
                _ => Unknown,
            },
            _ => return Err(invalid()),
        })
    }
    fn integer(&self) -> Result<Option<i64>> {
        match self {
            Number(Dim::Literal(x)) => Ok(Some(*x)),
            Number(d) => Ok(d.constant()?),
            NoValue | Open | Term(..) | Entry(_) | Factors(_) => Ok(None),
            _ => Err(invalid()),
        }
    }
    fn flag(&self) -> Result<Comparison> {
        match self {
            Bool(x) => Ok(*x),
            NoValue | Open | Term(..) | Entry(_) => Ok(Unknown),
            _ => Err(invalid()),
        }
    }
    fn open_list(&self) -> bool {
        matches!(self, NoValue | Open | Term(..) | Entry(_))
    }
    fn list(&self) -> Result<&[Item]> {
        match self {
            List(l) => Ok(l),
            _ => Err(invalid()),
        }
    }
}
fn product(values: &[Item]) -> Result<Item> {
    let mut factors = vec![];
    let mut other = vec![];
    for item in values {
        let terms = match item {
            Factors(f) => f.as_ref(),
            _ => std::slice::from_ref(item),
        };
        for v in terms {
            match v {
                Number(x) => factors.push(x.clone()),
                Term(..) | Entry(_) => other.push(v.clone()),
                Open | NoValue => other.push(v.clone()),
                _ => return Err(invalid()),
            }
        }
    }
    let value = dimension_product(factors)?;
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
    match value.integer()? {
        Some(0) => return Ok(int(0)),
        Some(1) => (),
        _ => other.push(value),
    }
    if other.len() == 1 {
        return Ok(other.pop().unwrap());
    }
    Ok(Factors(other.into()))
}
fn dimension_product(factors: Vec<Dim>) -> Result<Item> {
    Dim::check_product(&factors)?;
    let mut coefficient = 1i64;
    let mut other = vec![];
    for factor in factors {
        if let Dim::Literal(n) = factor {
            coefficient = coefficient.checked_mul(n).ok_or_else(large)?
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
fn shape(t: &Type) -> Result<Item> {
    if matches!(t, Type::Key(..)) {
        return Ok(List(vec![]));
    }
    let Type::Tensor(_, axes) = t else {
        return Err(error("ShapeMismatch", "shape"));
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
impl Error {
    fn product_site(self, site: RuleSite) -> Self {
        if self.name == "ProductTooLarge" {
            self.site(site)
        } else {
            self
        }
    }
}
impl Eval<'_> {
    fn setting(&self, k: u64) -> Result<Item> {
        let read = |d, b: &[u8]| {
            settings::number(d, b)
                .and_then(|x| i64::try_from(x).ok())
                .map(int)
                .ok_or_else(invalid)
        };
        let Some(value) = self.settings.get(k as usize).ok_or_else(invalid)? else {
            return Ok(Open);
        };
        match value {
            Setting::Number(DType::Bool, b) => Ok(truth(b == &[1])),
            Setting::Number(d, b) => read(*d, b),
            Setting::Numbers(d, v) => {
                Ok(List(v.iter().map(|b| read(*d, b)).collect::<Result<_>>()?))
            }
            Setting::Axes(v) => Ok(List(v.iter().map(|&n| int(n.into())).collect())),
            Setting::Length(d) => Ok(Number(d.clone())),
            _ => Err(invalid()),
        }
    }
    fn eval(&mut self, e: &Expr) -> Result<Item> {
        // Each frame sees only its own reached children. Keep constructed
        // lists intact so that product admission still sees all factors.
        let outer = std::mem::take(&mut self.missing_part);
        let value = self.measured(e);
        let missing = std::mem::replace(&mut self.missing_part, outer);
        match value {
            Ok(_) if missing && !matches!(e, Expr::List(..)) => Ok(NoValue),
            other => other,
        }
    }
    fn measured(&mut self, e: &Expr) -> Result<Item> {
        // Section 13.1 step 5 enforces generated-list lengths but the
        // three expansion counters start at step 11, after constraints.
        if self.meter.arity_only {
            return self.compute(e, &mut 0);
        }
        let base = self.meter.live;
        self.meter.visit()?;
        self.meter.hold(8)?;
        let mut extra = 0;
        let result = self.compute(e, &mut extra);
        if let Ok(value) = &result {
            let bytes = value.bytes()?;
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
    fn child(&mut self, e: &Expr, index: usize) -> Result<Item> {
        let value = self
            .eval(e)
            .map_err(|err| err.product_site(RuleSite::Child(index)))?;
        self.missing_part |= !value.has_value();
        Ok(value)
    }

    // An undecided branch can contain a calculation with no value. Its
    // completed work still counts, and a limit is never a branch result.
    fn arm(&mut self, expr: &Expr, index: usize) -> Result<Item> {
        match self.child(expr, index) {
            Err(e) if matches!(e.name, "DefinitionInvalid" | "ProductTooLarge") => {
                self.missing_part = true;
                Ok(NoValue)
            }
            other => other,
        }
    }

    fn compute(&mut self, e: &Expr, extra: &mut u64) -> Result<Item> {
        Ok(match e {
            Expr::Int(n) => int(*n),
            Expr::Local(i) => self.locals.get(*i as usize).ok_or_else(invalid)?.clone(),
            Expr::Setting(k) => self.setting(*k)?,
            Expr::Declared => self.declared.clone(),
            Expr::Shape(k) => self.operands.get(*k as usize).ok_or_else(invalid)?.clone(),
            Expr::List(_, v) if v.len() as u64 > wire::limit_named("rule_items") => {
                return Err(limit());
            }
            Expr::List(_, v) => List(
                v.iter()
                    .enumerate()
                    .map(|(i, x)| self.child(x, i))
                    .collect::<Result<_>>()?,
            ),
            Expr::Range(x) => {
                let end = self.child(x, 0)?;
                let Some(n) = end.integer()? else {
                    return Ok(term(e, [end]));
                };
                if n < 0 {
                    return Err(invalid());
                }
                if n as u64 > wire::limit_named("rule_items") {
                    return Err(limit());
                }
                List((0..n).map(int).collect())
            }
            Expr::Each(xs, body) | Expr::Keep(xs, body) => {
                let values = self.child(xs, 0)?;
                *extra = values.len();
                if values.open_list() {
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
                let mut unknown = false;
                let mut tests = vec![];
                let mut out = vec![];
                for (i, x) in values.list()?.iter().enumerate() {
                    if !self.meter.arity_only {
                        self.meter.hold(8)?;
                    }
                    self.locals.push(x.clone());
                    let entry = self
                        .child(body, 1)
                        .map_err(|err| err.product_site(RuleSite::Iteration(i)));
                    self.locals.pop();
                    if !self.meter.arity_only {
                        self.meter.live -= 8;
                    }
                    let entry = entry?;
                    if matches!(e, Expr::Each(..)) {
                        out.push(entry)
                    } else {
                        let flag = entry.flag()?;
                        tests.push(entry);
                        match flag {
                            True => out.push(x.clone()),
                            False => (),
                            Unknown => unknown = true,
                        }
                    }
                }
                if unknown {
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
                let Some(i) = index.integer()? else {
                    return Ok(term(e, [values, index]));
                };
                if values.open_list() {
                    return Ok(term(e, [values, index]));
                }
                let l = values.list()?;
                let i = usize::try_from(i).map_err(|_| invalid())?;
                let item = l.get(i).ok_or_else(invalid)?;
                if matches!(e, Expr::Stride(..)) {
                    let tail = &l[i + 1..];
                    *extra = extra.checked_add(tail.len() as u64).ok_or_else(limit)?;
                    product(tail)?
                } else {
                    item.clone()
                }
            }
            Expr::Count(xs) | Expr::Product(xs) | Expr::Permutation(xs) => {
                let values = self.child(xs, 0)?;
                if values.open_list() {
                    return Ok(term(e, [values]));
                }
                let l = values.list()?;
                if !matches!(e, Expr::Count(_)) {
                    *extra = values.len();
                }
                match e {
                    Expr::Count(_) => int(l.len() as i64),
                    Expr::Product(_) => product(l)?,
                    _ => {
                        let mut seen = BTreeSet::new();
                        for x in l {
                            let Some(i) = x.integer()? else {
                                return Ok(term(e, [values]));
                            };
                            if i < 0 || i as usize >= l.len() || !seen.insert(i) {
                                return Ok(Bool(False));
                            }
                        }
                        Bool(True)
                    }
                }
            }
            Expr::Find(xs, value) => {
                let l = self.child(xs, 0)?;
                let v = self.child(value, 1)?;
                if l.open_list() {
                    return Ok(term(e, [l, v]));
                }
                for (i, x) in l.list()?.iter().enumerate() {
                    *extra = i as u64 + 1;
                    match x.compare(&v)? {
                        True => return Ok(int(i as i64)),
                        Unknown => return Ok(term(e, [l, v])),
                        False => (),
                    }
                }
                return Err(invalid());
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
                    return product(&[a, b]);
                }
                if let (Some(x), Some(y)) = (a.integer()?, b.integer()?) {
                    int(match e {
                        Expr::Add(..) => x.checked_add(y),
                        Expr::Sub(..) => x.checked_sub(y),
                        Expr::Mod(..) if y > 0 => Some(x.rem_euclid(y)),
                        Expr::Power(..) if y >= 0 => super::power(x, y),
                        Expr::Less(..) => return Ok(truth(x < y)),
                        _ => return Err(invalid()),
                    }
                    .ok_or_else(invalid)?)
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
                match left.compare(&right)? {
                    Unknown => term(e, [left, right]),
                    result => Bool(result),
                }
            }
            Expr::And(a, b) | Expr::Or(a, b) => {
                let stop = if matches!(e, Expr::And(..)) {
                    False
                } else {
                    True
                };
                let x = self.child(a, 0)?;
                if x.flag()? == stop {
                    return Ok(Bool(stop));
                }
                let y = if x.flag()? == Unknown {
                    self.arm(b, 1)?
                } else {
                    self.child(b, 1)?
                };
                if y.flag()? == stop {
                    Bool(stop)
                } else if x.flag()? == Unknown || y.flag()? == Unknown {
                    term(e, [x, y])
                } else {
                    y
                }
            }
            Expr::Not(x) => {
                let v = self.child(x, 0)?;
                match v.flag()? {
                    True => Bool(False),
                    False => Bool(True),
                    Unknown => term(e, [v]),
                }
            }
            Expr::Choose(c, a, b) => {
                let test = self.child(c, 0)?;
                match test.flag()? {
                    True => self.child(a, 1)?,
                    False => self.child(b, 2)?,
                    Unknown => term(e, [test, self.arm(a, 1)?, self.arm(b, 2)?]),
                }
            }
            Expr::Bits(x, i, n) => {
                let args = [self.child(x, 0)?, self.child(i, 1)?, self.child(n, 2)?];
                let (Some(x), Some(i), Some(n)) =
                    (args[0].integer()?, args[1].integer()?, args[2].integer()?)
                else {
                    return Ok(term(e, args));
                };
                if x < 0 || i < 0 || n < 0 || i >= 64 || n > 64 - i {
                    return Err(invalid());
                }
                int(((x as u64 >> i) & (u64::MAX.checked_shr((64 - n) as u32).unwrap_or(0))) as i64)
            }
            Expr::Digit(a, b) => {
                let x = self.child(a, 0)?;
                let y = self.child(b, 1)?;
                if x.integer()?.is_some_and(|v| v < 0) || y.integer()?.is_some_and(|v| v < 0) {
                    return Err(invalid());
                }
                Digit(Box::new(x), Box::new(y))
            }
        })
    }
}
pub(super) fn emit_count(table: &[u8]) -> Result<Option<Expr>> {
    let emit = items(field(table, 1)).last().ok_or_else(invalid)?;
    if tag(emit) != 4 {
        return Err(invalid());
    }
    Ok(some(arg(emit, 0)).map(decode::expr))
}
fn check_count(count: i64) -> Result<usize> {
    if count < 1 || count as u64 > wire::limit_named("results") {
        return Err(error("PortMismatch", "count"));
    }
    Ok(count as usize)
}
pub(super) fn arity(e: &Expr, settings: &[Option<Setting>]) -> Result<usize> {
    let mut eval = Eval {
        body: None,
        meter: Meter {
            arity_only: true,
            ..Meter::default()
        },
        settings,
        locals: vec![],
        open_depth: 0,
        missing_part: false,
        operands: vec![],
        declared: Open,
    };
    let count = eval
        .eval(e)?
        .integer()?
        .ok_or_else(|| error("PortMismatch", "open count"))?;
    check_count(count)
}

fn view(groups: &Item, shape: &Item) -> Result<Vec<Item>> {
    let mut axes = vec![];
    let mut span = 0i128;
    let mut empty = false;
    let mut known = true;
    for group in groups.list()? {
        let mut extents = vec![];
        for d in group.list()? {
            let Digit(n, step) = d else {
                return Err(invalid());
            };
            extents.push(n.as_ref().clone());
            match (n.integer()?, step.integer()?) {
                (Some(0), _) => empty = true,
                (Some(n), Some(s)) => {
                    span = span
                        .checked_add(i128::from(n - 1) * i128::from(s))
                        .ok_or_else(invalid)?
                }
                _ => known = false,
            }
        }
        axes.push(product(&extents)?);
    }
    if !empty
        && known
        && let Some(count) = product(shape.list()?)?.integer()?
        && span >= i128::from(count)
    {
        return Err(invalid());
    }
    Ok(axes)
}
fn frame<'a>(
    inputs: &[Type],
    outputs: &[Type],
    settings: &'a [Option<Setting>],
) -> Result<Eval<'a>> {
    Ok(Eval {
        body: None,
        meter: Meter::initial(inputs, outputs, settings)?,
        locals: vec![],
        open_depth: 0,
        missing_part: false,
        settings,
        operands: inputs
            .iter()
            .map(|x| {
                if matches!(x, Type::Key(..)) {
                    Ok(Open)
                } else {
                    shape(x)
                }
            })
            .collect::<Result<_>>()?,
        declared: outputs.first().map(shape).transpose()?.unwrap_or(Open),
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
    let mut state = frame(inputs, outputs, row.settings)?;
    state.body = row
        .body
        .filter(|b| b.producers.has_ranges())
        .map(|body| (body, checks));
    if let [ResultRule::Repeat(_, count)] = row.sig.results.as_slice() {
        state
            .repeat(count, outputs.len())
            .map_err(|e| e.product_site(RuleSite::Repeat))?;
    }
    let stop = state.invoke(field(row.m, 6), outputs)?;
    state.reduction(field(row.m, 10))?;
    Ok(stop)
}

impl Eval<'_> {
    fn repeat(&mut self, expr: &Expr, expected: usize) -> Result<()> {
        let base = self.meter.live;
        self.count(expr, expected)?;
        self.meter.live = base;
        Ok(())
    }
    fn count(&mut self, expr: &Expr, expected: usize) -> Result<()> {
        let n = self.eval(expr)?.integer()?.ok_or_else(invalid)?;
        if check_count(n)? != expected {
            return Err(error("PortMismatch", "count"));
        }
        Ok(())
    }
    // Zero terms are valid, unlike zero results from a repeat or emit.
    fn reduction(&mut self, rule: &[u8]) -> Result<Option<Dim>> {
        if tag(rule) != 1 {
            return Ok(None);
        }
        self.meter.visit()?;
        let base = self.meter.live;
        let value = self.eval(&decode::expr(arg(rule, 0)))?;
        self.meter.live = base;
        match value {
            Number(terms) => Ok(Some(terms)),
            _ => Err(invalid()),
        }
    }
    fn invoke(&mut self, rule: &[u8], outputs: &[Type]) -> Result<bool> {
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
                    .chain(outputs.iter().map(shape).collect::<Result<Vec<_>>>()?)
                    .collect::<Vec<_>>();
                for (i, x) in shapes.iter().enumerate() {
                    for y in &shapes[i + 1..] {
                        self.meter.extra(x.pairs(y))?;
                        if x.compare(y)? == False {
                            return Err(error("ShapeMismatch", "shape"));
                        }
                    }
                }
                for x in &shapes {
                    self.meter.extra(x.len())?;
                }
                self.meter.visit()?;
                Ok(false)
            }
            3 => self.instructions(arg(rule, 0), outputs),
            _ => Err(unsupported()),
        }
    }
    fn instructions(&mut self, t: &[u8], outputs: &[Type]) -> Result<bool> {
        let base = self.meter.live;
        let original = self.operands.len();
        let rows = field(t, 1);
        let rounds = if let Some(expr) = emit_count(t)? {
            self.count(&expr, outputs.len())
                .map_err(|e| e.product_site(RuleSite::EmitCount))?;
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
    fn run(&mut self, rows: &[u8], outputs: &[Type], count: Option<usize>) -> Result<bool> {
        let mut stop = false;
        let mut empty_axis = false;
        for (index, inst) in items(rows).enumerate() {
            let at = |err: Error| err.product_site(RuleSite::Instruction(index));
            self.meter.visit()?;
            let first = arg(inst, 0);
            match tag(inst) {
                0 => {
                    let value = self.eval(&decode::expr(first)).map_err(at)?;
                    self.locals.push(value)
                }
                1 => {
                    let base = self.meter.live;
                    let answer = self.eval(&decode::expr(first)).map_err(at)?.flag()?;
                    self.meter.live = base;
                    let fault = decode::fault(arg(inst, 1));
                    if answer == False {
                        return match fault {
                            Fault::ShapeMismatch => Err(error("ShapeMismatch", "shape")),
                            Fault::AxisMissing => Err(error("AxisMissing", "axis")),
                            Fault::ElementCount => Err(error("ElementCount", "elements")),
                            Fault::NotPermutation => Err(error("NotPermutation", "axes")),
                            Fault::SettingInvalid => Err(error("SettingInvalid", "type")),
                            Fault::EmptyAxis => {
                                // The registered rules still compute gives independently.
                                // Do not evaluate the guarded view or scalar arguments.
                                empty_axis = true;
                                continue;
                            }
                            _ => Err(invalid()),
                        };
                    }
                    stop |= answer != True;
                }
                2 => {
                    let base = self.meter.live;
                    let expected = self.eval(&decode::expr(first)).map_err(at)?;
                    for output in outputs {
                        let actual = shape(output)?;
                        self.meter.visit()?;
                        self.meter.extra(expected.pairs(&actual))?;
                        match expected.compare(&actual)? {
                            True => (),
                            False => return Err(error("ShapeMismatch", "shape")),
                            Unknown => stop = true,
                        }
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
                            self.meter.hold(8)?;
                            self.locals.push(int(r as i64))
                        }
                        let mut views = BTreeMap::new();
                        for (i, (kind, data, expr)) in args.iter().enumerate() {
                            self.meter.visit()?;
                            let value = self.eval(expr).map_err(|err| {
                                let err = err.product_site(RuleSite::Child(i));
                                at(if count.is_some() {
                                    err.product_site(RuleSite::Round(r))
                                } else {
                                    err
                                })
                            })?;
                            if *kind == 0 {
                                let source = self
                                    .operands
                                    .get(unsigned(data) as usize)
                                    .ok_or_else(invalid)?;
                                if let List(groups) = &value {
                                    self.meter.extra(source.len())?;
                                    self.meter.extra(value.len())?;
                                    for group in groups {
                                        self.meter.extra(group.len())?;
                                    }
                                    let axes = view(&value, source)?;
                                    if self.body.is_some() {
                                        views.insert(i, axes);
                                    }
                                }
                            } else {
                                stop |= match value.integer()? {
                                    None => true,
                                    Some(n) => match decode::dtype(data) {
                                        DType::I32 => i32::try_from(n).is_err(),
                                        DType::I64 => false,
                                        DType::U32 => u32::try_from(n).is_err(),
                                        DType::U64 => n < 0,
                                        _ => return Err(invalid()),
                                    },
                                };
                            }
                        }
                        if let Some((body, checks)) = &mut self.body {
                            let ys = if count.is_some() {
                                &outputs[r..=r]
                            } else {
                                outputs
                            };
                            body.producers.check_use(
                                checks,
                                Some(&body.boundary),
                                ys,
                                |i, path| {
                                    let [axis] = path else { return None };
                                    match views.get(&i)?.get(*axis as usize)? {
                                        Number(d) => Some(d.clone()),
                                        _ => None,
                                    }
                                },
                            )?;
                        }
                        self.meter.visit()?;
                        self.meter.live = base;
                        if count.is_some() {
                            self.locals.pop();
                        }
                    }
                }
                _ => return Err(invalid()),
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
    frame(inputs, outputs, settings)?.instructions(t, outputs)
}
#[cfg(test)]
fn reduction(
    rule: &[u8],
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
) -> Result<Option<Dim>> {
    frame(inputs, outputs, settings)?.reduction(rule)
}
#[cfg(test)]
pub(super) fn test_visits(n: u64) -> Result<()> {
    let mut m = Meter {
        visits: n - 1,
        ..Meter::default()
    };
    m.visit()
}
#[cfg(test)]
pub(super) fn test_expression(e: &Expr) -> Result<()> {
    frame(&[], &[], &[])?.eval(e).map(drop)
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
            Err(invalid())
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
        assert_eq!(arity(&end(257), &[]), Err(limit()));
        assert_eq!(
            arity(
                &Count(Box::new(List(ExprType::Int, vec![Int(1); 257]))),
                &[]
            ),
            Err(limit())
        );
        assert_eq!(arity(&Local(0), &[]), Err(invalid()));
        assert_eq!(arity(&Setting(0), &[]), Err(invalid()));
        assert_eq!(
            arity(&Add(Box::new(Int(i64::MAX)), Box::new(Int(1))), &[]),
            Err(invalid())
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
        assert_eq!(view(&view_groups(3), &List(vec![int(2)])), Err(invalid()));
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
            assert_eq!(env.eval(&cond), Ok(truth(expected)));
        }
        for cond in [And(yes(), bad_flag()), Or(no(), bad_flag())] {
            assert_eq!(env.eval(&cond), Err(invalid()));
        }
        assert_eq!(arity(&Choose(no(), bad(), n(1)), &[]), Ok(1));
        assert_eq!(arity(&Choose(yes(), bad(), n(1)), &[]), Err(invalid()));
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
                    Err(invalid())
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
                    let answer = state.eval(&condition);
                    if x == 2 {
                        answer.unwrap();
                    } else {
                        assert_eq!(answer, Err(invalid()));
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
        assert_eq!(env.eval(&Local(1)), Err(invalid()));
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
                        Err(invalid())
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
            Err(error("PortMismatch", "open count"))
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
                Err(invalid())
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
            Err(invalid())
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
