use super::*;
#[test]
fn entry_name_counts_only_open_loops() {
    let x = choose(Expr::Less(boxed(Slot(0)), n(1)), Int(1), Int(2));
    let range = || boxed(Expr::Range(boxed(x.clone())));
    let term = |item| {
        Expr::Each(
            range(),
            boxed(Expr::Each(
                boxed(int_list(vec![item])),
                boxed(Expr::Each(range(), boxed(Local(2)))),
            )),
        )
    };
    let e = choose(eq(term(Local(0)), term(Int(0))), Int(1), Int(2));
    for v in [Dim::Literal(0), Dim::Literal(1), Dim::Length(0)] {
        assert_eq!(
            table::arity(&e, &[Some(Setting::Length(v.clone()))]),
            Ok(1),
            "{v:?}"
        );
    }
}
#[test]
fn negative_axis_is_at_gives() {
    use claims::field_changed as change;
    use claims::registration::{exchange_for, refusal, view};
    let base = view(2, 1);
    let t = arg(field(&base, 6), 0);
    let bad = registry::test_expression("list(int,[int(-1)])");
    let gives = boundary::sum(2, &[&bad]);
    let inst = change(field(t, 1), 0, &gives);
    let m = change(&base, 6, &boundary::sum(3, &[&change(t, 1, &inst)]));
    let (bytes, _) = exchange_for(&m, false, false);
    let (e, _) = refusal(&m, false, false);
    assert_eq!(e.name, "NegativeGivenAxis");
    let pos = bytes
        .windows(m.len())
        .position(|b| b == m.as_slice())
        .unwrap();
    let target = bytes
        .windows(gives.len())
        .position(|b| b == gives.as_slice())
        .unwrap();
    assert!(
        e.offset >= target && e.offset < target + gives.len(),
        "{e:?} m={pos} gives={target}"
    );
}
#[test]
fn undecided_product_has_no_value() {
    let e = choose(
        Expr::Less(boxed(Slot(0)), n(1)),
        Int(1),
        Expr::Mul(n(1 << 62), n(4)),
    );
    assert_eq!(
        table::arity(&e, &[Some(Setting::Length(Dim::Literal(0)))]),
        Ok(1)
    );
    assert_eq!(
        table::arity(&e, &[Some(Setting::Length(Dim::Length(0)))]),
        Err(error("PortMismatch", "count").site(RuleSite::Check("no value")))
    );
}

#[test]
fn normalize_zero_before_combining_symbolic_factors() {
    let zero = Dim::Scale(0, Box::new(Dim::Length(0)));
    let scope = Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![],
    };
    scope.check_axes(std::slice::from_ref(&zero), &[]).unwrap();
    let values = [
        Some(Setting::Length(Dim::Length(0))),
        Some(Setting::Length(zero)),
    ];
    let open = choose(Expr::Less(boxed(Slot(0)), n(1)), Int(1), Int(2));
    for z in [Int(0), Slot(1)] {
        let x = Expr::Mul(boxed(open.clone()), boxed(z));
        let e = choose(eq(x, Int(0)), Int(1), Int(2));
        assert_eq!(table::arity(&e, &values), Ok(1));
    }
}

#[test]
fn read_reports_first_failing_member() {
    let mut sig = empty();
    sig.settings.push(SettingType::Numbers(DType::U64));
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let t = arg(field(base, 6), 0);
    let binding = boundary::sum(0, &[&registry::test_expression("setting(0)")]);
    let inst = tuple(&[&binding]);
    let m = claims::field_changed(
        base,
        6,
        &boundary::sum(3, &[&claims::field_changed(t, 1, &inst)]),
    );
    let mut p = plan(&sig);
    p.meaning = Some(&m);
    p.instructions.push(Instruction::Let(Slot(0)));
    let k = domain::SETTINGS;
    let failure = |x| {
        let b = Bounds::from([
            (k, Span::point(2)),
            (k + 1, Span::point(x)),
            (k + 2, Span::point(MAX + 1)),
        ]);
        let mut meter = Meter { used: 0, cap: 64 };
        let mut r = Run::new(&mut meter, &b, true);
        let Err(Stop::Check(_, e)) = r.rule(&p) else {
            panic!()
        };
        assert_eq!(e.name, "RuleItemOverflow");
        e
    };
    for (x, member) in [(MAX + 1, 0), (0, 1)] {
        let err = failure(x);
        assert_eq!(
            err.place,
            [
                RuleSite::Check("RuleItemOverflow"),
                RuleSite::Member(member),
                RuleSite::Instruction(0)
            ]
        );
        let binding = field(field(arg(field(&m, 6), 0), 1), 0);
        assert_eq!(
            err.offset,
            arg(binding, 0).as_ptr() as usize - m.as_ptr() as usize
        );
    }
}

