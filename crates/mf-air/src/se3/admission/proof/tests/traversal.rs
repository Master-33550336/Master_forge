use super::*;
#[test]
fn undefined_arm_cannot_supply_a_product_identity() {
    let x = choose(
        Expr::Less(boxed(Slot(0)), n(1)),
        Expr::Mul(n(1 << 62), n(4)),
        Int(1),
    );
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let count = |v: Expr| table::arity(&choose(eq(v.clone(), v), Int(1), Int(2)), &values);
    assert_eq!(
        count(x.clone()),
        Err(error("PortMismatch", "count").site(RuleSite::Check("no value")))
    );
    let y = Expr::Mul(n(0), boxed(x));
    assert_eq!(
        count(y),
        Err(error("PortMismatch", "count").site(RuleSite::Check("no value")))
    );
}

#[test]
fn checked_count_agreement_places() {
    use claims::{field_changed as change, registration::view};
    let base = view(2, 1);
    let t = arg(field(&base, 6), 0);
    let failure = |rounds| {
        let count = registry::test_expression(&format!("int({rounds})"));
        let emit = boundary::sum(
            4,
            &[
                &boundary::option(Some(&count)),
                arg(field(field(t, 1), 1), 1),
            ],
        );
        let inst = change(field(t, 1), 1, &emit);
        let m = change(&base, 6, &boundary::sum(3, &[&change(t, 1, &inst)]));
        let mut reader = ProofReader::default();
        let e = claims::checked_definition(&m, Some(2), &mut reader).unwrap_err();
        assert_eq!((e.name, e.reason), ("PortMismatch", "count"));
        e
    };
    assert_ne!(failure(2), failure(1));
}
#[test]
fn checked_view_products_distinguish_rounds() {
    use claims::field_changed as change;
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let sig = field(base, 4);
    let one = arg(field(field(sig, 2), 0), 0);
    let count = registry::test_expression("int(2)");
    let repeat = boundary::sum(2, &[one, &count]);
    let base = change(base, 4, &change(sig, 2, &tuple(&[&repeat])));
    let failure = |n| {
        let emit = registry::test_instruction(
            "emit",
            &format!(
                "some(int(2)) [view(0, list(list(digit), [list(digit, [digit(int(0), int(1)), digit(choose(equal(local(0), int({n})), int(4611686018427387904), int(1)), int(1)), digit(int(4), int(1))])]))]"
            ),
        );
        let gives = boundary::sum(2, &[&boundary::unit(3)]);
        let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&gives, &emit])]);
        let m = change(&base, 6, &boundary::sum(3, &[&t]));
        let sig = decode::signature(field(&m, 4));
        rules::check(&m, &sig).unwrap();
        let row = operation::Row {
            m: &m,
            sig: &sig,
            settings: &[],
            body: None,
            children: vec![],
        };
        row.counts(1, 2).unwrap();
        let ty = tensor(&[Dim::Literal(0)]);
        let inputs = [ty.clone()];
        let outputs = [ty.clone(), ty];
        let mut checks = sig.bind(&inputs, &outputs, &[], &Scope::default()).unwrap();
        let err = table::expand(&row, &inputs, &outputs, &mut checks).unwrap_err();
        assert_eq!((err.name, err.reason), ("ProductTooLarge", "i64"));
        err
    };
    assert_ne!(failure(0), failure(1));
}

