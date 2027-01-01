//! Check the expression language at registration. A slot exists only after
//! its definition and the iteration variable is local to its loop.
use super::*;
use ExprType::{Bool, Digit, Int};
fn invalid() -> Error {
    error("DefinitionInvalid", "rule")
}
fn list(t: ExprType) -> ExprType {
    ExprType::List(Box::new(t))
}
fn item(l: ExprType) -> Result<ExprType> {
    match l {
        ExprType::List(t) => Ok(*t),
        _ => Err(invalid()),
    }
}
struct Environment<'a> {
    signature: &'a Signature,
    defaults: Vec<u32>,
    operands: Vec<bool>,
    locals: Vec<ExprType>,
    outputs: bool,
}
impl Environment<'_> {
    fn expect(&mut self, x: &Expr, t: ExprType) -> Result<()> {
        if self.ty(x)? == t {
            Ok(())
        } else {
            Err(invalid())
        }
    }
    fn ty(&mut self, e: &Expr) -> Result<ExprType> {
        Ok(match e {
            Expr::Int(_) => Int,
            Expr::Local(i) => self.locals.get(*i as usize).ok_or_else(invalid)?.clone(),
            Expr::Setting(i) => {
                let k = *i as usize;
                if self.defaults.get(k).is_none_or(|n| *n == 2) {
                    return Err(invalid());
                }
                match self.signature.settings[k] {
                    SettingType::Number(DType::Bool, ..) => Bool,
                    SettingType::Number(DType::U64, _, None) => return Err(invalid()),
                    SettingType::Number(d, ..) if !d.floating() => Int,
                    SettingType::Numbers(d) if !d.floating() && d != DType::U64 => list(Int),
                    SettingType::Axes => list(Int),
                    SettingType::Length(_) => Int,
                    _ => return Err(invalid()),
                }
            }
            Expr::Declared if self.outputs => list(Int),
            Expr::Shape(i) if self.operands.get(*i as usize) == Some(&true) => list(Int),
            Expr::List(t, xs) => {
                if xs.len() as u64 > wire::limit_named("rule_items") {
                    return Err(limit());
                }
                for x in xs {
                    self.expect(x, t.clone())?
                }
                list(t.clone())
            }
            Expr::Range(x) => {
                self.expect(x, Int)?;
                list(Int)
            }
            Expr::Each(l, body) | Expr::Keep(l, body) => {
                let t = item(self.ty(l)?)?;
                self.locals.push(t.clone());
                let result = self.ty(body);
                self.locals.pop();
                let result = result?;
                match e {
                    Expr::Each(..) => list(result),
                    _ if result == Bool => list(t),
                    _ => return Err(invalid()),
                }
            }
            Expr::At(l, i) => {
                let t = item(self.ty(l)?)?;
                self.expect(i, Int)?;
                t
            }
            Expr::Count(l) => {
                item(self.ty(l)?)?;
                Int
            }
            Expr::Product(l) => {
                self.expect(l, list(Int))?;
                Int
            }
            Expr::Permutation(l) => {
                self.expect(l, list(Int))?;
                Bool
            }
            Expr::Stride(l, i) => {
                self.expect(l, list(Int))?;
                self.expect(i, Int)?;
                Int
            }
            Expr::Find(l, x) => {
                let t = item(self.ty(l)?)?;
                self.expect(x, t)?;
                Int
            }
            Expr::Add(x, y)
            | Expr::Sub(x, y)
            | Expr::Mul(x, y)
            | Expr::Mod(x, y)
            | Expr::Power(x, y)
            | Expr::Less(x, y)
            | Expr::Digit(x, y) => {
                self.expect(x, Int)?;
                self.expect(y, Int)?;
                match e {
                    Expr::Less(..) => Bool,
                    Expr::Digit(..) => Digit,
                    _ => Int,
                }
            }
            Expr::Equal(x, y) => {
                let t = self.ty(x)?;
                self.expect(y, t)?;
                Bool
            }
            Expr::And(x, y) | Expr::Or(x, y) => {
                self.expect(x, Bool)?;
                self.expect(y, Bool)?;
                Bool
            }
            Expr::Not(x) => {
                self.expect(x, Bool)?;
                Bool
            }
            Expr::Choose(c, x, y) => {
                self.expect(c, Bool)?;
                let t = self.ty(x)?;
                self.expect(y, t.clone())?;
                t
            }
            Expr::Bits(x, i, n) => {
                for v in [x, i, n] {
                    self.expect(v, Int)?
                }
                Int
            }
            _ => return Err(invalid()),
        })
    }
}

