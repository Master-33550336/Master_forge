//! Evaluate the expressions of registered tables. Unknown dimensions keep
//! their identity when copied through lists, locals and products.
use super::*;
use crate::v3_types::Comparison::{False, True, Unknown};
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
    Open,
}
use Item::{Bool, Digit, List, Number, Open};
fn int(x: i64) -> Item {
    Number(Dim::Literal(x))
}
fn truth(x: bool) -> Item {
    Bool(if x { True } else { False })
}
impl Item {
    fn compare(&self, rhs: &Self) -> Result<Comparison> {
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
            Number(_) | Open => Ok(None),
            _ => Err(invalid()),
        }
    }
    fn flag(&self) -> Result<Comparison> {
        match self {
            Bool(x) => Ok(*x),
            Open => Ok(Unknown),
            _ => Err(invalid()),
        }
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
    for item in values {
        match item {
            Number(x) => factors.push(x.clone()),
            Open => return Ok(Open),
            _ => return Err(invalid()),
        }
    }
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
    settings: &'a [Option<Setting>],
    locals: Vec<Item>,
    operands: Vec<Item>,
    declared: Item,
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
        Ok(match e {
            Expr::Int(n) => int(*n),
            Expr::Local(i) => self.locals.get(*i as usize).ok_or_else(invalid)?.clone(),
            Expr::Setting(k) => self.setting(*k)?,
            Expr::Declared => self.declared.clone(),
            Expr::Shape(k) => self.operands.get(*k as usize).ok_or_else(invalid)?.clone(),
            Expr::List(_, v) if v.len() as u64 > wire::limit_named("rule_items") => {
                return Err(invalid());
            }
            Expr::List(_, v) => List(v.iter().map(|x| self.eval(x)).collect::<Result<_>>()?),
            Expr::Range(x) => {
                let Some(n) = self.eval(x)?.integer()? else {
                    return Ok(Open);
                };
                if n < 0 || n as u64 > wire::limit_named("rule_items") {
                    return Err(invalid());
                }
                List((0..n).map(int).collect())
            }
            Expr::Each(xs, body) | Expr::Keep(xs, body) => {
                let values = self.eval(xs)?;
                if values == Open {
                    return Ok(Open);
                }
                let mut out = vec![];
                for x in values.list()? {
                    self.locals.push(x.clone());
                    let entry = self.eval(body);
                    self.locals.pop();
                    let entry = entry?;
                    if matches!(e, Expr::Each(..)) {
                        out.push(entry)
                    } else {
                        match entry.flag()? {
                            True => out.push(x.clone()),
                            False => (),
                            Unknown => return Ok(Open),
                        }
                    }
                }
                List(out)
            }
            Expr::At(xs, i) | Expr::Stride(xs, i) => {
                let values = self.eval(xs)?;
                let Some(i) = self.eval(i)?.integer()? else {
                    return Ok(Open);
                };
                if values == Open {
                    return Ok(Open);
                }
                let l = values.list()?;
                let i = usize::try_from(i).map_err(|_| invalid())?;
                let item = l.get(i).ok_or_else(invalid)?;
                if matches!(e, Expr::Stride(..)) {
                    product(&l[i + 1..])?
                } else {
                    item.clone()
                }
            }
            Expr::Count(xs) | Expr::Product(xs) | Expr::Permutation(xs) => {
                let values = self.eval(xs)?;
                if values == Open {
                    return Ok(Open);
                }
                let l = values.list()?;
                match e {
                    Expr::Count(_) => int(l.len() as i64),
                    Expr::Product(_) => product(l)?,
                    _ => {
                        let mut seen = BTreeSet::new();
                        for x in l {
                            let Some(i) = x.integer()? else {
                                return Ok(Bool(Unknown));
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
                let l = self.eval(xs)?;
                let v = self.eval(value)?;
                if l == Open {
                    return Ok(Open);
                }
                for (i, x) in l.list()?.iter().enumerate() {
                    match x.compare(&v)? {
                        True => return Ok(int(i as i64)),
                        Unknown => return Ok(Open),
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
                let a = self.eval(a)?;
                let b = self.eval(b)?;
                if matches!(e, Expr::Mul(..)) {
                    return product(&[a, b]);
                }
                if let (Some(x), Some(y)) = (a.integer()?, b.integer()?) {
                    int(match e {
                        Expr::Add(..) => x.checked_add(y),
                        Expr::Sub(..) => x.checked_sub(y),
                        Expr::Mod(..) if y > 0 => Some(x.rem_euclid(y)),
                        Expr::Power(..) if y >= 0 => {
                            x.checked_pow(u32::try_from(y).map_err(|_| invalid())?)
                        }
                        Expr::Less(..) => return Ok(truth(x < y)),
                        _ => return Err(invalid()),
                    }
                    .ok_or_else(invalid)?)
                } else if matches!(e, Expr::Less(..)) {
                    Bool(Unknown)
                } else if let (Number(x), Number(y)) = (a, b) {
                    match e {
                        Expr::Add(..) => Number(Dim::Add(Box::new(x), Box::new(y))),
                        Expr::Sub(..) => {
                            Number(Dim::Add(Box::new(x), Box::new(Dim::Scale(-1, Box::new(y)))))
                        }
                        _ => Open,
                    }
                } else {
                    Open
                }
            }
            Expr::Equal(a, b) => Bool(self.eval(a)?.compare(&self.eval(b)?)?),
            Expr::And(a, b) | Expr::Or(a, b) => {
                let stop = if matches!(e, Expr::And(..)) {
                    False
                } else {
                    True
                };
                let x = self.eval(a)?.flag()?;
                if x == stop {
                    return Ok(Bool(stop));
                }
                let y = self.eval(b)?.flag()?;
                Bool(if y == stop {
                    stop
                } else if x == Unknown {
                    Unknown
                } else {
                    y
                })
            }
            Expr::Not(x) => Bool(match self.eval(x)?.flag()? {
                True => False,
                False => True,
                Unknown => Unknown,
            }),
            Expr::Choose(c, a, b) => match self.eval(c)?.flag()? {
                True => self.eval(a)?,
                False => self.eval(b)?,
                Unknown => Open,
            },
            Expr::Bits(x, i, n) => {
                let (Some(x), Some(i), Some(n)) = (
                    self.eval(x)?.integer()?,
                    self.eval(i)?.integer()?,
                    self.eval(n)?.integer()?,
                ) else {
                    return Ok(Open);
                };
                if x < 0 || i < 0 || n < 0 || i >= 64 || n > 64 - i {
                    return Err(invalid());
                }
                int(((x as u64 >> i) & (u64::MAX.checked_shr((64 - n) as u32).unwrap_or(0))) as i64)
            }
            Expr::Digit(a, b) => {
                let x = self.eval(a)?;
                let y = self.eval(b)?;
                if x.integer()?.is_some_and(|v| v < 0) || y.integer()?.is_some_and(|v| v < 0) {
                    return Err(invalid());
                }
                Digit(Box::new(x), Box::new(y))
            }
        })
    }
}
pub(super) fn known_count(expr: &Expr, signature: &Signature) -> Result<Option<usize>> {
    let settings = vec![None; signature.settings.len()];
    let mut state = Eval {
        settings: &settings,
        locals: vec![],
        operands: vec![],
        declared: Open,
    };
    state.eval(expr)?.integer()?.map(check_count).transpose()
}
fn check_count(count: i64) -> Result<usize> {
    if count < 1 || count as u64 > wire::limit_named("results") {
        return Err(error("PortMismatch", "count"));
    }
    Ok(count as usize)
}
pub(super) fn arity(e: &Expr, settings: &[Option<Setting>]) -> Result<usize> {
    let mut eval = Eval {
        settings,
        locals: vec![],
        operands: vec![],
        declared: Open,
    };
    let count = eval.eval(e)?.integer()?.ok_or_else(invalid)?;
    check_count(count)
}

fn view(groups: &Item, shape: &Item) -> Result<()> {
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
        product(&extents)?;
    }
    if !empty
        && known
        && let Some(count) = product(shape.list()?)?.integer()?
        && span >= i128::from(count)
    {
        return Err(invalid());
    }
    Ok(())
}
fn frame<'a>(
    inputs: &[Type],
    outputs: &[Type],
    settings: &'a [Option<Setting>],
) -> Result<Eval<'a>> {
    Ok(Eval {
        locals: vec![],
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
        declared: shape(outputs.first().ok_or_else(invalid)?)?,
    })
}

// Reduction expressions have their own local numbering. A zero term count
// is valid here, unlike the number of results in a repeat or an emit.
pub(super) fn reduction(
    rule: &[u8],
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
) -> Result<Option<Dim>> {
    if tag(rule) != 1 {
        return Ok(None);
    }
    let mut state = frame(inputs, outputs, settings)?;
    match state.eval(&decode::expr(arg(rule, 0)))? {
        Number(terms) => Ok(Some(terms)),
        _ => Err(invalid()),
    }
}
pub(super) fn check(
    t: &[u8],
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
) -> Result<bool> {
    let mut state = frame(inputs, outputs, settings)?;
    let mut stop = false;
    for inst in items(field(t, 1)) {
        let first = arg(inst, 0);
        match tag(inst) {
            0 => {
                let value = state.eval(&decode::expr(first))?;
                state.locals.push(value)
            }
            1 => {
                let answer = state.eval(&decode::expr(first))?.flag()?;
                let fault = decode::fault(arg(inst, 1));
                if answer == False {
                    return match fault {
                        Fault::ShapeMismatch => Err(error("ShapeMismatch", "shape")),
                        Fault::AxisMissing => Err(error("AxisMissing", "axis")),
                        Fault::ElementCount => Err(error("ElementCount", "elements")),
                        Fault::NotPermutation => Err(error("NotPermutation", "axes")),
                        Fault::SettingInvalid => Err(error("SettingInvalid", "type")),
                        Fault::EmptyAxis => Ok(true),
                        _ => Err(invalid()),
                    };
                }
                stop |= answer != True;
            }
            2 => {
                let expected = state.eval(&decode::expr(first))?;
                for output in outputs {
                    match expected.compare(&shape(output)?)? {
                        True => (),
                        False => return Err(error("ShapeMismatch", "shape")),
                        Unknown => stop = true,
                    }
                }
            }
            3 => state.operands.push(List(vec![int(2)])),
            4 => {
                let count = some(first)
                    .map(|n| arity(&decode::expr(n), settings))
                    .transpose()?;
                if count.is_some_and(|n| n != outputs.len()) {
                    return Err(error("PortMismatch", "count"));
                }
                let args = items(arg(inst, 1))
                    .map(|x| (tag(x), arg(x, 0), decode::expr(arg(x, 1))))
                    .collect::<Vec<_>>();
                for r in 0..count.unwrap_or(1) {
                    if count.is_some() {
                        state.locals.push(int(r as i64))
                    }
                    for (kind, data, expr) in &args {
                        let value = state.eval(expr)?;
                        if *kind == 0 {
                            let source = state
                                .operands
                                .get(unsigned(data) as usize)
                                .ok_or_else(invalid)?;
                            view(&value, source)?;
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
                    if count.is_some() {
                        state.locals.pop();
                    }
                }
            }
            _ => return Err(invalid()),
        }
    }
    Ok(stop)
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
        assert_eq!(arity(&end(257), &[]), Err(invalid()));
        assert_eq!(
            arity(
                &Count(Box::new(List(ExprType::Int, vec![Int(1); 257]))),
                &[]
            ),
            Err(invalid())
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
            settings: &[],
            operands: vec![],
            locals: vec![],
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
                if step == 2 { Err(invalid()) } else { Ok(()) }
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
                    if s == 1 { Ok(()) } else { Err(invalid()) }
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
        assert_eq!(arity(&choice, &settings), Err(invalid()));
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
