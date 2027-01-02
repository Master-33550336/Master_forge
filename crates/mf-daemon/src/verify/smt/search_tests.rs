use super::*;
use mf_air::v3_types::{
    Dim::{Length as Var, Literal as Num},
    Range,
};
use std::time::{Duration, Instant};

fn open(n: i64) -> Length {
    Length::Open(Some(Range {
        low: Num(1),
        high: Some(Num(n)),
    }))
}
fn pins() -> (Scope, Vec<Site>) {
    let scope = Scope {
        lengths: vec![open(4)],
        constraints: vec![
            Constraint::Divisible(Var(0), 2),
            Constraint::Equal(Var(0), Num(2)),
            Constraint::Equal(Var(0), Num(4)),
            Constraint::Equal(Var(0), Num(4)),
        ],
    };
    let sites = (0..3)
        .map(|block| Site {
            block,
            kind: SiteKind::Config,
            cost: 1,
            repair: RepairClass::Architecture,
            count: 1,
        })
        .collect();
    (scope, sites)
}
#[test]
fn no_forged_or_partial_site_list() {
    let (scope, mut sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    for bad in [
        "sat ((d0 4))",
        "unsat (s2 s2)",
        "unsat (s3)",
        "unsat (s01)",
        "unsat",
        "unsat (s0) sat",
        "unknown (s1)",
        "unsat (d0)",
    ] {
        assert!(q.read(bad.as_bytes(), 0).is_err(), "{bad}");
    }
    for engine in [Engine::Z3, Engine::Cvc5] {
        let script = q.commands(engine, 4096).unwrap();
        assert!(script.check.contains("produce-unsat-cores true"));
        assert!(!script.check.contains("minimize"));
        assert_eq!(script.check.matches(":named s").count(), 3);
        assert_eq!(script.on_sat, "(get-value (d0))\n");
        assert_eq!(script.on_unsat, "(get-unsat-core)\n");
        assert!(q.commands(engine, script.check.len()).is_err());
    }
    sites[0].count = 0;
    assert!(check_widths(&scope, &sites).is_err());
    sites[0].count = usize::MAX;
    assert!(check_widths(&scope, &sites).is_err());
}
#[test]
fn deletion_rechecks_just_the_core_against_the_laws() {
    let (scope, sites) = pins();
    let q = check_widths(&scope, &sites).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let raw = b"unsat (s0 s1 s2)";
    let probe = |trial: &Question<'_>, _: Instant| {
        let script = trial.commands(Engine::Z3, 4096).unwrap();
        let s = &script.check;
        assert!(s.contains("(mod d0 2)"));
        Ok(if !s.contains(":named s0") {
            b"sat ((d0 4))".to_vec()
        } else if s.contains(":named s2") {
            b"unsat (s0 s2)".to_vec()
        } else {
            b"sat ((d0 2))".to_vec()
        })
    };
    assert_eq!(
        q.minimal_core(raw, 4, until, probe).unwrap(),
        Core {
            sites: vec![0, 2],
            minimal: true
        }
    );
    assert!(!q.minimal_core(raw, 1, until, probe).unwrap().minimal);
    assert!(q.minimal_core(b"unsat (s1)", 4, until, probe).is_err());
    assert!(q.minimal_core(raw, 0, until, probe).is_err());
    assert!(
        q.minimal_core(raw, 4, Instant::now(), |_, _| panic!())
            .is_err()
    );
    assert!(
        q.minimal_core(raw, 4, until, |_, _| Ok(b"unknown".to_vec()))
            .is_err()
    );
}
fn pipeline() -> Pipeline {
    Pipeline {
        first: 1,
        last: Some(9),
        step: 2,
        ops: vec![
            Op::Window {
                width: 3,
                stride: 2,
                pad: 1,
            },
            Op::Exact(2),
        ],
    }
}
#[test]
fn violating_lengths_must_be_in_the_progression_and_fail_original_guards() {
    let p = pipeline();
    let q = check_lengths(&p).unwrap();
    for n in 0..12 {
        let raw = format!("sat ((d0 {n}))");
        assert_eq!(q.read(raw.as_bytes(), 0).is_ok(), matches!(n, 1 | 5 | 9));
    }
    for op in [
        Op::Exact(0),
        Op::Ceil(-1),
        Op::Window {
            width: 1,
            stride: 0,
            pad: 0,
        },
        Op::Window {
            width: 1,
            stride: 1,
            pad: -1,
        },
    ] {
        assert!(
            check_lengths(&Pipeline {
                ops: vec![op],
                ..pipeline()
            })
            .is_err()
        );
    }
    assert!(
        check_lengths(&Pipeline {
            last: Some(0),
            ..pipeline()
        })
        .is_err()
    );
    assert!(
        check_lengths(&Pipeline {
            step: 0,
            ..pipeline()
        })
        .is_err()
    );
    let mut p = pipeline();
    p.ops[1] = Op::Ceil(2);
    assert!(check_lengths(&p).unwrap().read(b"sat ((d0 1))", 0).is_err());
    p.ops[0] = Op::Window {
        width: 4,
        stride: 1,
        pad: 1,
    };
    assert!(check_lengths(&p).unwrap().read(b"sat ((d0 1))", 0).is_ok());
}
#[test]
fn a_cost_corner_is_admissible_or_only_an_enclosure() {
    let mut c = CostBound {
        domain: Scope {
            lengths: vec![open(4), open(4)],
            constraints: vec![],
        },
        owners: vec![5, 9],
        charges: vec![(5, Var(0)), (9, Var(1))],
        bound: 7,
    };
    assert_eq!(c.corner(&[1, 1]).unwrap(), Corner::Violation(vec![4, 4]));
    c.domain.constraints.push(Constraint::Equal(
        Dim::Add(Box::new(Var(0)), Box::new(Var(1))),
        Num(5),
    ));
    assert!(c.corner(&[1, 1]).is_err());
    assert_eq!(c.corner(&[1, 4]).unwrap(), Corner::Search);
    assert!(
        check_cost_bound(&c)
            .unwrap()
            .read(b"sat ((d0 4)(d1 4))", 0)
            .is_err()
    );
    c.bound = 8;
    assert_eq!(c.corner(&[1, 4]).unwrap(), Corner::Upper(8));
    c.bound = 4;
    assert!(
        check_cost_bound(&c)
            .unwrap()
            .read(b"sat ((d0 1)(d1 4))", 0)
            .is_ok()
    );
    c.charges[0].1 = Dim::Remainder(Box::new(Var(0)), 3);
    assert_eq!(c.corner(&[1, 4]).unwrap(), Corner::Search);
    c.charges[0].0 = 9;
    assert!(check_cost_bound(&c).is_err());
    c.charges.pop();
    assert!(check_cost_bound(&c).is_err());
}
#[test]
fn one_pair_does_not_cover_every_input() {
    let r = Relation {
        inputs: vec![Some((1, 4))],
        outputs: vec![Some((-2, 2))],
        pre: vec![],
        assumptions: vec![],
        post: vec![Test::Equal(Var(0), Dim::Scale(2, Box::new(Var(1))))],
    };
    let [a, b, c] = vacuity(&r).unwrap();
    assert!(a.read(b"sat ((d0 3))", 0).is_ok());
    assert!(b.read(b"sat ((d0 2)(d1 1))", 0).is_ok());
    assert!(b.read(b"sat ((d0 2)(d1 (- 1)))", 0).is_err());
    assert!(c.read(b"sat ((d0 2))", 5).is_err());
    assert!(c.read(b"sat ((d0 3))", 4).is_err());
    assert!(c.read(b"sat ((d0 3))", 5).is_ok());
    for engine in [Engine::Z3, Engine::Cvc5] {
        assert!(c.commands(engine, 4096).unwrap().check.contains("forall"));
    }
    let mut r = r;
    r.outputs[0] = None;
    assert!(
        vacuity(&r).unwrap()[2]
            .read(b"sat ((d0 3))", usize::MAX)
            .is_err()
    );
    r.assumptions.push(Test::Equal(Var(1), Num(2)));
    assert!(vacuity(&r).is_err());
}

