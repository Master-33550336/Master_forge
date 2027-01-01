//! Phase four. Each part uses the same traversal for intervals and concrete
//! replay. Only a concrete run on an admitted input can refute a definition.
use super::*;
use std::rc::Rc;

mod domain;
mod expr;
mod rule;

type Step<T> = std::result::Result<T, Stop>;
#[derive(Debug)]
enum Stop {
    Excluded,
    Check(Dependency, Located),
    Exhausted(Option<Bound>),
}
#[derive(Debug)]
enum Bound {
    Lower,
    Upper,
}
impl Stop {
    fn at_bound(self, bound: Bound) -> Self {
        match self {
            Stop::Exhausted(None) => Stop::Exhausted(Some(bound)),
            other => other,
        }
    }
}

#[cfg(test)]
fn invalid() -> Error {
    error("DefinitionInvalid", "rule")
}
#[cfg(test)]
fn exhausted() -> Error {
    error("LimitExceeded", "definition proof")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span(i128, i128);
impl Span {
    fn point(n: i128) -> Self {
        Self(n, n)
    }
    fn single(self) -> bool {
        self.0 == self.1
    }
    fn mul(self, rhs: Self) -> Self {
        let p = [
            self.0 * rhs.0,
            self.0 * rhs.1,
            self.1 * rhs.0,
            self.1 * rhs.1,
        ];
        Self(*p.iter().min().unwrap(), *p.iter().max().unwrap())
    }
    fn absolute(self) -> Self {
        Self(self.0.max(-self.1).max(1), self.1.max(-self.0).max(1))
    }
}
const MAX: i128 = i64::MAX as i128;
const MIN: i128 = i64::MIN as i128;
const AXIS: Span = Span(0, MAX);

// Only the least varying coordinate of a union is ever queried. Keep its
// interval as well as its address. Rebuild both at every restart.
#[derive(Clone, Copy, Debug)]
struct Dependency(u64, Span);
const NONE: Dependency = Dependency(u64::MAX, Span(0, 0));
impl Dependency {
    fn or(self, other: Self) -> Self {
        if self.0 <= other.0 { self } else { other }
    }
    fn check(self, ok: bool, e: Located) -> Step<()> {
        if ok {
            Ok(())
        } else {
            Err(Stop::Check(self, e))
        }
    }
}

#[derive(Clone)]
struct Value {
    id: u64,
    dep: Dependency,
    kind: Kind,
}
#[derive(Clone)]
enum Kind {
    Number(Span),
    Truth(Option<bool>),
    List(Span, Rc<[Value]>, bool),
    Digit(Rc<[Value; 2]>),
}
impl Value {
    fn span(&self) -> Span {
        match self.kind {
            Kind::Number(v) => v,
            _ => unreachable!(),
        }
    }
    fn fixed(&self, cursor: &Cursor) -> Step<i128> {
        let n = self.span();
        self.dep
            .check(n.single(), cursor.invalid("fixed integer"))?;
        Ok(n.0)
    }
    fn truth(&self) -> Option<bool> {
        match self.kind {
            Kind::Truth(t) => t,
            _ => unreachable!(),
        }
    }
    fn decide(&self, cursor: &Cursor) -> Step<bool> {
        self.truth()
            .ok_or(Stop::Check(self.dep, cursor.invalid("decision")))
    }
    fn len(&self) -> Span {
        match self.kind {
            Kind::List(n, ..) => n,
            _ => unreachable!(),
        }
    }
    fn items(&self, cursor: &Cursor) -> Step<&[Value]> {
        self.dep
            .check(self.len().single(), cursor.invalid("fixed list"))?;
        match &self.kind {
            Kind::List(_, v, _) => Ok(v),
            _ => unreachable!(),
        }
    }
    fn digit(&self) -> &[Value; 2] {
        match &self.kind {
            Kind::Digit(d) => d,
            _ => unreachable!(),
        }
    }
    fn within(&self, range: Span, e: Located) -> Step<()> {
        let v = self.span();
        self.dep.check(v.0 >= range.0 && v.1 <= range.1, e)
    }
}
#[derive(Default)]
struct Meter {
    used: u64,
    cap: u64,
}
impl Meter {
    fn charge(&mut self) -> Step<()> {
        if self.used == self.cap {
            return Err(Stop::Exhausted(None));
        }
        self.used += 1;
        Ok(())
    }
}
type Bounds = BTreeMap<u64, Span>;
struct Run<'a> {
    meter: &'a mut Meter,
    bounds: &'a Bounds,
    replay: bool,
    first: Dependency,
    cursor: Cursor,
    next: u64,
    settings: Vec<Value>,
    length_settings: BTreeMap<u64, Value>,
    absent: BTreeSet<usize>,
    wide: BTreeSet<usize>,
    lengths: Vec<Value>,
    operands: Vec<Value>,
    results: Vec<Value>,
    locals: Vec<Value>,
}
impl<'a> Run<'a> {
    fn new(meter: &'a mut Meter, bounds: &'a Bounds, replay: bool) -> Self {
        Self {
            meter,
            bounds,
            replay,
            first: NONE,
            cursor: Cursor::default(),
            next: 0,
            settings: vec![],
            length_settings: BTreeMap::new(),
            absent: BTreeSet::new(),
            wide: BTreeSet::new(),
            lengths: vec![],
            operands: vec![],
            results: vec![],
            locals: vec![],
        }
    }
    fn charge(&mut self) -> Step<()> {
        self.meter.charge()
    }
    fn value(&mut self, kind: Kind, dep: Dependency) -> Value {
        self.next += 1;
        Value {
            id: self.next,
            dep,
            kind,
        }
    }
    fn num(&mut self, n: Span, d: Dependency) -> Value {
        self.value(Kind::Number(n), d)
    }
    fn int(&mut self, n: i128) -> Value {
        self.num(Span::point(n), NONE)
    }
    fn list(&mut self, values: Vec<Value>, d: Dependency) -> Value {
        let d = values.iter().fold(d, |d, x| d.or(x.dep));
        self.value(
            Kind::List(Span::point(values.len() as i128), values.into(), false),
            d,
        )
    }
    fn equal(&mut self, x: &Value, y: &Value) -> Step<Option<bool>> {
        self.charge()?;
        if x.id == y.id {
            return Ok(Some(true));
        }
        let (xs, ys): (&[Value], &[Value]) = match (&x.kind, &y.kind) {
            (Kind::Number(a), Kind::Number(b)) => {
                return Ok(if a.1 < b.0 || b.1 < a.0 {
                    Some(false)
                } else if a.single() && b.single() {
                    Some(true)
                } else {
                    None
                });
            }
            (Kind::Truth(a), Kind::Truth(b)) => return Ok(a.zip(*b).map(|(i, j)| i == j)),
            (Kind::Digit(a), Kind::Digit(b)) => (a.as_ref(), b.as_ref()),
            (Kind::List(a, x, _), Kind::List(b, y, _)) => {
                if !a.single() || !b.single() {
                    return Ok(None);
                }
                if a != b {
                    return Ok(Some(false));
                }
                (x, y)
            }
            _ => return Ok(Some(false)),
        };
        let mut answer = Some(true);
        for (a, b) in xs.iter().zip(ys) {
            match self.equal(a, b)? {
                Some(false) => return Ok(Some(false)),
                None => answer = None,
                _ => (),
            }
        }
        Ok(answer)
    }
    fn product<'b>(
        &mut self,
        values: impl IntoIterator<Item = &'b Value>,
        d: Dependency,
    ) -> Step<Value> {
        let mut bound = Span::point(1);
        let mut value = bound;
        for x in values {
            self.charge()?;
            bound = bound.mul(x.span().absolute());
            if bound.0 > MAX {
                return Err(Stop::Excluded);
            }
            d.check(bound.1 <= MAX, self.cursor.invalid("product bound"))?;
            value = value.mul(x.span());
        }
        Ok(self.num(value, d))
    }
}

