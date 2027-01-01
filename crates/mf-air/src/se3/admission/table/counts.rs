use super::*;
use boundary::{sum, unit};

fn tensor(rank: usize) -> Type {
    Type::Tensor(
        Precision {
            element: Element::Concrete(DType::F32),
            floor: None,
            unit: None,
        },
        vec![
            Axis {
                dim: Dim::Literal(1),
                role: AxisRole::None
            };
            rank
        ],
    )
}
fn totals(m: &Meter) -> (u64, u64, u64) {
    (m.operations, m.visits, m.peak)
}
#[test]
fn one_more_than_each_limit_stops_before_expansion() {
    let mut m = Meter::default();
    m.extra(4194304).unwrap();
    assert_eq!(
        m.extra(1).map_err(Error::from),
        Err(limit().site(RuleSite::Check("rule_operations")))
    );
    assert_eq!(
        m.extra(u64::MAX).map_err(Error::from),
        Err(limit().site(RuleSite::Check("rule_operations")))
    );
    let mut m = Meter {
        visits: 2097151,
        ..Meter::default()
    };
    m.visit().unwrap();
    assert_eq!(
        m.visit().map_err(Error::from),
        Err(limit().site(RuleSite::Check("rule_visits")))
    );
    let mut m = Meter::default();
    m.hold(1048576).unwrap();
    assert_eq!(
        m.hold(1).map_err(Error::from),
        Err(limit().site(RuleSite::Check("rule_live_bytes")))
    );
    assert_eq!(
        m.hold(u64::MAX).map_err(Error::from),
        Err(limit().site(RuleSite::Check("rule_live_bytes")))
    );
    assert_eq!(m.peak, 1048576);
}

#[test]
fn initial_shapes_and_settings_last_through_invocation() {
    let inputs = vec![tensor(256); 510];
    let outputs = [tensor(1)];
    let mut state = frame(&inputs, &outputs, &[]).unwrap();
    state.invoke(&unit(1), &outputs).unwrap();
    assert_eq!(totals(&state.meter), (2, 2, 1048576));
    for setting in [
        None,
        Some(Setting::Literal(vec![])),
        Some(Setting::Common(Common::One)),
    ] {
        assert_eq!(
            frame(&inputs, &outputs, &[setting]).err().map(Error::from),
            Some(
                limit()
                    .site(RuleSite::Check("rule_live_bytes"))
                    .site(RuleSite::Member(0))
                    .site(RuleSite::Check("initial setting"))
            )
        );
    }
}

#[test]
fn equality_charges_the_outer_pairs_and_holds_all_body_results() {
    let number = |n: i64| sum(0, &[&n.to_le_bytes()]);
    let range = |n| sum(6, &[&number(n)]);
    let local = sum(1, &[&0u64.to_le_bytes()]);
    let compare = sum(20, &[&local, &local]);
    let matrix = sum(7, &[&range(128), &range(128)]);
    let looped = sum(7, &[&range(256), &compare]);
    let rows = tuple(&[
        &sum(0, &[&matrix]),
        &sum(0, &[&looped]),
        &sum(2, &[&unit(3)]),
        &sum(4, &[&unit(0), &tuple(&[])]),
    ]);
    let t = tuple(&[&0u64.to_le_bytes(), &rows]);
    Value::read("table", &t).unwrap();
    let outputs = [tensor(1)];
    let mut state = frame(&[], &outputs, &[]).unwrap();
    state.invoke(&sum(3, &[&t]), &outputs).unwrap();
    assert_eq!(totals(&state.meter), (116495, 1037, 400456));
    assert_eq!(state.meter.live, 16);
}

#[test]
fn a_symbolic_loop_visits_the_body_once() {
    use Expr::{Each, Int, Local, Mod, Range};
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let end = Mod(Box::new(Expr::Setting(0)), Box::new(Int(2)));
    let remainder = term(&end, [Number(Dim::Length(0)), int(2)]);
    let range = Range(Box::new(end));
    let values = term(&range, [remainder]);
    let e = Each(Box::new(range), Box::new(Local(0)));
    let mut state = frame(&[], &[], &settings).unwrap();
    assert_eq!(
        state.eval(&e).map_err(Error::from),
        Ok(term(&e, [values, Entry(0)]))
    );
    assert_eq!(totals(&state.meter), (6, 6, 56));
}