#[test]
fn coupled_cost_needs_all_slices_and_the_actual_width_edges() {
    // d0 is even, d1=d0, and d0*d2<=10. The separate maxima
    // d0=4,d2=6 are incompatible. The two slice maxima are 10 and 8.
    let mut c = CostBound {
        domain: Scope {
            lengths: vec![open(4), open(4), open(6)],
            constraints: vec![
                Constraint::Divisible(Var(0), 2),
                Constraint::Equal(Var(1), Var(0)),
                Constraint::Within(
                    Dim::Product(Box::new(Var(0)), Box::new(Var(2))),
                    Range {
                        low: Num(0),
                        high: Some(Num(10)),
                    },
                ),
            ],
        },
        owners: vec![9],
        charges: vec![(9, Dim::Product(Box::new(Var(1)), Box::new(Var(2))))],
        bound: 10,
    };
    assert_eq!(
        c.partitioned_corner(&[2, 2, 5], 0, 2).unwrap(),
        Corner::Upper(10)
    );
    assert_eq!(
        c.partitioned_corner(&[2, 2, 5], 0, 1).unwrap(),
        Corner::Search
    );
    c.domain.constraints.remove(1);
    assert_eq!(
        c.partitioned_corner(&[2, 2, 5], 0, 2).unwrap(),
        Corner::Search
    );
    c.bound = 9;
    assert_eq!(
        c.partitioned_corner(&[2, 2, 5], 0, 2).unwrap(),
        Corner::Violation(vec![2, 2, 5])
    );
}