pub(super) fn check(m: &[u8], sig: &Signature, registered: &[u8]) -> Result<()> {
    let signature_known = field(registered, 4) == field(m, 4);
    let table_known = signature_known && field(registered, 6) == field(m, 6);
    let count_value = |e: &Expr, proven: bool| {
        if !proven && !matches!(e, Expr::Int(_)) {
            return Err(invalid());
        }
        table::known_count(e, sig)
    };
    let defaults = items(field(m, 5)).map(tag).collect();
    let mut env = Environment {
        signature: sig,
        defaults,
        operands: vec![],
        locals: vec![],
        outputs: false,
    };
    let repeat = if let [ResultRule::Repeat(_, e)] = sig.results.as_slice() {
        env.expect(e, Int)?;
        count_value(e, signature_known)?
    } else {
        Some(sig.results.len())
    };
    env.operands = sig
        .operands
        .iter()
        .map(|r| {
            matches!(
                r,
                OperandRule::One(Port {
                    ty: Type::Tensor(..) | Type::Shaped(_),
                    ..
                })
            )
        })
        .collect();
    env.outputs = !sig.results.is_empty();
    let numeric = field(m, 10);
    if tag(numeric) == 1 {
        env.expect(&decode::expr(arg(numeric, 0)), Int)?
    }
    let rule = field(m, 6);
    if tag(rule) != 3 {
        return Ok(());
    }
    let t = arg(rule, 0);
    if unsigned(field(t, 0)) != sig.operands.len() as u64 {
        return Err(invalid());
    }
    let mut gives = false;
    let mut emitted = false;
    let mut opened = BTreeSet::new();
    for inst in items(field(t, 1)) {
        if emitted {
            return Err(invalid());
        }
        let a = arg(inst, 0);
        match tag(inst) {
            0 => {
                let ty = env.ty(&decode::expr(a))?;
                env.locals.push(ty)
            }
            1 => {
                env.expect(&decode::expr(a), Bool)?;
                if tag(arg(inst, 1)) > 5 {
                    return Err(invalid());
                }
            }
            2 if !gives => {
                env.expect(&decode::expr(a), list(Int))?;
                gives = true
            }
            3 => {
                let k = unsigned(a) as usize;
                if !matches!(
                    sig.operands.get(k),
                    Some(OperandRule::One(Port {
                        ty: Type::Key(..),
                        ..
                    }))
                ) || !opened.insert(k)
                {
                    return Err(invalid());
                }
                env.operands.push(true);
            }
            4 if gives => {
                if let Some(expr) = some(a) {
                    let times = decode::expr(expr);
                    let mut counts = Environment {
                        signature: sig,
                        defaults: env.defaults.clone(),
                        operands: vec![],
                        locals: vec![],
                        outputs: false,
                    };
                    counts.expect(&times, Int)?;
                    let rounds = count_value(&times, table_known)?;
                    if matches!((rounds, repeat), (Some(a),Some(b)) if a != b) {
                        return Err(count());
                    }
                    env.locals.push(Int)
                }
                for argument in items(arg(inst, 1)) {
                    let arg_type = arg(argument, 0);
                    let expr = decode::expr(arg(argument, 1));
                    match tag(argument) {
                        0 if env.operands.get(unsigned(arg_type) as usize) == Some(&true) => {
                            env.expect(&expr, list(list(Digit)))?
                        }
                        1 if matches!(
                            decode::dtype(arg_type),
                            DType::I32 | DType::I64 | DType::U32 | DType::U64
                        ) =>
                        {
                            env.expect(&expr, Int)?
                        }
                        _ => return Err(invalid()),
                    }
                }
                emitted = true;
            }
            _ => return Err(invalid()),
        }
    }
    if !emitted || !table_known {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn all_slots_must_exist_even_on_an_unselected_arm() {
        let m = meaning("core.tensor/reshape@1").unwrap();
        let sig = decode::signature(field(m.bytes(), 4));
        let mut env = Environment {
            signature: &sig,
            defaults: vec![],
            operands: vec![true],
            locals: vec![],
            outputs: true,
        };
        let zero = || Box::new(Expr::Int(0));
        let yes = Box::new(Expr::Equal(zero(), zero()));
        for e in [
            Expr::Local(0),
            Expr::Setting(0),
            Expr::Shape(1),
            Expr::Shape(u64::MAX),
        ] {
            assert_eq!(
                env.ty(&Expr::Choose(yes.clone(), zero(), Box::new(e))),
                Err(invalid())
            )
        }
        let local = || Box::new(Expr::Local(0));
        let seq = Box::new(Expr::Shape(0));
        assert_eq!(env.ty(&Expr::Each(seq.clone(), local())), Ok(list(Int)));
        assert_eq!(env.ty(&Expr::Keep(seq, local())), Err(invalid()));
        assert_eq!(env.ty(&local()), Err(invalid()));
    }
}

#[cfg(test)]
pub(super) fn replay_one_local(slot: u64) -> Result<()> {
    let m = meaning("core.tensor/reshape@1").unwrap();
    let sig = decode::signature(field(m.bytes(), 4));
    let mut env = Environment {
        signature: &sig,
        defaults: vec![],
        operands: vec![true],
        locals: vec![Int],
        outputs: true,
    };
    env.expect(&Expr::Local(0), Int).unwrap();
    env.expect(&Expr::Local(slot), Int)
}
