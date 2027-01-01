//! Convert structurally checked fields to the shared type model. Each
//! recursive type uses a heap stack, including deeply nested constraints.
use super::wire::{arg, field, items, some, tag};
use crate::v3_types::*;
pub(super) fn unsigned(b: &[u8]) -> u64 {
    u64::from_le_bytes(b.try_into().unwrap())
}
fn signed(b: &[u8]) -> i64 {
    i64::from_le_bytes(b.try_into().unwrap())
}
pub(super) fn text(b: &[u8]) -> &str {
    std::str::from_utf8(b).unwrap()
}
pub(super) const DTYPES: &[DType] = &{
    use DType::*;
    [
        F64, F32, BF16, F16, I64, I32, I16, I8, U64, U32, U16, U8, Bool, F8E4M3, F8E5M2,
    ]
};
pub(super) fn dtype(b: &[u8]) -> DType {
    DTYPES[tag(b) as usize]
}
fn precision(b: &[u8]) -> Precision {
    let e = field(b, 0);
    let element = if tag(e) == 0 {
        Element::Concrete(dtype(arg(e, 0)))
    } else {
        Element::Variable(unsigned(arg(e, 0)))
    };
    Precision {
        element,
        floor: some(field(b, 1)).map(dtype),
        unit: some(field(b, 2)).map(|x| text(x).to_owned()),
    }
}
fn fold<'a, T>(
    root: &'a [u8],
    children: impl Fn(&'a [u8]) -> Vec<&'a [u8]>,
    finish: impl Fn(&'a [u8], Vec<T>) -> T,
) -> T {
    let mut stack = vec![(root, None)];
    let mut results = vec![];
    while let Some((b, base)) = stack.pop() {
        if let Some(base) = base {
            let parts = results.split_off(base);
            results.push(finish(b, parts));
        } else {
            stack.push((b, Some(results.len())));
            stack.extend(children(b).into_iter().rev().map(|v| (v, None)));
        }
    }
    results.pop().unwrap()
}
fn dim(b: &[u8]) -> Dim {
    fold(
        b,
        |b| match tag(b) {
            2 | 6 => vec![arg(b, 0), arg(b, 1)],
            3 => vec![arg(b, 1)],
            4 | 5 => vec![arg(b, 0)],
            _ => vec![],
        },
        |b, parts| {
            let mut children = parts.into_iter().map(Box::new);
            let mut next = || children.next().unwrap();
            match tag(b) {
                0 => Dim::Length(unsigned(arg(b, 0))),
                1 => Dim::Literal(signed(arg(b, 0))),
                2 => Dim::Add(next(), next()),
                3 => Dim::Scale(signed(arg(b, 0)), next()),
                4 => Dim::Quotient(next(), signed(arg(b, 1))),
                5 => Dim::Remainder(next(), signed(arg(b, 1))),
                6 => Dim::Product(next(), next()),
                _ => unreachable!(),
            }
        },
    )
}
fn axis(b: &[u8]) -> Axis {
    Axis {
        dim: dim(field(b, 0)),
        role: match tag(field(b, 1)) {
            1 => AxisRole::None,
            2 => AxisRole::Time,
            3 => AxisRole::Batch,
            _ => unreachable!(),
        },
    }
}
fn ty(b: &[u8]) -> Type {
    fold(
        b,
        |b| match tag(b) {
            3 | 6 | 8 => vec![arg(b, 0)],
            4 => items(arg(b, 0)).collect(),
            _ => vec![],
        },
        |b, mut parts| {
            let first = arg(b, 0);
            match tag(b) {
                0 => Type::Tensor(precision(first), items(arg(b, 1)).map(axis).collect()),
                1 => Type::Key(
                    text(first).to_owned(),
                    u32::from_le_bytes(arg(b, 1).try_into().unwrap()),
                ),
                2 => Type::Token(if tag(first) == 0 {
                    Channel::Strict
                } else {
                    Channel::Named(text(arg(first, 0)).to_owned())
                }),
                3 => Type::State(Box::new(parts.pop().unwrap())),
                4 => Type::Tuple(parts),
                5 => Type::Term(text(first).to_owned()),
                6 => Type::Set(Box::new(parts.pop().unwrap())),
                7 => Type::Opaque(text(first).to_owned(), arg(b, 1).try_into().unwrap()),
                8 => Type::Distribution(Box::new(parts.pop().unwrap())),
                9 => Type::Shaped(precision(first)),
                _ => unreachable!(),
            }
        },
    )
}
pub(super) fn port(b: &[u8]) -> Port {
    let r = field(b, 1);
    let role = match tag(r) {
        0 => Role::Value,
        1 => Role::Input,
        2 => Role::Output,
        3 => Role::Parameter {
            slot: unsigned(arg(r, 0)),
            instance: unsigned(arg(r, 1)),
        },
        4 => Role::Buffer,
        5 => {
            let law = arg(r, 0);
            Role::State {
                law: if tag(law) == 0 {
                    StateLaw::Recurrent
                } else {
                    StateLaw::Append(arg(law, 0)[0])
                },
                delay: unsigned(arg(r, 1)),
            }
        }
        6 => Role::Decay,
        7 => Role::RuleState,
        8 => Role::Objective,
        9 => Role::Metric,
        _ => unreachable!(),
    };
    Port {
        ty: ty(field(b, 0)),
        role,
        name: some(field(b, 2)).map(|s| text(s).to_owned()),
    }
}
fn range(b: &[u8]) -> Range {
    Range {
        low: dim(field(b, 0)),
        high: some(field(b, 1)).map(dim),
    }
}
fn constraint(b: &[u8]) -> Constraint {
    fold(
        b,
        |b| {
            if tag(b) == 3 {
                items(arg(b, 2)).collect()
            } else {
                vec![]
            }
        },
        |b, premises| {
            let left = dim(arg(b, 0));
            let right = arg(b, 1);
            match tag(b) {
                0 => Constraint::Equal(left, dim(right)),
                1 => Constraint::Divisible(left, signed(right)),
                2 => Constraint::Within(left, range(right)),
                3 => Constraint::Conditioned {
                    left,
                    right: dim(right),
                    premises,
                },
                _ => unreachable!(),
            }
        },
    )
}
pub(super) fn constraints(b: &[u8]) -> Vec<Constraint> {
    items(b).map(constraint).collect()
}
pub(super) fn scope(b: &[u8]) -> Scope {
    let lengths = items(field(b, 0))
        .map(|l| {
            if tag(l) == 0 {
                Length::Open(some(arg(l, 0)).map(range))
            } else {
                Length::Fresh(range(arg(l, 0)))
            }
        })
        .collect();
    Scope {
        lengths,
        constraints: constraints(field(b, 1)),
    }
}
pub(super) fn setting(b: &[u8]) -> Setting {
    let v = arg(b, 0);
    match tag(b) {
        0 => Setting::Number(dtype(field(v, 0)), field(v, 1).to_vec()),
        1 => Setting::Numbers(dtype(v), items(arg(b, 1)).map(<[u8]>::to_vec).collect()),
        2 => Setting::Axes(items(v).map(|x| x[0]).collect()),
        3 => Setting::Length(dim(v)),
        4 => Setting::Literal(v.to_vec()),
        5 => Setting::Common([Common::Zero, Common::MinusZero, Common::One][tag(v) as usize]),
        _ => unreachable!(),
    }
}
fn setting_type(b: &[u8]) -> SettingType {
    match tag(b) {
        0 => SettingType::Number(
            dtype(arg(b, 0)),
            some(arg(b, 1)).map(signed),
            some(arg(b, 2)).map(signed),
        ),
        1 => SettingType::Numbers(dtype(arg(b, 0))),
        2 => SettingType::Axes,
        3 => SettingType::Length(unsigned(arg(b, 0))),
        4 => SettingType::Literal,
        _ => unreachable!(),
    }
}
fn path(b: &[u8]) -> Vec<u64> {
    items(b).map(unsigned).collect()
}
fn source(b: &[u8]) -> Source {
    let first = arg(b, 0);
    match tag(b) {
        0 => Source::Operand {
            port: unsigned(first),
            path: path(arg(b, 1)),
        },
        1 => Source::Setting(unsigned(first)),
        2 => Source::Result {
            port: unsigned(first),
            path: path(arg(b, 1)),
        },
        3 if tag(first) == 0 => Source::Fresh(Fresh::Builtin {
            computation: text(arg(first, 0)).to_owned(),
            inputs: path(arg(first, 1)),
            range: range(arg(first, 2)),
            guard: Guard::WithinRange,
            fault: fault(arg(first, 4)),
            site: unsigned(arg(first, 5)),
        }),
        3 => Source::Fresh(Fresh::Row {
            row: unsigned(arg(first, 0)),
            result: unsigned(arg(first, 1)),
            path: path(arg(first, 2)),
        }),
        _ => unreachable!(),
    }
}
pub(super) fn fault(b: &[u8]) -> Fault {
    use Fault::*;
    [
        ShapeMismatch,
        AxisMissing,
        ElementCount,
        NotPermutation,
        SettingInvalid,
        EmptyAxis,
        IntegerOverflow,
        NotExact,
        IndexOutside,
        DivisorNotPositive,
        SwitchIndexOutside,
        LoopBoundExceeded,
        OpaqueFault,
    ][tag(b) as usize]
}
fn expr_type(mut b: &[u8]) -> ExprType {
    let mut depth = 0;
    while tag(b) == 3 {
        depth += 1;
        b = arg(b, 0)
    }
    let mut out = match tag(b) {
        0 => ExprType::Int,
        1 => ExprType::Bool,
        2 => ExprType::Digit,
        _ => unreachable!(),
    };
    for _ in 0..depth {
        out = ExprType::List(Box::new(out))
    }
    out
}
pub(super) fn expr(b: &[u8]) -> Expr {
    use Expr::*;
    fold(
        b,
        |b| match tag(b) {
            0..=4 => vec![],
            5 => items(arg(b, 1)).collect(),
            _ => items(&b[4..]).collect(),
        },
        |b, parts| {
            if tag(b) == 5 {
                return List(expr_type(arg(b, 0)), parts);
            }
            let mut parts = parts.into_iter().map(Box::new);
            let mut n = || parts.next().unwrap();
            match tag(b) {
                0 => Int(signed(arg(b, 0))),
                1 => Local(unsigned(arg(b, 0))),
                2 => Setting(unsigned(arg(b, 0))),
                3 => Declared,
                4 => Shape(unsigned(arg(b, 0))),
                6 => Range(n()),
                7 => Each(n(), n()),
                8 => Keep(n(), n()),
                9 => At(n(), n()),
                10 => Count(n()),
                11 => Product(n()),
                12 => Stride(n(), n()),
                13 => Find(n(), n()),
                14 => Permutation(n()),
                15 => Add(n(), n()),
                16 => Sub(n(), n()),
                17 => Mul(n(), n()),
                18 => Mod(n(), n()),
                19 => Power(n(), n()),
                20 => Equal(n(), n()),
                21 => Less(n(), n()),
                22 => And(n(), n()),
                23 => Or(n(), n()),
                24 => Not(n()),
                25 => Choose(n(), n(), n()),
                26 => Bits(n(), n(), n()),
                27 => Digit(n(), n()),
                _ => unreachable!(),
            }
        },
    )
}
pub(super) fn signature(b: &[u8]) -> Signature {
    let child = field(b, 6);
    let count = unsigned(arg(child, 0));
    Signature {
        elements: items(field(b, 0))
            .map(|v| ElementVariable {
                domain: items(field(v, 0)).map(dtype).collect(),
                unit_class: some(field(v, 1)).map(unsigned),
            })
            .collect(),
        operands: items(field(b, 1))
            .map(|o| {
                if tag(o) == 0 {
                    OperandRule::One(port(arg(o, 0)))
                } else {
                    OperandRule::Group(unsigned(arg(o, 0)))
                }
            })
            .collect(),
        results: items(field(b, 2))
            .map(|r| match tag(r) {
                0 => ResultRule::One(port(arg(r, 0))),
                1 => ResultRule::Group(unsigned(arg(r, 0))),
                2 => ResultRule::Repeat(port(arg(r, 0)), expr(arg(r, 1))),
                _ => unreachable!(),
            })
            .collect(),
        settings: items(field(b, 3)).map(setting_type).collect(),
        lengths: items(field(b, 4))
            .map(|l| items(l).map(source).collect())
            .collect(),
        constraints: constraints(field(b, 5)),
        children: if tag(child) == 0 {
            ChildRule::Exactly(count)
        } else {
            ChildRule::AtLeast(count)
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::se3::Value;
    #[test]
    fn scope_examples_with_entry_predicates() {
        use Constraint::Equal;
        use Dim::{Add, Length, Quotient};
        let entry = [
            vec![],
            vec![Equal(Length(0), Length(1))],
            vec![],
            vec![],
            vec![],
            vec![Equal(
                Add(Box::new(Length(0)), Box::new(Length(5))),
                Length(2),
            )],
            vec![Equal(Length(0), Quotient(Box::new(Length(1)), 0))],
        ];
        let mut cases = 0;
        let mut lines = include_str!("../../../../schemas/air-se3/examples-v1.txt").lines();
        while let Some(head) = lines.next() {
            if !head.starts_with("refused scope: ") {
                continue;
            }
            let hex = lines
                .by_ref()
                .find_map(|line| line.strip_prefix("  bytes "))
                .unwrap();
            let raw: Vec<_> = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            Value::read("scope", &raw).unwrap();
            let failure = scope(&raw).validate(&entry[cases]).unwrap_err();
            let answer = lines.next().unwrap().strip_prefix("  answer ").unwrap();
            assert_eq!(
                format!("{}: {}", failure.kind, failure.reason),
                answer,
                "{head}"
            );
            cases += 1;
        }
        assert_eq!(cases, entry.len());
    }
}