#[test]
fn an_undecided_choice_charges_both_arms_even_after_arithmetic_failure() {
    use Expr::{Add, Choose, Equal, Int, Range};
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let test = || Box::new(Equal(Box::new(Expr::Setting(0)), Box::new(Int(2))));
    let overflow = || Box::new(Add(Box::new(Int(i64::MAX)), Box::new(Int(1))));
    let value = || Box::new(Int(1));
    for e in [
        Choose(test(), overflow(), value()),
        Choose(test(), value(), overflow()),
    ] {
        let mut state = frame(&[], &[], &settings).unwrap();
        state.eval(&e).unwrap();
        assert_eq!((state.meter.operations, state.meter.visits), (8, 8));
    }
    let e = Choose(test(), overflow(), Box::new(Range(value())));
    let mut state = frame(&[], &[], &settings).unwrap();
    state.meter.operations = 4194304 - 9;
    assert_eq!(
        state.eval(&e).map_err(Error::from),
        Err(limit()
            .site(RuleSite::Check("rule_operations"))
            .site(RuleSite::Child(2)))
    );
}

#[test]
fn declared_and_operand_shapes_are_held_for_the_whole_call() {
    let mut state = frame(&[tensor(2), tensor(2)], &[tensor(2)], &[]).unwrap();
    state.invoke(&unit(2), &[tensor(2)]).unwrap();
    assert_eq!(totals(&state.meter), (14, 2, 72));

    let m = meaning("core.tensor/matmul@1").unwrap().bytes();
    let mut state = frame(&vec![tensor(2); 3], &[tensor(2)], &[]).unwrap();
    state.invoke(field(m, 6), &[tensor(2)]).unwrap();
    state.reduction(field(m, 10)).unwrap();
    assert_eq!(totals(&state.meter), (8, 6, 144));
    assert_eq!(state.meter.live, 96);
}

#[test]
fn split_releases_arguments_after_each_invocation_and_locals_at_table_end() {
    let m = meaning("core.key/rng_split@1").unwrap().bytes();
    let key = Type::Key("threefry2x32".into(), 1);
    let outputs = [key.clone(), key.clone()];
    let settings = [Some(Setting::Number(
        DType::U64,
        2u64.to_le_bytes().to_vec(),
    ))];
    let mut state = frame(&[key], &outputs, &settings).unwrap();
    let sig = decode::signature(field(m, 4));
    let [ResultRule::Repeat(_, repeat)] = sig.results.as_slice() else {
        unreachable!()
    };
    state.repeat(repeat, outputs.len()).unwrap();
    assert_eq!(state.meter.live, 32);
    state.invoke(field(m, 6), &outputs).unwrap();
    assert_eq!(totals(&state.meter), (40, 30, 128));
    assert_eq!(state.meter.live, 32);
    assert_eq!(state.operands.len(), 1);
    assert!(state.locals.is_empty());
}

#[test]
fn extra_work_depends_on_the_operation_and_reached_values() {
    use Expr::{Equal, Find, Int, Permutation, Product, Range, Stride};
    let n = |i| Box::new(Int(i));
    let list = || Box::new(Range(n(4)));
    for (expr, extra) in [
        (Find(list(), n(1)), 4 + 2),
        (Stride(list(), n(1)), 4 + 4 + 2),
        (Product(list()), 4 + 4),
        (Permutation(list()), 4 + 4),
        (Equal(list(), list()), 4 + 4 + 4),
        (Equal(list(), Box::new(Range(n(3)))), 4 + 3),
    ] {
        let mut state = frame(&[], &[], &[]).unwrap();
        state.eval(&expr).unwrap();
        assert_eq!(state.meter.operations - state.meter.visits, extra);
    }
}

