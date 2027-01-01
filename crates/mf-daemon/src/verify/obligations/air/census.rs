//! Count the ordered uses from the AIR text bytes independently of the adapter.
use super::*;
use mf_air::{Arena, Control, Op, Role, registry};

fn census(reader: &Reader, attached: bool, frame: &str, usage: usize, affine: bool) {
    let n = from_air(reader).unwrap();
    let mut db = Contracts::default();
    if attached {
        let mut c = Contract::standard(false);
        c.clauses.insert(Clause::Gradient("out".into()));
        let key = db.put_contract(c).unwrap();
        let mut todo = vec![&n];
        let mut seen = BTreeSet::new();
        while let Some(node) = todo.pop() {
            if !seen.insert(node.id()) {
                continue;
            }
            db.attach(node.subject(), key).unwrap();
            todo.extend(node.children());
        }
    }
    let g = obligations(&n, &db, Preset::Balanced).unwrap();
    let mut uses = 0;
    let text = reader.text();
    let mut rows = Vec::new();
    for (id, line) in text.lines().skip(1).enumerate() {
        let (head, args) = line.rsplit_once(" (").unwrap();
        let args = args.split_once(')').unwrap().0;
        let regions = head
            .split_once(" regions=[")
            .map_or("", |(_, r)| r.trim_end_matches(']'));
        let ids = |s: &str| {
            s.split(", ")
                .filter(|v| !v.is_empty())
                .map(|v| v.trim_start_matches('%').parse::<usize>().unwrap())
                .collect::<Vec<_>>()
        };
        let mut links = ids(regions);
        links.extend(ids(args));
        for (position, source) in links.iter().enumerate() {
            let obligation = &g.checks[&format!("n{id}/use.{position}")];
            assert_eq!(obligation.deps().len(), 1);
            assert!(obligation.deps()[0].starts_with(&format!("n{source}/")));
            uses += 1;
        }
        let op = head.split('"').nth(1);
        rows.push((op, links));
        let duties: &[&str] = match op {
            Some("cond") => &["termination_test"],
            Some("while") => &["termination_test", "termination_step"],
            Some("scan") => &["termination_step"],
            Some("call") => &["termination_call"],
            _ => &[],
        };
        for duty in duties {
            assert!(g.checks.contains_key(&format!("n{id}/{duty}")), "{line}");
        }
        assert_eq!(
            g.checks.contains_key(&format!("n{id}.out/gradient")),
            attached,
            "{line}"
        );
        assert!(g.checks.keys().any(|k| k.starts_with(&format!("n{id}/"))));
    }
    assert_eq!(
        g.checks.keys().filter(|k| k.contains("/use.")).count(),
        uses
    );
    // Follow the outer frame through its body to the consumer. In a scan
    // the carry precedes any stacked value.
    let (_, frame_links) = rows
        .iter()
        .rev()
        .find(|(op, _)| *op == Some(frame))
        .unwrap();
    let output = *rows[frame_links[0]].1.last().unwrap();
    let (op, links) = &rows[output];
    let operands = if affine {
        assert_eq!(*op, Some("proj"));
        let (op, tuple) = &rows[links[0]];
        assert_eq!(*op, Some("tuple"));
        assert_eq!(tuple.iter().filter(|&&id| id == tuple[0]).count(), 1);
        &tuple[1..]
    } else {
        assert_eq!(*op, Some(if usage == 0 { "neg" } else { "add" }));
        &links[..]
    };
    if usage == 0 {
        assert_eq!(operands.len(), usize::from(!affine));
    } else {
        assert_eq!(operands.len(), 2);
        assert_eq!(operands[0] == operands[1], usage == 2);
    }
    assert!(!g.checks.keys().any(|k| k.ends_with("/ContractMissing")));
}