fn undefined() -> Expr {
    choose(
        Expr::Less(boxed(Slot(0)), n(1)),
        Expr::Mod(n(1), n(0)),
        Int(1),
    )
}
#[test]
fn no_value_survives_every_closed_projection() {
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let list = || boxed(int_list(vec![Int(0), undefined()]));
    let unknown = || boxed(eq(undefined(), Int(1)));
    let mut failures = vec![];
    for e in [
        Expr::Mul(boxed(undefined()), n(0)),
        Expr::Product(list()),
        Expr::At(list(), n(0)),
        Expr::Count(list()),
        Expr::Find(list(), n(0)),
        eq(*list(), int_list(vec![])),
        eq(*list(), int_list(vec![Int(1), Int(1)])),
        Expr::Or(unknown(), boxed(yes())),
        Expr::And(unknown(), boxed(eq(Int(0), Int(1)))),
        Expr::Each(list(), n(1)),
        Expr::Keep(list(), boxed(eq(Int(0), Int(1)))),
        Expr::Stride(list(), n(1)),
    ] {
        let v = choose(eq(e.clone(), e.clone()), Int(1), Int(2));
        if table::arity(&v, &values)
            != Err(error("PortMismatch", "count").site(RuleSite::Check("no value")))
        {
            failures.push(e);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    let product = Expr::Product(boxed(int_list(vec![undefined(), Int(1 << 62), Int(4)])));
    assert_eq!(
        table::arity(&product, &values).unwrap_err().name,
        "ProductTooLarge"
    );
}

fn check_product(err: Error) {
    assert_eq!((err.name, err.reason), ("ProductTooLarge", "i64"));
    assert!(!err.place.is_empty());
}
#[test]
fn group_product_is_checked_even_for_an_empty_view() {
    check_product(
        table::test_view(vec![vec![(0, 0), (1 << 62, 0), (4, 0)]], &[Dim::Literal(0)]).unwrap_err(),
    );
}
#[test]
fn shape_product_is_checked_after_the_groups() {
    check_product(
        table::test_view(
            vec![vec![(0, 0)], vec![(1 << 62, 0)], vec![(4, 0)]],
            &[Dim::Literal(0)],
        )
        .unwrap_err(),
    );
}
#[test]
fn empty_source_product_is_checked_before_emptiness() {
    check_product(
        table::test_view(
            vec![vec![(0, 0)]],
            &[Dim::Literal(0), Dim::Literal(1 << 62), Dim::Literal(4)],
        )
        .unwrap_err(),
    );
}

fn at_depth_limit() -> Dim {
    let d = (1..crate::MAX_TYPE_DEPTH).fold(Dim::Length(0), |v, _| {
        Dim::Add(Box::new(v), Box::new(Dim::Literal(0)))
    });
    Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![],
    }
    .check_axes(std::slice::from_ref(&d), &[])
    .unwrap();
    d
}

fn too_deep() -> Expr {
    Expr::Add(boxed(Slot(0)), n(0))
}

fn depth_failure(expr: Expr) -> Error {
    let settings = [Some(Setting::Length(at_depth_limit()))];
    let err = table::arity_at(&expr, &settings, Some((RuleSite::Repeat, 1))).unwrap_err();
    assert_eq!((err.name, err.reason), ("LimitExceeded", "count or length"));
    err.into()
}

fn equal_operands() -> [Error; 2] {
    [eq(too_deep(), Int(0)), eq(Int(0), too_deep())]
        .map(|test| depth_failure(choose(test, Int(1), Int(2))))
}

fn mul_operands() -> [Error; 2] {
    [
        Expr::Mul(boxed(too_deep()), n(0)),
        Expr::Mul(n(0), boxed(too_deep())),
    ]
    .map(depth_failure)
}

#[test]
fn equal_keeps_the_failing_operand() {
    let [left, right] = equal_operands();
    assert_ne!(left.place, right.place);
}

#[test]
fn mul_keeps_the_failing_operand_even_beside_zero() {
    let [left, right] = mul_operands();
    assert_ne!(left.place, right.place);
}

// Move the same depth error between members, arguments, symbolic choice
// arms and normalized factors. The enclosing expression stays fixed.
fn depth_sites() -> Vec<Error> {
    let mut sites = vec![];
    for i in 0..2 {
        let mut args = [Int(0), Int(0)];
        args[i] = too_deep();
        let pair = || int_list(args.to_vec());
        let [x, y] = args.clone();
        for test in [
            eq(pair(), int_list(vec![Int(0), Int(0)])),
            Expr::Permutation(boxed(pair())),
            eq(Expr::Find(boxed(pair()), n(1)), Int(0)),
        ] {
            sites.push(depth_failure(choose(test, Int(1), Int(2))));
        }
        sites.push(depth_failure(Expr::Add(boxed(x.clone()), boxed(y.clone()))));
        sites.push(depth_failure(Expr::Count(boxed(List(
            ExprType::Digit,
            vec![Expr::Digit(boxed(x.clone()), boxed(y.clone()))],
        )))));
        sites.push(depth_failure(Expr::Product(boxed(pair()))));
        let pred = || Expr::Less(boxed(Slot(0)), n(0));
        let mut factors = [
            choose(pred(), Int(0), Int(0)),
            choose(pred(), Int(0), Int(0)),
        ];
        factors[i] = choose(pred(), too_deep(), Int(0));
        let [a, b] = factors;
        for term in [choose(pred(), x, y), Expr::Mul(boxed(a), boxed(b))] {
            sites.push(depth_failure(choose(
                eq(term.clone(), term),
                Int(1),
                Int(2),
            )));
        }
    }
    for i in 0..3 {
        let mut args = [n(0), n(0), n(0)];
        args[i] = boxed(too_deep());
        let [a, b, c] = args;
        sites.push(depth_failure(Expr::Bits(a, b, c)));
    }
    sites.extend(equal_operands());
    sites.extend(mul_operands());
    sites
}

// Check the actual locations independently of error names and offsets.
#[test]
fn every_rule_and_table_refusal_has_its_own_place() {
    use crate::v3_types::Setting;
    use Expr::*;
    let mut sites = vec![];
    let sig = empty();
    let bits = |x, i, k| Bits(n(x), n(i), n(k));
    for e in [
        Range(n(-1)),
        Range(n(257)),
        int_list(vec![Int(0); 257]),
        At(boxed(int_list(vec![])), n(0)),
        Stride(boxed(int_list(vec![])), n(0)),
        Find(boxed(int_list(vec![])), n(0)),
        Add(n(i64::MAX), n(1)),
        Sub(n(i64::MIN), n(1)),
        Mod(n(1), n(0)),
        Power(n(1), n(-1)),
        Power(n(2), n(63)),
        bits(-1, 0, 0),
        bits(0, -1, 0),
        bits(0, 0, -1),
        bits(0, 64, 0),
        bits(0, 63, 2),
        Digit(n(-1), n(0)),
        Digit(n(0), n(-1)),
    ] {
        sites.push(table::test_expression(&e).unwrap_err());
        let mut p = plan(&sig);
        p.instructions.push(Instruction::Let(e));
        sites.push(prove(&p).unwrap_err());
    }
    for e in [
        Mul(n(1 << 62), n(4)),
        Product(boxed(int_list(vec![Int(1 << 62), Int(4)]))),
        Stride(boxed(int_list(vec![Int(0), Int(1 << 62), Int(4)])), n(0)),
    ] {
        sites.push(table::test_expression(&e).unwrap_err());
    }
    sites.extend(table::test_limits());
    for wide in [false, true] {
        let mut meter = Meter { used: 0, cap: 30 };
        let bounds = Bounds::new();
        let mut r = Run::new(&mut meter, &bounds, true);
        let x = r.int(MAX + 1);
        let slot = if wide {
            r.wide.insert(0);
            r.list(vec![x], NONE)
        } else {
            x
        };
        r.settings.push(slot);
        let mut p = plan(&sig);
        p.instructions.push(Instruction::Let(Slot(0)));
        let Err(Stop::Check(_, e)) = r.rule(&p) else {
            panic!()
        };
        sites.push(e.into());
    }
    let mut p = plan(&sig);
    p.instructions
        .push(Instruction::Gives(int_list(vec![Int(-1)])));
    sites.push(prove(&p).unwrap_err());
    p.instructions.clear();
    p.reduction = Some(Int(-1));
    sites.push(prove(&p).unwrap_err());
    let zero = Int(0);
    let mut p = plan(&sig);
    p.repeat = Some(&zero);
    sites.push(prove(&p).unwrap_err());
    p.repeat = None;
    p.emit = Some(Int(0));
    sites.push(prove(&p).unwrap_err());
    p.emit = Some(Int(2));
    sites.push(prove(&p).unwrap_err());
    p.emit = Some(Int(1));
    p.body = Some(2);
    sites.push(prove(&p).unwrap_err());
    p.emit = None;
    sites.push(prove(&p).unwrap_err());
    let mut sig = empty();
    sig.operands.push(operand(&[Dim::Literal(1)]));
    let mut p = plan(&sig);
    p.instructions.push(view(vec![(Int(2), Int(1))]));
    sites.push(prove(&p).unwrap_err());
    for i in 0..2 {
        let bad = Argument::Scalar(DType::I32, Mod(n(1), n(0)));
        let mut args = vec![Argument::Scalar(DType::I32, Int(0))];
        args.insert(i, bad);
        p.instructions = vec![Instruction::Emit(args)];
        sites.push(prove(&p).unwrap_err());
    }
    let source = &[Dim::Literal(1)];
    for gs in [
        vec![vec![(1 << 62, 0), (4, 0)]],
        vec![vec![(1 << 62, 0)], vec![(4, 0)]],
        vec![vec![(2, 1)]],
    ] {
        sites.push(table::test_view(gs, source).unwrap_err());
    }
    sites.push(
        table::test_view(
            vec![vec![(1, 0)]],
            &[Dim::Literal(1 << 62), Dim::Literal(4)],
        )
        .unwrap_err(),
    );
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let sig = empty();
    let row = operation::Row {
        m: base,
        sig: &sig,
        settings: &[],
        children: vec![],
        body: None,
    };
    let failure = |inst: Vec<u8>| {
        let emit = boundary::sum(4, &[&boundary::unit(0), &tuple(&[])]);
        let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&inst, &emit])]);
        let m = claims::field_changed(base, 6, &boundary::sum(3, &[&t]));
        let test = operation::Row {
            m: &m,
            sig: &sig,
            settings: &[],
            children: vec![],
            body: None,
        };
        table::expand(&test, &[], &[tensor(&[])], &mut Checks::default()).unwrap_err()
    };
    for name in [
        "ShapeMismatch",
        "AxisMissing",
        "ElementCount",
        "NotPermutation",
        "SettingInvalid",
    ] {
        let e = failure(registry::test_instruction(
            "need",
            &format!("equal(int(0),int(1)) else {name}"),
        ));
        assert_eq!(e.name, name);
        sites.push(e);
    }
    sites.push(failure(registry::test_instruction(
        "gives",
        "list(int,[int(1)])",
    )));
    let mut impossible = empty();
    impossible
        .settings
        .push(SettingType::Number(DType::F16, Some(65505), Some(65505)));
    sites.push(prove(&plan(&impossible)).unwrap_err());
    let elementwise = claims::field_changed(base, 6, &boundary::unit(2));
    let element_row = operation::Row {
        m: &elementwise,
        sig: &sig,
        settings: &[],
        children: vec![],
        body: None,
    };
    sites.push(
        table::expand(
            &element_row,
            &[tensor(&[])],
            &[tensor(&[Dim::Literal(1)])],
            &mut Checks::default(),
        )
        .unwrap_err(),
    );
    for slot in [
        Setting::Number(DType::U64, u64::MAX.to_le_bytes().to_vec()),
        Setting::Numbers(DType::U64, vec![u64::MAX.to_le_bytes().to_vec()]),
    ] {
        sites.push(
            table::arity_at(&Slot(0), &[Some(slot)], Some((RuleSite::Repeat, 1)))
                .unwrap_err()
                .into(),
        );
    }
    for e in [Int(0), Int(2), Slot(0)] {
        let mut sig = empty();
        sig.results.push(ResultRule::Repeat(port(&[]), e));
        let row = operation::Row {
            m: base,
            sig: &sig,
            settings: &[Some(Setting::Length(Dim::Length(0)))],
            children: vec![],
            body: None,
        };
        sites.push(row.counts(0, 1).unwrap_err());
    }
    sites.push(operation::child_count(&sig, 1).unwrap_err().into());
    sites.push(row.counts(1, 0).unwrap_err());
    sites.push(row.counts(0, 1).unwrap_err());
    for (source, expected) in [("int(2)", "declared count"), ("setting(0)", "multiplicity")] {
        let emit = registry::test_instruction("emit", &format!("some({source}) []"));
        let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&emit])]);
        let m = claims::field_changed(base, 6, &boundary::sum(3, &[&t]));
        let row = operation::Row {
            m: &m,
            sig: &sig,
            settings: &[Some(Setting::Length(Dim::Length(0)))],
            children: vec![],
            body: None,
        };
        let err = table::expand(&row, &[], &[tensor(&[])], &mut Checks::default()).unwrap_err();
        assert_eq!(err.place, [RuleSite::Check(expected), RuleSite::EmitCount]);
        sites.push(err);
    }

    let terms = boundary::sum(
        1,
        &[&registry::test_expression(
            "choose(less(setting(0),int(0)),int(1),int(2))",
        )],
    );
    let m = claims::field_changed(base, 10, &terms);
    let direct = claims::field_changed(&m, 6, &boundary::unit(1));
    let bad = operation::Row {
        m: &direct,
        sig: &sig,
        settings: &[Some(Setting::Length(Dim::Length(0)))],
        children: vec![],
        body: None,
    };
    let err = table::expand(&bad, &[], &[], &mut Checks::default()).unwrap_err();
    assert_eq!(err.place, [RuleSite::Check("terms"), RuleSite::Reduction]);
    sites.push(err);
    for i in 0..2 {
        let digit = "digit(int(1),int(1))";
        let term = format!("choose(less(setting(0),int(0)),{digit},{digit})");
        let huge = format!(
            "list(digit,[{term},digit(int(4611686018427387904),int(1)),digit(int(4),int(1))])"
        );
        let mut groups = ["list(digit,[])", "list(digit,[])"];
        groups[i] = &huge;
        let emit = registry::test_instruction(
            "emit",
            &format!("none [view(0,list(list(digit),[{}]))]", groups.join(",")),
        );
        let t = tuple(&[&1u64.to_le_bytes(), &tuple(&[&emit])]);
        let m = claims::field_changed(base, 6, &boundary::sum(3, &[&t]));
        let test = operation::Row {
            m: &m,
            children: vec![],
            ..bad
        };
        let e = table::expand(
            &test,
            &[tensor(&[])],
            &[tensor(&[])],
            &mut Checks::default(),
        )
        .unwrap_err();
        assert_eq!(e.name, "ProductTooLarge");
        assert_eq!(
            e.place,
            [
                RuleSite::Check("view group"),
                RuleSite::Member(i),
                RuleSite::View(0),
                RuleSite::Instruction(0)
            ]
        );
        sites.push(e);
    }
    assert_eq!(sites.len(), 79);
    sites.extend(depth_sites());
    assert_eq!(sites.len(), 102);
    let mut seen = vec![];
    for e in sites {
        assert!(
            !e.place.is_empty() && !seen.contains(&e.place),
            "{e:?} after {seen:?}"
        );
        seen.push(e.place);
    }
}