#[test]
fn generated_lists_stop_only_on_reached_paths() {
    use Expr::{Add, Choose, Count, Equal, Int, Range};
    let n = |i| Box::new(Int(i));
    let k = || Box::new(Expr::Setting(0));
    let bad = || Box::new(Count(Box::new(Range(n(257)))));
    let good = || Box::new(Count(Box::new(Range(n(256)))));
    let pick = |x| Choose(Box::new(Equal(k(), n(x))), bad(), good());
    for value in [1, 2] {
        let settings = [Some(Setting::Number(DType::U8, vec![value]))];
        assert_eq!(arity(&pick(3), &settings), Ok(256));
        assert_eq!(
            arity(&pick(2), &settings),
            if value == 1 {
                Ok(256)
            } else {
                Err(limit()
                    .site(RuleSite::Range)
                    .site(RuleSite::Child(0))
                    .site(RuleSite::Child(1)))
            }
        );
        let checked = Count(Box::new(Range(Box::new(Add(n(254), k())))));
        assert_eq!(arity(&checked, &settings), Ok(254 + usize::from(value)));
    }
    let open = [Some(Setting::Length(Dim::Length(0)))];
    let mut state = frame(&[], &[], &open).unwrap();
    assert_eq!(
        state.eval(&pick(3)).map_err(Error::from),
        Err(limit()
            .site(RuleSite::Range)
            .site(RuleSite::Child(0))
            .site(RuleSite::Child(1)))
    );
    assert_eq!(
        arity(&bad(), &[]),
        Err(limit().site(RuleSite::Range).site(RuleSite::Child(0)))
    );
}

#[test]
fn only_reached_lists_must_fit_over_the_declared_setting_domain() {
    use Expr::{Add, Count, Equal, Int, Less, Or, Range};
    let n = |x| Box::new(Int(x));
    let setting = || Box::new(Expr::Setting(0));
    let size = |end| Box::new(Count(Box::new(Range(end))));
    let condition = Or(
        Box::new(Less(n(0), Box::new(Add(setting(), n(0))))),
        Box::new(Equal(size(n(257)), n(0))),
    );
    let count = size(Box::new(Add(n(255), setting())));
    for k in 1..=2 {
        let values = [Some(Setting::Number(DType::U8, vec![k]))];
        let mut state = frame(&[], &[], &values).unwrap();
        assert_eq!(state.eval(&condition).map_err(Error::from), Ok(Bool(true)));
        assert_eq!(
            arity(&count, &values),
            if k == 1 {
                Ok(256)
            } else {
                Err(limit().site(RuleSite::Range).site(RuleSite::Child(0)))
            }
        );
    }
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let mut state = frame(&[], &[], &values).unwrap();
    assert_eq!(
        state.eval(&condition).map_err(Error::from),
        Err(limit()
            .site(RuleSite::Range)
            .site(RuleSite::Child(0))
            .site(RuleSite::Child(0))
            .site(RuleSite::Child(1)))
    );
}

#[test]
fn view_parts() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let mut state = frame(&[tensor(1)], &[tensor(1)], &settings).unwrap();
    let guard = "less(setting(0),int(0))";
    let digit = "digit(int(1),int(1))";
    let group = "list(digit,[digit(int(1),int(1))])";
    let results = [
        format!("choose({guard},{group},{group})"),
        format!("list(digit,[choose({guard},{digit},{digit})])"),
        format!("list(digit,[digit(int(1),choose({guard},mod(int(1),int(0)),int(1)))])"),
    ]
    .map(|g| {
        let emit =
            registry::test_instruction("emit", &format!("none [view(0,list(list(digit),[{g}]))]"));
        state.run(&tuple(&[&emit]), &[tensor(1)], None)
    });
    assert!(results.iter().all(Checked::is_ok), "{results:?}");
}

#[test]
fn step11_no_value() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let results = [
        "choose(choose(less(setting(0),int(0)),equal(mod(int(1),int(0)),int(0)),equal(int(1),int(0))),count(range(int(257))),int(1))",
        "each(choose(less(setting(0),int(0)),range(int(-1)),list(int,[])),range(int(257)))",
        "keep(choose(less(setting(0),int(0)),range(int(-1)),list(int,[])),equal(count(range(int(257))),int(1)))",
    ].map(|e| {
        let mut state = frame(&[], &[], &settings).unwrap();
        state.eval(&decode::expr(&registry::test_expression(e)))
    });
    assert!(
        results.iter().all(|x| matches!(x, Ok(NoValue))),
        "{results:?}"
    );
}