// One genuine signature per operation. Vary the surrounding uses also
// for nullary and unary operations, whose own arity cannot be changed.
fn example(
    b: &mut AirBuilder,
    name: &str,
    same: bool,
    scan: bool,
    next: &mut Option<usize>,
) -> (usize, Type) {
    let v = || Type::f32([Dim::Lit(2)]);
    let f = || Type::f32([]);
    let key = || Type::Key("threefry2x32".into(), 1);
    let token = || Type::Token("log".into());
    let mut op = Op::new(registry::lookup(name, 1).unwrap().clone(), v(), [0, 0]);
    let mut regions = vec![];
    let constant = |b: &mut AirBuilder, ty| b.op(Op::builtin("const", ty, 0), &[]);
    let args = match name {
        "const" | "input" | "param" | "weight" => vec![],
        "add" | "sub" | "mul" | "div" | "lt" | "ge" | "reduce_sum" | "where" | "tuple"
        | "matmul" => {
            if name == "matmul" {
                op.ty = Type::f32([Dim::Lit(2), Dim::Lit(2)]);
            }
            let x = constant(b, op.ty.clone());
            let y = if same { x } else { constant(b, op.ty.clone()) };
            if name == "tuple" {
                op.ty = Type::Tuple(vec![v(), v()]);
            }
            if matches!(name, "where" | "matmul") {
                vec![x, y, constant(b, op.ty.clone())]
            } else {
                vec![x, y]
            }
        }
        "proj" => {
            let x = constant(b, v());
            vec![b.op(Op::builtin("tuple", Type::Tuple(vec![v()]), 0), &[x])]
        }
        "call" | "cond" | "while" | "scan" => {
            let p = b.op(Op::builtin("param", v(), 0), &[]);
            let x = constant(b, v());
            let mut args = vec![x];
            if name == "scan" {
                regions.push(b.region(&[v(), f()], &[p]));
                args.push(constant(b, v()));
                op.control = Some(Control::Scan {
                    steps: Dim::Lit(2),
                    axis: 0,
                    reverse: false,
                    carry: 1,
                });
            } else {
                let body = b.region(&[v()], &[p]);
                regions.push(body);
                if name == "cond" {
                    regions.push(body);
                    args.insert(0, constant(b, Type::boolean()));
                    op.control = Some(Control::Cond);
                } else if name == "while" {
                    let test = constant(b, Type::boolean());
                    regions.insert(0, b.region(&[v()], &[test]));
                    op.control = Some(Control::While {
                        maximum: 2,
                        carry: 1,
                    });
                }
            }
            args
        }
        "state_in" | "state_out" => {
            op.ty = Type::State(Box::new(v()));
            op.role = Role::State("s".into());
            if name == "state_in" {
                vec![]
            } else {
                let mut input = Op::builtin("state_in", op.ty.clone(), 0);
                input.role = op.role.clone();
                op.control = Some(Control::State { delay: 1 });
                vec![b.op(input, &[]), constant(b, v())]
            }
        }
        "emit" | "fault" => {
            op.ty = token();
            op.def.effect = "visible(log)".into();
            vec![
                b.op(Op::builtin("param", token(), 0), &[]),
                constant(b, v()),
            ]
        }
        "rng_split" | "fold_in" | "rng_bits" | "sample" | "bernoulli" => {
            let x = b.op(Op::builtin("param", key(), 0), &[]);
            let x = if scan && matches!(name, "rng_bits" | "sample" | "bernoulli") {
                let pair = b.op(
                    Op::builtin("rng_split", Type::Tuple(vec![key(), key()]), 2),
                    &[x],
                );
                *next = Some(b.op(Op::builtin("proj", key(), 0), &[pair]));
                b.op(Op::builtin("proj", key(), 1), &[pair])
            } else {
                x
            };
            if name == "fold_in" {
                op.ty = key();
                let ty = Type::Scalar(mf_air::Precision {
                    requested: mf_air::DType::U32,
                    floor: None,
                    unit: None,
                });
                vec![x, constant(b, ty)]
            } else {
                if name == "rng_split" {
                    op.ty = Type::Tuple(vec![key()]);
                    op.words[0] = 1;
                } else {
                    op.control = Some(Control::Random { stream: "a".into() });
                }
                vec![x]
            }
        }
        _ => vec![constant(b, v())],
    };
    let ty = op.ty.clone();
    (b.apply(op, &regions, &args), ty)
}