#[test]
fn first_count_site_is_observable() {
    use boundary::{option, sum};
    use claims::field_changed as change;
    let open = registry::test_expression("choose(less(setting(0),int(1)),int(1),int(2))");
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let emit = sum(4, &[&option(Some(&open)), &tuple(&[])]);
    let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&emit])]);
    let m = change(base, 6, &sum(3, &[&t]));
    let settings = [Some(Setting::Length(Dim::Length(0)))];
    let failure = |repeat| {
        let mut sig = empty();
        sig.settings.push(SettingType::Length(0));
        sig.lengths.push(vec![Source::Setting(0)]);
        sig.results.push(if repeat {
            ResultRule::Repeat(port(&[]), decode::expr(&open))
        } else {
            ResultRule::One(port(&[]))
        });
        let row = operation::Row {
            m: &m,
            sig: &sig,
            settings: &settings,
            body: None,
            children: vec![],
        };
        let e = row.counts(0, 1).unwrap_err();
        assert_eq!((e.name, e.reason), ("PortMismatch", "open count"));
        e
    };
    assert_eq!(
        failure(true).place,
        [RuleSite::Check("open count"), RuleSite::Repeat]
    );
    assert_eq!(
        failure(false).place,
        [RuleSite::Check("open count"), RuleSite::EmitCount]
    );
}