#[test]
fn list_products() {
    let bad = choose(
        Expr::Less(boxed(Slot(0)), n(0)),
        Expr::Mod(n(1), n(0)),
        Int(1),
    );
    let xs = int_list(vec![bad, Int(1 << 62), Int(4)]);
    let mapped = Expr::Each(boxed(xs.clone()), boxed(Local(0)));
    let kept = Expr::Keep(boxed(xs.clone()), boxed(yes()));
    let picked = choose(yes(), xs.clone(), int_list(vec![]));
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let results = [xs, mapped, kept, picked].map(|v| {
        table::arity(&Expr::Product(boxed(v)), &values)
            .unwrap_err()
            .name
    });
    assert_eq!(results, ["ProductTooLarge"; 4]);
}

#[test]
fn place_at_dimension_limit() {
    let values = [Some(Setting::Length(at_depth_limit()))];
    let e = too_deep();
    let failure = |site| table::arity_at(&e, &values, Some((site, 1))).unwrap_err();
    let r = failure(RuleSite::Repeat);
    let s = failure(RuleSite::EmitCount);
    assert_ne!(r.place, s.place, "{r:?} {s:?}");
}

#[test]
fn no_value_reaches_no_body_or_arm() {
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let test = || Expr::Less(boxed(Slot(0)), n(0));
    let no_test = choose(
        test(),
        eq(Expr::Mod(n(1), n(0)), Int(0)),
        eq(Int(1), Int(0)),
    );
    let no_list = choose(test(), Expr::Range(n(-1)), int_list(vec![]));
    let e = choose(no_test, excess(), Int(1));
    let f = Expr::Count(boxed(Expr::Each(boxed(no_list.clone()), boxed(excess()))));
    let g = Expr::Count(boxed(Expr::Keep(
        boxed(no_list),
        boxed(eq(excess(), Int(1))),
    )));
    let names = [e, f, g].map(|expr| table::arity(&expr, &values).unwrap_err().name);
    assert_eq!(names, ["PortMismatch"; 3]);
}

