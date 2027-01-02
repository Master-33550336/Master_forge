//! SMT-LIB is output only. All names are generated from binder and site
//! positions. The worker requests the matching continuation after check-sat.
use super::{
    Constraint, Dim, Length, Op, Pipeline, Purpose, Question, Relation, ReplayError, Scope, Test,
    fmt, search::Goal,
};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Z3,
    Cvc5,
}
pub struct Commands {
    pub check: String,
    pub on_sat: String,
    pub on_unsat: &'static str,
    pub on_unknown: &'static str,
}

impl Commands {
    /// Exact staged input for the supervised call, including continuations.
    pub fn input(&self) -> String {
        [
            self.check.as_str(),
            &self.on_sat,
            self.on_unsat,
            self.on_unknown,
        ]
        .concat()
    }
}

fn int(n: i64) -> String {
    if n < 0 {
        format!("(- {})", n.unsigned_abs())
    } else {
        n.to_string()
    }
}

fn conjunction(parts: Vec<String>) -> String {
    match parts.len() {
        0 => "true".into(),
        1 => parts.into_iter().next().unwrap(),
        _ => format!("(and {})", parts.join(" ")),
    }
}

impl Engine {
    fn term(self, d: &Dim) -> String {
        use Dim::{Add, Length, Literal, Product, Quotient, Remainder, Scale};
        match self {
            Self::Z3 => match d {
                Length(k) => format!("d{k}"),
                Literal(n) => int(*n),
                Add(a, b) => format!("(+ {} {})", self.term(a), self.term(b)),
                Scale(n, a) => format!("(* {} {})", int(*n), self.term(a)),
                Product(a, b) => format!("(* {} {})", self.term(a), self.term(b)),
                Quotient(a, n) => format!("(div {} {n})", self.term(a)),
                Remainder(a, n) => format!("(mod {} {n})", self.term(a)),
            },
            Self::Cvc5 => match d {
                Literal(v) => int(*v),
                Length(i) => format!("d{i}"),
                Product(x, y) => format!("(* {} {})", self.term(y), self.term(x)),
                Scale(k, x) => format!("(* {} {})", self.term(x), int(*k)),
                Add(x, y) => format!("(+ {} {})", self.term(y), self.term(x)),
                Remainder(x, m) => format!("(mod {} {m})", self.term(x)),
                Quotient(x, m) => format!("(div {} {m})", self.term(x)),
            },
        }
    }
    fn le(self, a: &str, b: &str) -> String {
        match self {
            Self::Z3 => format!("(<= {a} {b})"),
            Self::Cvc5 => format!("(>= {b} {a})"),
        }
    }
    fn predicate(self, c: &Constraint) -> String {
        use Constraint::{Conditioned, Divisible, Equal, Within};
        match c {
            Equal(a, b) => format!("(= {} {})", self.term(a), self.term(b)),
            Divisible(a, n) => format!("(= (mod {} {n}) 0)", self.term(a)),
            Within(x, r) => {
                let value = self.term(x);
                let low = self.le(&self.term(&r.low), &value);
                match &r.high {
                    Some(high) => format!("(and {low} {})", self.le(&value, &self.term(high))),
                    None => low,
                }
            }
            Conditioned {
                left,
                right,
                premises,
            } => {
                let guard = conjunction(premises.iter().map(|p| self.predicate(p)).collect());
                let a = self.term(left);
                let b = self.term(right);
                match self {
                    Self::Z3 => format!("(=> {guard} (= {a} {b}))"),
                    Self::Cvc5 => format!("(or (not {guard}) (= {b} {a}))"),
                }
            }
        }
    }
    fn test(self, t: &Test) -> String {
        let (a, b) = t.sides();
        let (x, y) = (self.term(a), self.term(b));
        match t {
            Test::Equal(..) => format!("(= {x} {y})"),
            Test::AtMost(..) => self.le(&x, &y),
            Test::Different(..) => format!("(distinct {x} {y})"),
        }
    }
}
struct Script {
    text: String,
    remaining: usize,
    engine: Engine,
}
impl fmt::Write for Script {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.remaining = self.remaining.checked_sub(s.len()).ok_or(fmt::Error)?;
        self.text.push_str(s);
        Ok(())
    }
}
impl Script {
    fn declare(&mut self, name: &str) -> fmt::Result {
        match self.engine {
            Engine::Z3 => writeln!(self, "(declare-const {name} Int)"),
            Engine::Cvc5 => writeln!(self, "(declare-fun {name} () Int)"),
        }
    }
    fn laws(&mut self, scope: &Scope, hard: usize) -> fmt::Result {
        let e = self.engine;
        for (i, length) in scope.lengths.iter().enumerate() {
            writeln!(self, "(assert (>= d{i} 0))")?;
            if let Length::Open(Some(range)) = length {
                let guard = Constraint::Within(Dim::Length(i as u64), range.clone());
                writeln!(self, "(assert {})", e.predicate(&guard))?;
            }
        }
        for c in &scope.constraints[..hard] {
            writeln!(self, "(assert {})", e.predicate(c))?;
        }
        Ok(())
    }
    fn lengths(&mut self, p: &Pipeline) -> fmt::Result {
        let e = self.engine;
        writeln!(self, "(assert (>= d0 {}))", p.first)?;
        if let Some(end) = p.last {
            writeln!(self, "(assert (<= d0 {end}))")?;
        }
        writeln!(self, "(assert (= (mod (- d0 {}) {}) 0))", p.first, p.step)?;
        let mut x = "d0".to_owned();
        for (i, op) in p.ops.iter().enumerate() {
            let (guard, next) = match *op {
                Op::Exact(k) => (format!("(= (mod {x} {k}) 0)"), format!("(div {x} {k})")),
                Op::Ceil(k) => (
                    "true".into(),
                    match e {
                        Engine::Z3 => format!("(div (+ {x} {}) {k})", k - 1),
                        Engine::Cvc5 => format!("(- (div (- {x}) {k}))"),
                    },
                ),
                Op::Window { width, stride, pad } => {
                    let padded = format!("(+ {x} {})", 2 * i128::from(pad));
                    let next = match e {
                        Engine::Z3 => format!("(+ 1 (div (- {padded} {width}) {stride}))"),
                        Engine::Cvc5 => format!("(div (- (+ {padded} {stride}) {width}) {stride})"),
                    };
                    (e.le(&width.to_string(), &padded), next)
                }
            };
            writeln!(self, "(define-fun g{i} () Bool {guard})")?;
            x = format!("l{i}");
            self.declare(&x)?;
            writeln!(self, "(assert (= {x} {next}))")?;
        }
        write!(self, "(assert (not ")?;
        if !p.ops.is_empty() {
            write!(self, "(and ")?;
            for i in 0..p.ops.len() {
                write!(self, "g{i} ")?;
            }
        }
        write!(self, "(>= {x} 1)")?;
        if !p.ops.is_empty() {
            write!(self, ")")?;
        }
        writeln!(self, "))")
    }
    fn contract(&mut self, r: &Relation, part: Purpose) -> fmt::Result {
        let e = self.engine;
        for (i, b) in r.inputs.iter().enumerate() {
            if let Some((lo, hi)) = b {
                writeln!(
                    self,
                    "(assert (and (<= {} d{i}) (<= d{i} {})))",
                    int(*lo),
                    int(*hi)
                )?;
            }
        }
        for t in r.pre.iter().chain(&r.assumptions) {
            writeln!(self, "(assert {})", e.test(t))?;
        }
        if part == Purpose::Input {
            return Ok(());
        }
        let first = r.inputs.len();
        let forall = part == Purpose::NoOutput && !r.outputs.is_empty();
        write!(self, "(assert ")?;
        if forall {
            write!(self, "(forall (")?;
            for i in first..first + r.outputs.len() {
                write!(self, "(d{i} Int)")?;
            }
            write!(self, ") ")?;
        }
        if part == Purpose::NoOutput {
            write!(self, "(not ")?;
        }
        write!(self, "(and true true")?;
        for (j, b) in r.outputs.iter().enumerate() {
            if let Some((lo, hi)) = b {
                let i = first + j;
                write!(self, " (<= {} d{i}) (<= d{i} {})", int(*lo), int(*hi))?;
            }
        }
        for t in &r.post {
            write!(self, " {}", e.test(t))?;
        }
        write!(self, ")")?;
        if part == Purpose::NoOutput {
            write!(self, ")")?;
        }
        if forall {
            write!(self, ")")?;
        }
        writeln!(self, ")")
    }
    fn problem(&mut self, q: &Question<'_>) -> fmt::Result {
        let e = self.engine;
        let logic = match q.goal {
            Goal::Length(_) => "QF_LIA",
            Goal::Contract(..) => "NIA",
            _ => "QF_NIA",
        };
        writeln!(
            self,
            "(set-logic {logic})\n(set-option :produce-models true)"
        )?;
        if q.purpose() == Purpose::Width {
            writeln!(self, "(set-option :produce-unsat-cores true)")?;
        }
        for i in 0..q.arity() {
            self.declare(&format!("d{i}"))?;
        }
        match q.goal {
            Goal::Width(scope, sites, mut start) => {
                self.laws(scope, start)?;
                for (i, site) in sites.iter().enumerate() {
                    let end = start + site.count;
                    if q.selected.contains(&i) {
                        let group = conjunction(
                            scope.constraints[start..end]
                                .iter()
                                .map(|c| e.predicate(c))
                                .collect(),
                        );
                        writeln!(self, "(assert (! {group} :named s{i}))")?;
                    }
                    start = end;
                }
            }
            Goal::Length(p) => self.lengths(p)?,
            Goal::Cost(c) => {
                self.laws(&c.domain, c.domain.constraints.len())?;
                write!(self, "(assert (> (+ 0 0")?;
                for (_, charge) in &c.charges {
                    write!(self, " {}", e.term(charge))?;
                }
                writeln!(self, ") {}))", c.bound)?;
            }
            Goal::Contract(r, part) => self.contract(r, part)?,
        }
        writeln!(self, "(check-sat)")
    }
}
impl Question<'_> {
    pub fn commands(&self, engine: Engine, bytes: usize) -> Result<Commands, ReplayError> {
        let mut s = Script {
            text: String::new(),
            remaining: bytes,
            engine,
        };
        s.problem(self).map_err(|_| ReplayError::Budget)?;
        let check = std::mem::take(&mut s.text);
        if self.arity() > 0 {
            s.write_str("(get-value (")
                .map_err(|_| ReplayError::Budget)?;
            for i in 0..self.arity() {
                write!(&mut s, "{}d{i}", if i == 0 { "" } else { " " })
                    .map_err(|_| ReplayError::Budget)?;
            }
            s.write_str("))\n").map_err(|_| ReplayError::Budget)?;
        }
        let on_unsat = if self.purpose() == Purpose::Width {
            "(get-unsat-core)\n"
        } else {
            ""
        };
        let on_unknown = "(get-info :reason-unknown)\n";
        if s.remaining < on_unsat.len() + on_unknown.len() {
            return Err(ReplayError::Budget);
        }
        Ok(Commands {
            check,
            on_sat: s.text,
            on_unsat,
            on_unknown,
        })
    }
}