#[test]
fn bounded_signed_outputs_replay_without_making_them_shape_extents() {
    let r = Relation {
        inputs: vec![Some((1, 4))],
        outputs: vec![Some((-3, 2))],
        pre: vec![Test::Different(Var(0), Num(2))],
        assumptions: vec![Test::AtMost(Var(0), Num(3))],
        post: vec![Test::Equal(
            Dim::Product(Box::new(Var(1)), Box::new(Var(1))),
            Var(0),
        )],
    };
    let [a, b, c] = vacuity(&r).unwrap();
    assert_eq!(
        b.read(b"sat ((d0 1)(d1 (- 1)))", 0).unwrap(),
        Answer::Candidate(Purpose::Pair, vec![1, -1])
    );
    assert!(a.read(b"sat ((d0 2))", 0).is_err());
    assert!(a.read(b"sat ((d0 4))", 0).is_err());
    assert!(b.read(b"sat ((d0 1)(d1 (- 0)))", 0).is_err());
    assert!(c.read(b"sat ((d0 1))", 6).is_err());
    assert!(c.read(b"sat ((d0 3))", 6).is_ok());
    let mut bad = r;
    bad.outputs[0] = None;
    assert!(vacuity(&bad).is_err());
    bad.post = vec![Test::Equal(Var(0), Dim::Quotient(Box::new(Var(1)), 0))];
    assert!(vacuity(&bad).is_err());
}

#[test]
fn original_width_implications_are_never_dropped() {
    let scope = Scope {
        lengths: vec![open(9)],
        constraints: vec![Constraint::Conditioned {
            left: Var(0),
            right: Num(4),
            premises: vec![Constraint::Divisible(Var(0), 2)],
        }],
    };
    let q = check_widths(&scope, &[]).unwrap();
    for n in 1..=9 {
        let raw = format!("sat ((d0 {n}))");
        assert_eq!(q.read(raw.as_bytes(), 0).is_ok(), n % 2 != 0 || n == 4);
    }
    assert_eq!(q.read(b"unknown", 0).unwrap(), Answer::Unknown);
    assert_eq!(
        q.read(b"unsat ()", 0).unwrap(),
        Answer::Unsat(Purpose::Width, vec![])
    );
    let unbounded = Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![Constraint::Equal(
            Dim::Product(Box::new(Var(0)), Box::new(Var(0))),
            Num(4),
        )],
    };
    assert!(check_widths(&unbounded, &[]).is_err());
}

#[test]
fn contract_output_enumeration_visits_the_last_tuple_and_does_not_wrap() {
    let r = Relation {
        inputs: vec![None],
        outputs: vec![Some((0, 2)), Some((i64::MAX - 1, i64::MAX))],
        pre: vec![],
        assumptions: vec![],
        post: vec![
            Test::Equal(Var(1), Num(2)),
            Test::Equal(Var(2), Num(i64::MAX)),
        ],
    };
    let q = &vacuity(&r).unwrap()[2];
    assert_eq!(q.read(b"sat ((d0 1))", 5).unwrap_err(), ReplayError::Budget);
    assert_eq!(
        q.read(b"sat ((d0 1))", 6).unwrap_err(),
        ReplayError::NotWitness
    );
    let mut r = r;
    r.outputs[0] = Some((i64::MIN, i64::MAX));
    assert_eq!(
        vacuity(&r).unwrap()[2]
            .read(b"sat ((d0 1))", usize::MAX)
            .unwrap_err(),
        ReplayError::Budget
    );
}