#[test]
fn propagate_open_product() {
    let x = choose(
        Expr::Less(boxed(Slot(0)), n(0)),
        Expr::Mul(n(1 << 62), n(4)),
        Int(1),
    );
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let list = int_list(vec![x.clone(), Int(0)]);
    let terms = [
        Expr::Mul(boxed(x.clone()), n(1)),
        Expr::Mul(boxed(x.clone()), n(0)),
        Expr::Product(boxed(list.clone())),
        Expr::Count(boxed(list.clone())),
        Expr::At(boxed(list.clone()), n(1)),
        Expr::Stride(boxed(list), n(0)),
        Expr::Add(boxed(x), n(0)),
    ];
    for v in terms {
        let e = choose(eq(v.clone(), v.clone()), Int(1), Int(2));
        assert_eq!(
            table::arity(&e, &values),
            Err(error("PortMismatch", "count").site(RuleSite::Check("no value"))),
            "{v:?}"
        );
    }
}

#[test]
fn product_must_still_check_formed_factors() {
    let bad = choose(
        Expr::Less(boxed(Slot(0)), n(0)),
        Expr::Mul(n(1 << 62), n(4)),
        Int(1),
    );
    let values = [Some(Setting::Length(Dim::Length(0)))];
    for pos in 0..=2 {
        let mut items = vec![Int(1 << 62), Int(4)];
        items.insert(pos, bad.clone());
        let xs = int_list(items);
        let c = Expr::Product(boxed(Expr::Each(boxed(xs), boxed(Local(0)))));
        assert_eq!(
            table::arity(&c, &values).unwrap_err().name,
            "ProductTooLarge",
            "{pos}"
        );
    }
}
