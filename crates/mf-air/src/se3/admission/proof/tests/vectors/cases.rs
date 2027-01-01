use super::*;
use Dim::{Length as N, Literal as L};
use SettingType::Number;

pub(in crate::se3::admission::proof) fn condition(s: &str) -> Constraint {
    use Constraint::*;
    match s {
        "within(N,1..H+1)" => Within(
            N(1),
            Range {
                low: L(1),
                high: Some(Dim::Add(Box::new(N(0)), Box::new(L(1)))),
            },
        ),
        "conditioned(0,1,[equal(N,1)])" | "conditioned(0,1,[equal(N,2)])" => Conditioned {
            left: L(0),
            right: L(1),
            premises: vec![Equal(N(0), L(if s.contains("N,1") { 1 } else { 2 }))],
        },
        "equal(N,1)" => Equal(N(0), L(1)),
        "equal(N,2)" => Equal(N(0), L(2)),
        _ if s.starts_with("conditioned(N,N,") => {
            let last = if s.contains("within(") {
                Within(
                    N(0),
                    Range {
                        low: L(if s.contains("3..") { 3 } else { 2 }),
                        high: Some(N(0)),
                    },
                )
            } else {
                let factor = s
                    .split_once("scale(")
                    .unwrap()
                    .1
                    .split_once(',')
                    .unwrap()
                    .0
                    .parse()
                    .unwrap();
                Divisible(Dim::Scale(factor, Box::new(N(0))), 1)
            };
            Conditioned {
                left: N(0),
                right: N(0),
                premises: vec![Equal(N(0), L(0)), last],
            }
        }
        _ => panic!("{s}"),
    }
}

fn inputs(c: &Case) -> (Signature, Bounds) {
    let mut sig = empty();
    let mut b = Bounds::new();
    let key = |i: usize| domain::SETTINGS + ((i as u64) << 16);
    for item in array(get(c, "settings")) {
        let a = array(item);
        sig.settings.push(match a.as_slice() {
            ["u8", lo, hi] => Number(
                DType::U8,
                Some(lo.parse().unwrap()),
                Some(hi.parse().unwrap()),
            ),
            ["number", "u64", v] => {
                b.insert(key(0), Span::point(v.parse().unwrap()));
                Number(DType::U64, None, None)
            }
            ["numbers", "u64", items] => {
                let values = array(items);
                b.insert(key(0), Span::point(values.len() as i128));
                for (i, v) in values.iter().enumerate() {
                    b.insert(key(0) + 1 + i as u64, Span::point(v.parse().unwrap()));
                }
                SettingType::Numbers(DType::U64)
            }
            _ => panic!("{item}"),
        });
    }
    let count = get(c, "boolean_count")
        .parse()
        .unwrap_or_else(|_| array(get(c, "booleans")).len());
    sig.settings
        .extend(vec![Number(DType::Bool, None, None); count]);
    for (i, _) in array(get(c, "lengths")).iter().enumerate() {
        sig.settings.push(SettingType::Length(i as u64));
        sig.lengths.push(vec![Source::Setting(i as u64)]);
    }
    for (i, s) in array(get(c, "bounds")).iter().enumerate() {
        let a = array(s);
        b.insert(key(i), Span(a[0].parse().unwrap(), a[1].parse().unwrap()));
    }
    for (i, s) in array(get(c, "fixed")).iter().enumerate() {
        b.insert(key(i), Span::point(s.parse().unwrap()));
    }
    if let Some(s) = c.get("constraint") {
        sig.constraints.push(condition(s));
    }
    sig.constraints
        .extend(array(get(c, "constraints")).into_iter().map(condition));
    for (k, v) in [("source", false), ("declared", true)] {
        if let Some(shape) = c.get(k) {
            let dims = array(shape)
                .iter()
                .map(|x| L(x.parse().unwrap()))
                .collect::<Vec<_>>();
            if v {
                sig.results.push(ResultRule::One(port(&dims)));
            } else {
                sig.operands.push(operand(&dims));
            }
        }
    }
    (sig, b)
}