#[test]
fn interval_template_preserves_width_only_where_declared() {
    let mut c = crate::mf_verify::contracts::Contract::standard(false);
    c.domain = (1, 3);
    c.guarantee = (1, 2);
    c.preserve = true;
    let r = Relation::width_template(&c).unwrap();
    let [a, b, d] = vacuity(&r).unwrap();
    assert!(a.read(b"sat ((d0 3))", 0).is_ok());
    assert!(b.read(b"sat ((d0 1)(d1 1))", 0).is_ok());
    assert!(d.read(b"sat ((d0 3))", 2).is_ok());
    c.preserve = false;
    assert!(
        vacuity(&Relation::width_template(&c).unwrap()).unwrap()[2]
            .read(b"sat ((d0 3))", 2)
            .is_err()
    );
    c.domain.0 = 0;
    assert!(Relation::width_template(&c).is_err());
}

#[test]
fn an_open_product_stays_out_of_width_and_cost_queries() {
    let product = Dim::Product(Box::new(Var(1)), Box::new(Var(2)));
    let mut domain = Scope {
        lengths: vec![Length::Open(None); 3],
        constraints: vec![Constraint::Conditioned {
            left: Var(0),
            right: product.clone(),
            premises: vec![],
        }],
    };
    domain.validate(&[]).unwrap();
    assert!(check_widths(&domain, &[]).is_err());
    let cost = |domain| CostBound {
        domain,
        owners: vec![0],
        charges: vec![(0, Var(0))],
        bound: 4,
    };
    assert!(check_cost_bound(&cost(domain.clone())).is_err());
    domain.constraints = vec![Constraint::Conditioned {
        left: Var(0),
        right: Num(4),
        premises: domain.constraints,
    }];
    domain.validate(&[]).unwrap();
    assert!(check_widths(&domain, &[]).is_err());
    assert!(check_cost_bound(&cost(domain)).is_err());
}

#[test]
fn every_window_result_must_fit_before_search() {
    let mut p = Pipeline {
        first: i64::MAX,
        last: Some(i64::MAX),
        step: 1,
        ops: vec![Op::Window {
            width: 1,
            stride: 1,
            pad: 1,
        }],
    };
    assert!(p.violates(p.first).is_err());
    assert!(check_lengths(&p).is_err());
    p.ops.push(Op::Ceil(2));
    assert!(check_lengths(&p).is_err());
    p.first -= 2;
    p.step = 3;
    assert!(check_lengths(&p).is_ok());
    assert!(!p.violates(p.first).unwrap());
    p.last = None;
    p.step = 1;
    assert!(check_lengths(&p).is_err());
}

#[test]
fn only_a_cost_above_the_bound_is_a_witness() {
    let c = CostBound {
        domain: Scope {
            lengths: vec![open(4)],
            constraints: vec![],
        },
        owners: vec![0],
        charges: vec![(0, Var(0))],
        bound: 3,
    };
    let q = check_cost_bound(&c).unwrap();
    for bad in [b"sat ((d0 2))", b"sat ((d0 3))"] {
        assert_eq!(q.read(bad, 0), Err(ReplayError::NotWitness));
    }
    assert!(q.read(b"sat ((d0 4))", 0).is_ok());
    for engine in [Engine::Z3, Engine::Cvc5] {
        let script = q.commands(engine, 4096).unwrap();
        assert!(script.check.contains("(assert (> (+ 0 0 d0) 3))"));
    }
}

#[test]
fn lengths_ask_for_a_failure_and_contracts_for_an_input_without_a_pair() {
    let p = pipeline();
    let r = Relation {
        inputs: vec![None],
        outputs: vec![None],
        pre: vec![],
        assumptions: vec![],
        post: vec![Test::Equal(Var(0), Var(1))],
    };
    let [_, pair, none] = vacuity(&r).unwrap();
    for engine in [Engine::Z3, Engine::Cvc5] {
        let length = check_lengths(&p).unwrap().commands(engine, 4096).unwrap();
        assert!(
            length
                .check
                .contains("(assert (not (and g0 g1 (>= l1 1))))")
        );
        let yes = pair.commands(engine, 4096).unwrap();
        assert!(yes.check.contains("(assert (and true true (= d0 d1)))"));
        let no = none.commands(engine, 4096).unwrap();
        assert!(
            no.check
                .contains("(assert (forall ((d1 Int)) (not (and true true (= d0 d1)))))")
        );
    }
}