#[test]
fn only_open_inputs_trigger_symbolic_loops() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    for expr in [
        "choose(choose(less(setting(0),int(0)),equal(mul(int(4611686018427387904),int(4)),int(0)),equal(int(1),int(0))),count(range(int(257))),int(1))",
        "each(choose(less(setting(0),int(0)),range(mul(int(4611686018427387904),int(4))),list(int,[])),range(int(257)))",
        "keep(choose(less(setting(0),int(0)),range(mul(int(4611686018427387904),int(4))),list(int,[])),equal(count(range(int(257))),int(1)))",
    ] {
        let mut state = frame(&[], &[], &settings).unwrap();
        let answer = state.eval(&decode::expr(&registry::test_expression(expr)));
        assert_eq!(answer, Ok(NoValue), "{expr}");
    }
}

#[test]
fn place_at_which_group() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let group = "list(digit,[digit(int(1),int(1))])";
    let term = format!("choose(less(setting(0),int(0)),{group},{group})");
    let results = [format!("{term},{group}"), format!("{group},{term}")].map(|g| {
        let mut state = frame(&[tensor(1)], &[tensor(1)], &settings).unwrap();
        let emit =
            registry::test_instruction("emit", &format!("none [view(0,list(list(digit),[{g}]))]"));
        state.run(&tuple(&[&emit]), &[tensor(1)], None)
    });
    assert!(results.iter().all(Checked::is_ok), "{results:?}");
}

#[test]
fn place_at_which_digit() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let digit = "digit(int(1),int(1))";
    let term = format!("choose(less(setting(0),int(0)),{digit},{digit})");
    let results = [format!("{term},{digit}"), format!("{digit},{term}")].map(|g| {
        let mut state = frame(&[tensor(1)], &[tensor(1)], &settings).unwrap();
        let emit = registry::test_instruction(
            "emit",
            &format!("none [view(0,list(list(digit),[list(digit,[{g}])]))]"),
        );
        state.run(&tuple(&[&emit]), &[tensor(1)], None)
    });
    assert!(results.iter().all(Checked::is_ok), "{results:?}");
}

#[test]
fn live_after_list_choice() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let mut state = frame(&[], &[], &settings).unwrap();
    let before = state.meter.live;
    let e = "choose(equal(int(1),int(1)),list(int,[choose(less(setting(0),int(0)),mul(int(4611686018427387904),int(4)),int(1)),int(2)]),list(int,[]))";
    let v = state
        .eval(&decode::expr(&registry::test_expression(e)))
        .unwrap();
    assert_eq!(
        state.meter.live - before,
        v.bytes(&state.meter.cursor).unwrap(),
        "{v:?}"
    );
}
#[test]
fn step11_product_after_each() {
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let mut state = frame(&[], &[], &settings).unwrap();
    let e = "product(each(list(int,[choose(less(setting(0),int(0)),mul(int(4611686018427387904),int(4)),int(1)),int(4611686018427387904),int(4)]),local(0)))";
    let answer = state.eval(&decode::expr(&registry::test_expression(e)));
    assert!(
        matches!(&answer,Err(e) if e.name=="ProductTooLarge"),
        "{answer:?}"
    );
}
#[test]
fn depth_in_compare() {
    let d = (1..crate::MAX_TYPE_DEPTH).fold(Dim::Length(0), |v, _| {
        Dim::Add(Box::new(v), Box::new(Dim::Literal(0)))
    });
    let scope = Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![],
    };
    scope.check_axes(std::slice::from_ref(&d), &[]).unwrap();
    let settings = [Some(Setting::Length(d))];
    let e = "choose(equal(add(setting(0),int(0)),int(0)),int(1),int(2))";
    let expr = decode::expr(&registry::test_expression(e));
    let answer = arity_at(&expr, &settings, Some((RuleSite::Repeat, 1))).unwrap_err();
    assert!(
        answer.place.contains(&RuleSite::Repeat) && answer.place.contains(&RuleSite::Child(0)),
        "{answer:?}"
    );
}