fn run_part(c: &Case, all: &Cases, m: &mut Meter) -> Step<()> {
    let site = c["test"];
    if site == "count proof" {
        let sig = empty();
        let mut p = plan(&sig);
        let e = expr(c["repeat"]);
        p.repeat = Some(&e);
        p.body = Some(c["body_data"].parse().unwrap());
        return p.arity(m);
    }
    let (sig, bounds) = inputs(c);
    let mut p = plan(&sig);
    let repeat = c.get("repeat").map(|s| expr(s));
    p.repeat = repeat.as_ref();
    p.emit = c
        .get("emit_count")
        .filter(|s| **s != "null")
        .map(|s| expr(s));
    p.body = c.get("body_data").map(|s| s.parse().unwrap());
    if let Some(e) = c.get("need") {
        p.instructions.push(Instruction::Need(expr(e)));
    }
    if let Some(e) = c.get("let") {
        p.instructions.push(Instruction::Let(expr(e)));
    }
    let x = c.get("expr").map(|s| expr(s));
    match site {
        "repeat" => p.repeat = x.as_ref(),
        "emit" => p.emit = x,
        "let" => p.instructions.push(Instruction::Let(x.unwrap())),
        "reduction" => p.reduction = x,
        "gives" => p.instructions.push(Instruction::Gives(x.unwrap())),
        "scalar" => p.instructions.push(Instruction::Emit(vec![Argument::Scalar(
            DType::I32,
            x.unwrap(),
        )])),
        "ordered lets" => {
            for id in array(c["order"]) {
                p.instructions.push(Instruction::Let(expr(all[id]["expr"])));
            }
        }
        "ordered expressions" => {
            for x in array(c["lets"]) {
                p.instructions.push(Instruction::Let(expr(x)));
            }
        }
        "count expression" => {
            if c["site"] != "emit" {
                p.repeat = x.as_ref();
            }
            if c["site"] != "repeat" {
                p.emit = x.clone();
            }
        }
        "view" | "rule" => {
            let inst = if let Some(groups) = c.get("groups") {
                let a = array(groups);
                if a.is_empty() {
                    Instruction::Emit(vec![Argument::View(
                        0,
                        List(ExprType::List(Box::new(ExprType::Digit)), vec![]),
                    )])
                } else {
                    view(
                        array(a[0])
                            .into_iter()
                            .map(|s| {
                                let pair = array(s);
                                (expr(pair[0]), expr(pair[1]))
                            })
                            .collect(),
                    )
                }
            } else {
                view(vec![(expr(c["extent"]), expr(c["step"]))])
            };
            p.instructions.push(inst);
        }
        "arity" | "signature domain" => (),
        _ => panic!("{site}"),
    }
    let run = |r: &mut Run<'_>| {
        let result = if matches!(site, "repeat" | "emit") {
            r.counts(&p)
        } else {
            r.rule(&p)
        };
        if r.replay
            && matches!(result, Err(Stop::Check(..)))
            && !matches!(get(c, "place"), "" | "null")
        {
            let actual = if !r.failed_path.is_empty() {
                let root = encoded(if site == "rule" { c["let"] } else { c["expr"] });
                let mut node = root.as_slice();
                for &i in r.failed_path.iter().rev() {
                    node = if tag(node) == 5 {
                        field(arg(node, 1), i)
                    } else {
                        arg(node, i)
                    };
                }
                assert!(matches!(decode::expr(node), Expr::Range(_)));
                "range".to_string()
            } else if matches!(site, "repeat" | "emit") {
                site.to_string()
            } else if p.emit.is_some() && site == "view" {
                format!("round {}", r.locals.last().unwrap().fixed().unwrap())
            } else {
                assert!(matches!(p.instructions.last(), Some(Instruction::Emit(_))));
                "view".to_string()
            };
            assert_eq!(actual, c["place"]);
        }
        result
    };
    match site {
        "arity" => p.arity(m),
        "signature domain" => from_box(m, true, bounds, |r| r.prefix(&p).map(|_| ())),
        "count expression" => from_box(m, false, bounds, |r| {
            r.settings(&p)?;
            r.multiplicity(p.repeat, false)?;
            r.multiplicity(p.emit.as_ref(), false)?;
            Ok(())
        }),
        _ => from_box(m, false, bounds, run),
    }
}

pub(super) fn run(c: &Case, all: &Cases) -> String {
    let mut m = Meter {
        cap: wire::limit_named("proof_steps"),
        used: 0,
    };
    match c["id"] {
        "slot" | "uncounted-local" => return rows::run(c, all),
        "correlated" => {
            return stopped(tree(&mut m, false, |r| {
                let mut sig = empty();
                sig.settings.push(Number(DType::Bool, None, None));
                r.settings(&plan(&sig))?;
                let source = r.eval(&int_list(vec![expr(array(c["source"])[0])]))?;
                r.operands.push(source);
                let Instruction::Emit(args) = view(vec![(expr(c["extent"]), expr(c["step"]))])
                else {
                    unreachable!()
                };
                r.emit(&args, None, None)
            }));
        }
        "reduce-loop" => {
            let b = Bounds::new();
            let mut r = Run::new(&mut m, &b, true);
            for (s, source) in [(c["axes"], false), (c["source"], true)] {
                let xs = array(s)
                    .into_iter()
                    .map(|i| r.int(i.parse().unwrap()))
                    .collect();
                let v = r.list(xs, NONE);
                if source {
                    r.operands.push(v)
                } else {
                    r.settings.push(v)
                }
            }
            let value = r.eval(&expr(c["expr"])).unwrap();
            assert_eq!(value.fixed().unwrap(), c["value"].parse::<i128>().unwrap());
            return "accept".into();
        }
        _ => (),
    }
    if c.contains_key("signature") {
        return rows::run(c, all);
    }
    match c["test"] {
        "official meter" => {
            m.used = c["start"].parse().unwrap();
            stopped(run_part(&all[c["subject"]], all, &mut m))
        }
        "isolated meter" => {
            let subject = &all[c["subject"]];
            assert!(matches!(
                run_part(subject, all, &mut m),
                Err(Stop::Check(..))
            ));
            m.used = m.cap - (m.used - 1);
            stopped(run_part(subject, all, &mut m))
        }
        "comparison" => {
            let b = Bounds::new();
            let mut r = Run::new(&mut m, &b, false);
            let span = Span(0, 3);
            let v = r.num(span, Dependency(0, span));
            r.settings.push(v);
            r.eval(&expr(c["expr"]))
                .unwrap()
                .truth()
                .map_or("unknown".into(), |v| v.to_string())
        }
        _ => {
            let a = run_part(c, all, &mut m);
            if let Some(s) = c.get("events") {
                assert_eq!(m.used, s.parse::<u64>().unwrap())
            }
            stopped(a)
        }
    }
}