fn tree(meter: &mut Meter, domain: bool, run: impl Fn(&mut Run<'_>) -> Step<()>) -> Step<()> {
    from_box(meter, domain, Bounds::new(), run)
}
fn from_box(
    meter: &mut Meter,
    domain: bool,
    mut bounds: Bounds,
    run: impl Fn(&mut Run<'_>) -> Step<()>,
) -> Step<()> {
    // Store changes, not a copy of every ancestor box. Restoring a parent
    // after the upper child takes no event.
    enum Pending {
        Upper(u64, Span),
        Restore(u64, Option<Span>),
    }
    let mut pending = vec![];

    loop {
        let mut partial = Run::new(meter, &bounds, false);
        partial.charge()?;
        let check = match run(&mut partial) {
            Ok(()) if domain => Some(NONE),
            Ok(()) | Err(Stop::Excluded) => None,
            Err(Stop::Check(d, _)) => Some(d),
            Err(e) => return Err(e),
        };
        if let Some(d) = check {
            let Dependency(k, Span(lo, hi)) = if d.0 == NONE.0 { partial.first } else { d };
            let mut replay = Run::new(meter, &bounds, true);
            replay.charge()?;
            match run(&mut replay) {
                Ok(()) if domain => return Ok(()),
                Ok(()) | Err(Stop::Excluded) => (),
                Err(e) => return Err(e),
            }
            if lo < hi {
                meter.charge()?;
                let mid = lo + (hi - lo) / 2;
                let old = bounds.insert(k, Span(lo, mid));
                pending.push(Pending::Restore(k, old));
                pending.push(Pending::Upper(k, Span(mid + 1, hi)));
                continue;
            }
        }
        loop {
            match pending.pop() {
                Some(Pending::Upper(k, s)) => {
                    bounds.insert(k, s);
                    break;
                }
                Some(Pending::Restore(k, Some(s))) => {
                    bounds.insert(k, s);
                }
                Some(Pending::Restore(k, None)) => {
                    bounds.remove(&k);
                }
                None if domain => {
                    return Err(Stop::Check(
                        NONE,
                        Cursor::default().error("EmptyRuleDomain", "no assignment"),
                    ));
                }
                None => return Ok(()),
            }
        }
    }
}

struct Plan<'a> {
    meaning: Option<&'a [u8]>,
    sig: &'a Signature,
    optional: BTreeSet<usize>,
    split: bool,
    form: u32,
    body: Option<usize>,
    data: usize,
    repeat: Option<&'a Expr>,
    emit: Option<Expr>,
    instructions: Vec<rule::Instruction>,
    reduction: Option<Expr>,
}
impl<'a> Plan<'a> {
    fn new(m: &'a [u8], sig: &'a Signature, body: Option<usize>, split: bool) -> Checked<Self> {
        let r = field(m, 6);
        let form = tag(r);
        let numeric = field(m, 10);
        let optional = items(field(m, 5))
            .enumerate()
            .filter_map(|(i, d)| (tag(d) == 2).then_some(i))
            .collect();
        let (repeat, data) = counts(sig);
        let (emit, instructions) = if form == 3 {
            let t = arg(r, 0);
            (
                table::emit_count(t)?,
                items(field(t, 1)).map(rule::Instruction::decode).collect(),
            )
        } else {
            (None, vec![])
        };
        let reduction = (tag(numeric) == 1).then(|| decode::expr(arg(numeric, 0)));
        Ok(Self {
            meaning: Some(m),
            sig,
            optional,
            split,
            form,
            body,
            data,
            repeat,
            emit,
            instructions,
            reduction,
        })
    }
    fn arity(&self, meter: &mut Meter) -> Step<()> {
        if self.repeat.is_some() || self.emit.is_some() {
            tree(meter, false, |r| r.counts(self))?;
        } else if let Some(body) = self.body {
            meter.charge()?;
            NONE.check(self.data == body, Cursor::default().count("fixed yields"))?;
        }
        Ok(())
    }
    fn prove(&self, meter: &mut Meter) -> Step<()> {
        self.arity(meter)?;
        if self.form == 3 || self.reduction.is_some() {
            tree(meter, false, |r| r.rule(self))?;
        }
        tree(meter, true, |r| r.prefix(self).map(|_| ()))
    }
}
mod cache;
pub use cache::{ProofError, ProofReader};

pub(super) fn check(
    m: &[u8],
    sig: &Signature,
    body: Option<usize>,
    reader: &mut ProofReader,
) -> Result<()> {
    let mut split = false;
    for (name, published) in registry::published() {
        if [4, 5].iter().all(|&i| field(m, i) == field(published, i)) {
            split |= name == "core.key/rng_split@1";
            if [6, 10, 13]
                .iter()
                .all(|&i| field(m, i) == field(published, i))
            {
                return Ok(());
            }
        }
    }
    reader.prove(m, &Plan::new(m, sig, body, split)?)
}

fn counts(sig: &Signature) -> (Option<&Expr>, usize) {
    let repeat = match sig.results.as_slice() {
        [ResultRule::Repeat(_, e)] => Some(e),
        _ => None,
    };
    let data = data_results(sig, 1);
    (repeat, data)
}
#[cfg(test)]
pub(super) fn body_results(sig: &Signature, n: usize, emit: Option<&Expr>) -> Result<()> {
    let (repeat, data) = counts(sig);
    let p = Plan {
        meaning: None,
        sig,
        optional: BTreeSet::new(),
        split: false,
        form: 1,
        body: Some(n),
        data,
        repeat,
        emit: emit.cloned(),
        instructions: vec![],
        reduction: None,
    };
    match p.arity(&mut Meter {
        cap: wire::limit_named("proof_steps"),
        used: 0,
    }) {
        Ok(()) => Ok(()),
        Err(Stop::Check(_, e)) => Err(e.into()),
        Err(Stop::Exhausted(_)) => Err(exhausted()),
        Err(Stop::Excluded) => unreachable!(),
    }
}

#[cfg(test)]
mod tests;