#[test]
fn inventory_by_use_contract_and_region() {
    let mut cells = 0;
    let mut designs = BTreeSet::new();
    for name in registry::names() {
        for usage in 0..3 {
            for frame in ["call", "cond", "scan"] {
                let mut b = AirBuilder::new();
                let mut next = None;
                let (mut x, mut t) = example(&mut b, name, usage == 2, frame == "scan", &mut next);
                let v = Type::f32([Dim::Lit(2)]);
                let f = Type::f32([]);
                let special = match name {
                    "emit" | "fault" => Some(Type::Token("log".into())),
                    "rng_split" | "fold_in" | "rng_bits" | "sample" | "bernoulli" => {
                        Some(Type::Key("threefry2x32".into(), 1))
                    }
                    "param" => Some(v.clone()),
                    _ => None,
                };
                // These are root-only operations. Their uses cross the
                // frame through parameters or through the root yield.
                let root_only = matches!(name, "input" | "state_in" | "state_out");
                let outer = if name == "state_in" {
                    let mut out = Op::builtin("state_out", t.clone(), 0);
                    out.role = Role::State("s".into());
                    out.control = Some(Control::State { delay: 1 });
                    let value = b.op(Op::builtin("const", v.clone(), 0), &[]);
                    b.op(out, &[x, value])
                } else {
                    x
                };
                if let Type::Tuple(ports) = &t {
                    t = ports[0].clone();
                    x = b.op(Op::builtin("proj", t.clone(), 0), &[x]);
                }
                if root_only {
                    x = b.op(Op::builtin("param", v.clone(), 0), &[]);
                    t = v.clone();
                }
                let affine = matches!(t, Type::Token(_) | Type::Key(..));
                if affine {
                    // Consume the resource exactly once. The neighbouring
                    // unrestricted ports may be distinct or shared.
                    let mut fields = vec![t.clone()];
                    let mut args = vec![x];
                    if usage != 0 {
                        let a = b.op(Op::builtin("const", v.clone(), 0), &[]);
                        let other = if usage == 2 {
                            a
                        } else {
                            b.op(Op::builtin("const", v.clone(), 1), &[])
                        };
                        args.extend([a, other]);
                        fields.extend([v.clone(), v.clone()]);
                    }
                    let tuple = b.op(Op::builtin("tuple", Type::Tuple(fields), 0), &args);
                    x = b.op(Op::builtin("proj", t.clone(), 0), &[tuple]);
                } else {
                    let mut args = vec![x];
                    if usage == 1 {
                        args.push(b.op(Op::builtin("const", t.clone(), 1), &[]));
                    }
                    if usage == 2 {
                        args.push(x);
                    }
                    x = b.op(
                        Op::builtin(if usage == 0 { "neg" } else { "add" }, t.clone(), 0),
                        &args,
                    );
                }
                let mut args = vec![];
                let mut params = vec![];
                if frame == "scan" || root_only || special.is_some() {
                    let carry = special.unwrap_or(v.clone());
                    params.push(carry.clone());
                    args.push(if name == "input" {
                        outer
                    } else {
                        b.op(Op::builtin("input", carry, 0), &[])
                    });
                }
                // A draw consumes a key. The scan must also yield its
                // next key, so split the carry before drawing.
                let mut op = Op::builtin(frame, t.clone(), 0);
                let mut yields = vec![x];
                if frame == "scan" {
                    params.push(f);
                    args.push(b.op(Op::builtin("input", v.clone(), 1), &[]));
                    op.control = Some(Control::Scan {
                        steps: Dim::Lit(2),
                        axis: 0,
                        reverse: false,
                        carry: 1,
                    });
                    if t != params[0] {
                        let c = next.unwrap_or_else(|| {
                            b.op(Op::builtin("param", params[0].clone(), 0), &[])
                        });
                        yields.insert(0, c);
                        if let Type::Tensor(p, dims) = &t {
                            let mut out = vec![Dim::Lit(2)];
                            out.extend(dims.clone());
                            op.ty =
                                Type::Tuple(vec![params[0].clone(), Type::Tensor(p.clone(), out)]);
                        }
                    }
                }
                if affine && usage == 2 {
                    let duplicate = b.region(&params, &[x, x]);
                    assert!(
                        matches!(
                            Arena::default().intern(&b, duplicate),
                            Err(mf_air::Error::Invalid(
                                "consume a key, token or state once per path"
                            ))
                        ),
                        "{name} {frame}"
                    );
                }
                let r = b.region(&params, &yields);
                let mut children = vec![r];
                if frame == "cond" {
                    children.push(r);
                    args.insert(0, b.op(Op::builtin("input", Type::boolean(), 2), &[]));
                    op.control = Some(Control::Cond);
                }
                let y = b.apply(op, &children, &args);
                let root = if root_only && name != "input" {
                    b.region(&[], &[outer, y])
                } else {
                    y
                };
                let mut arena = Arena::default();
                let result = arena.intern(&b, root);
                if let Ok(id) = &result {
                    designs.insert((name, frame, arena.read(*id).unwrap().text()));
                }
                for attached in [false, true] {
                    cells += 1;
                    let id = result
                        .as_ref()
                        .unwrap_or_else(|e| panic!("{name} {frame} {usage}: {e:?}"));
                    census(&arena.read(*id).unwrap(), attached, frame, usage, affine);
                }
            }
        }
    }
    assert_eq!(designs.len(), 40 * 3 * 3);
    assert_eq!(cells, 40 * 3 * 2 * 3);
}