fn zero_plus(x: i64) -> Option<Setting> {
    Some(Setting::Length(Dim::Add(
        Box::new(Dim::Scale(0, Box::new(Dim::Length(0)))),
        Box::new(Dim::Literal(x)),
    )))
}
#[test]
fn unit_drops_out_of_an_open_product() {
    let open = choose(Expr::Less(boxed(Slot(0)), n(1)), Int(1), Int(2));
    let x = Expr::Product(boxed(int_list(vec![Slot(1), open.clone()])));
    let values = [Some(Setting::Length(Dim::Length(0))), zero_plus(1)];
    assert_eq!(
        table::arity(&choose(eq(x, open), Int(1), Int(2)), &values),
        Ok(1)
    );
}
#[test]
fn count_folds_a_closed_sum() {
    assert_eq!(table::arity(&Slot(0), &[zero_plus(2)]), Ok(2));
}
fn too_large() -> Expr {
    Expr::Mul(n(1 << 62), n(4))
}
fn uncertain() -> Expr {
    Expr::Less(boxed(Slot(0)), n(1))
}
fn no_value_count(e: Expr) {
    assert_eq!(
        table::arity(&e, &[Some(Setting::Length(Dim::Length(0)))]),
        Err(error("PortMismatch", "count").site(RuleSite::Check("no value")))
    );
}
#[test]
fn a_conditional_product_has_no_identity() {
    let x = choose(uncertain(), too_large(), Int(1));
    no_value_count(choose(eq(x.clone(), x), Int(1), Int(2)));
}
#[test]
fn a_short_circuit_operand_can_be_conditional() {
    for and in [false, true] {
        let a = boxed(uncertain());
        let b = boxed(eq(too_large(), Int(2)));
        let c = if and { Expr::And(a, b) } else { Expr::Or(a, b) };
        no_value_count(choose(c, Int(1), Int(2)));
    }
}
#[test]
fn conditional_loop_product_does_not_escape_the_body() {
    let end = choose(uncertain(), Int(0), Int(1));
    no_value_count(Expr::Count(boxed(Expr::Each(
        boxed(Expr::Range(boxed(end))),
        boxed(too_large()),
    ))));
}
#[test]
fn selected_products_and_generated_list_limits_still_refuse() {
    let a = |e| table::arity(&e, &[Some(Setting::Length(Dim::Length(0)))]);
    assert_eq!(
        a(choose(uncertain(), excess(), Int(1))),
        Err(limit()
            .site(RuleSite::Range)
            .site(RuleSite::Child(0))
            .site(RuleSite::Child(1)))
    );
    assert_eq!(
        a(choose(yes(), too_large(), Int(1))).unwrap_err().name,
        "ProductTooLarge"
    );
    let e = Expr::Product(boxed(int_list(vec![Slot(0), Int(1 << 62), Int(4)])));
    let z = Some(Setting::Length(Dim::Scale(0, Box::new(Dim::Length(0)))));
    assert_eq!(table::arity(&e, &[z]).unwrap_err().name, "ProductTooLarge");
}
#[test]
fn gives_reports_the_first_negative_axis() {
    let sig = empty();
    let failure = |n| {
        let mut p = plan(&sig);
        p.instructions
            .push(Instruction::Gives(int_list(vec![Int(n), Int(-1)])));
        prove(&p).unwrap_err()
    };
    assert_eq!(
        failure(-1).place,
        [
            RuleSite::Check("NegativeGivenAxis"),
            RuleSite::Member(0),
            RuleSite::Instruction(0)
        ]
    );
    assert_eq!(
        failure(0).place,
        [
            RuleSite::Check("NegativeGivenAxis"),
            RuleSite::Member(1),
            RuleSite::Instruction(0)
        ]
    );
}
#[test]
fn the_same_view_can_fail_in_different_rounds() {
    let mut sig = empty();
    sig.operands.push(operand(&[Dim::Literal(2)]));
    let failure = |n| {
        let mut p = plan(&sig);
        p.emit = Some(Int(2));
        p.data = 2;
        p.instructions.push(view(vec![(
            Int(2),
            choose(eq(Local(0), Int(n)), Int(2), Int(1)),
        )]));
        prove(&p).unwrap_err()
    };
    for i in 0..2 {
        let err = failure(i);
        assert_eq!(
            err.place,
            [
                RuleSite::Check("view bound"),
                RuleSite::View(0),
                RuleSite::Round(i as usize),
                RuleSite::Instruction(0)
            ]
        );
    }
}
#[test]
fn the_same_operation_can_fail_in_different_iterations() {
    let sig = empty();
    for keep in [false, true] {
        let failure = |n| {
            let mut p = plan(&sig);
            let source = boxed(int_list(vec![Int(n), Int(0)]));
            let body = Expr::Mod(boxed(Int(1)), boxed(Local(0)));
            p.instructions.push(Instruction::Let(if keep {
                Expr::Keep(source, boxed(eq(body, Int(0))))
            } else {
                Expr::Each(source, boxed(body))
            }));
            prove(&p).unwrap_err()
        };
        for i in 0..2 {
            let err = failure(i);
            let mut expected = vec![RuleSite::Check("RuleDivisorInvalid")];
            if keep {
                expected.push(RuleSite::Child(0));
            }
            expected.extend([
                RuleSite::Child(1),
                RuleSite::Iteration(i as usize),
                RuleSite::Instruction(0),
            ]);
            assert_eq!(err.place, expected);
        }
    }
}
#[test]
fn the_compared_products_have_distinct_places() {
    use boundary::sum;
    let base = meaning("core.weights/bits@1").unwrap().bytes();
    let sig = decode::signature(field(base, 4));
    let failure = |n| {
        let e = registry::test_expression(&format!(
            "less(mul(int({n}),int(4)),mul(int(4611686018427387904),int(4)))"
        ));
        let pred = sum(1, &[&e, &boundary::unit(0)]);
        let emit = sum(4, &[&boundary::unit(0), &tuple(&[])]);
        let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&pred, &emit])]);
        let m = claims::field_changed(base, 6, &sum(3, &[&t]));
        let row = operation::Row {
            m: &m,
            sig: &sig,
            settings: &[],
            body: None,
            children: vec![],
        };
        let e = table::expand(&row, &[], &[], &mut Checks::default()).unwrap_err();
        assert_eq!(e.name, "ProductTooLarge");
        e
    };
    for (x, side) in [(1i64 << 62, 0), (1, 1)] {
        assert_eq!(
            failure(x).place,
            [
                RuleSite::Check("mul"),
                RuleSite::Child(side),
                RuleSite::Instruction(0)
            ]
        );
    }
}
