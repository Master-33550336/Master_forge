use super::*;
use Expr::{Int, List, Local, Setting as Slot};
use rule::{Argument, Instruction};
fn boxed(e: Expr) -> Box<Expr> {
    Box::new(e)
}
fn n(x: i64) -> Box<Expr> {
    boxed(Int(x))
}
fn eq(x: Expr, y: Expr) -> Expr {
    Expr::Equal(boxed(x), boxed(y))
}
fn choose(test: Expr, x: Expr, y: Expr) -> Expr {
    Expr::Choose(boxed(test), boxed(x), boxed(y))
}
fn excess() -> Expr {
    Expr::Count(boxed(Expr::Range(n(257))))
}
fn yes() -> Expr {
    eq(Int(0), Int(0))
}
fn int_list(items: Vec<Expr>) -> Expr {
    List(ExprType::Int, items)
}
pub(super) fn empty() -> Signature {
    Signature {
        elements: vec![],
        settings: vec![],
        lengths: vec![],
        constraints: vec![],
        operands: vec![],
        results: vec![],
        children: ChildRule::Exactly(0),
    }
}
pub(super) fn plan(sig: &Signature) -> Plan<'_> {
    Plan {
        meaning: None,
        sig,
        optional: BTreeSet::new(),
        form: 3,
        body: None,
        data: 1,
        repeat: None,
        emit: None,
        instructions: vec![],
        reduction: None,
        split: false,
    }
}
fn test(p: &Plan, cap: u64) -> (Result<()>, u64) {
    let mut meter = Meter { used: 0, cap };
    let answer = match p.prove(&mut meter) {
        Ok(()) => Ok(()),
        Err(Stop::Check(_, e)) => Err(e.into()),
        Err(Stop::Exhausted(_)) => Err(exhausted()),
        Err(Stop::Excluded) => panic!(),
    };
    (answer, meter.used)
}
fn prove(p: &Plan) -> Result<()> {
    test(p, wire::limit_named("proof_steps")).0
}
fn tensor(dims: &[Dim]) -> Type {
    Type::Tensor(
        Precision {
            element: Element::Concrete(DType::F32),
            floor: None,
            unit: None,
        },
        dims.iter()
            .cloned()
            .map(|dim| Axis {
                dim,
                role: AxisRole::None,
            })
            .collect(),
    )
}
fn port(dims: &[Dim]) -> Port {
    Port {
        ty: tensor(dims),
        role: Role::Value,
        name: None,
    }
}
fn operand(dims: &[Dim]) -> OperandRule {
    OperandRule::One(port(dims))
}
fn view(digits: Vec<(Expr, Expr)>) -> Instruction {
    let entries = digits
        .into_iter()
        .map(|(x, y)| Expr::Digit(boxed(x), boxed(y)))
        .collect();
    let groups = List(
        ExprType::List(Box::new(ExprType::Digit)),
        vec![List(ExprType::Digit, entries)],
    );
    Instruction::Emit(vec![Argument::View(0, groups)])
}
fn view_failure() -> Error {
    invalid()
        .site(RuleSite::Check("view bound"))
        .site(RuleSite::View(0))
}
fn bad_expr(bad: Expr, good: Expr, name: &'static str, reason: &'static str) {
    let sig = empty();
    let mut p = plan(&sig);
    let expected = match name {
        "LimitExceeded" => error(name, reason)
            .site(RuleSite::Range)
            .site(RuleSite::Child(0)),
        "RuleDivisorInvalid" | "RuleAddOverflow" if matches!(bad, Expr::Bits(..)) => {
            error(name, reason)
                .site(RuleSite::Check(name))
                .site(RuleSite::Child(2))
        }
        _ => error(name, reason).site(RuleSite::Check(name)),
    };
    for e in [choose(yes(), good.clone(), bad.clone()), good] {
        p.instructions = vec![Instruction::Let(e)];
        assert_eq!(prove(&p), Ok(()));
    }
    p.instructions = vec![
        Instruction::Need(eq(Int(0), Int(1))),
        Instruction::Let(bad.clone()),
    ];
    assert_eq!(prove(&p), Ok(()));
    p.instructions = vec![Instruction::Let(Expr::Each(
        boxed(int_list(vec![])),
        boxed(bad.clone()),
    ))];
    assert_eq!(prove(&p), Ok(()));
    p.instructions = vec![Instruction::Let(bad.clone())];
    assert_eq!(
        prove(&p),
        Err(expected.clone().site(RuleSite::Instruction(0)))
    );
    let expected = expected.site(RuleSite::Child(0)).site(RuleSite::Child(0));
    let wrapped = Expr::Count(boxed(List(ExprType::Int, vec![bad])));
    p.instructions.clear();
    p.repeat = Some(&wrapped);
    assert_eq!(prove(&p), Err(expected.clone().site(RuleSite::Repeat)));
    p.repeat = None;
    p.emit = Some(wrapped.clone());
    assert_eq!(prove(&p), Err(expected.clone().site(RuleSite::EmitCount)));
    p.reduction = p.emit.take();
    assert_eq!(prove(&p), Err(expected.site(RuleSite::Reduction)));
}
#[test]
fn reached_failures_keep_the_child_and_field_order() {
    use Expr::*;
    let max = i64::MAX;
    let min = i64::MIN;
    let bits = |x, i, w| Bits(n(x), n(i), n(w));
    let at = |i| At(boxed(int_list(vec![Int(7)])), n(i));
    for (bad, good, name, reason) in [
        (Range(n(-1)), Range(n(0)), "NegativeRangeEnd", "range end"),
        (at(-1), at(0), "RuleIndexOutside", "at index"),
        (at(1), at(0), "RuleIndexOutside", "at index"),
        (
            Stride(boxed(int_list(vec![Int(2)])), n(1)),
            Stride(boxed(int_list(vec![Int(2)])), n(0)),
            "StrideIndexOutside",
            "stride index",
        ),
        (
            Find(boxed(int_list(vec![])), n(1)),
            Find(boxed(int_list(vec![Int(1), Int(1)])), n(1)),
            "RuleValueNotFound",
            "find",
        ),
        (
            Add(n(max), n(1)),
            Add(n(max), n(0)),
            "RuleAddOverflow",
            "add",
        ),
        (
            Sub(n(min), n(1)),
            Sub(n(min), n(0)),
            "RuleSubtractOverflow",
            "sub",
        ),
        (
            Mod(n(1), n(0)),
            Mod(n(-1), n(2)),
            "RuleDivisorInvalid",
            "mod divisor",
        ),
        (
            Mod(n(1), n(-1)),
            Mod(n(-1), n(2)),
            "RuleDivisorInvalid",
            "mod divisor",
        ),
        (
            Power(n(1), n(-1)),
            Power(n(1), n(max)),
            "NegativeExponent",
            "power exponent",
        ),
        (
            Power(n(2), n(63)),
            Power(n(-2), n(63)),
            "RulePowerOverflow",
            "power result",
        ),
        (
            bits(-1, -1, -1),
            bits(0, 0, 1),
            "NegativeBitField",
            "bits field",
        ),
        (
            bits(1, -1, -1),
            bits(1, 0, 1),
            "NegativeBitStart",
            "bits start",
        ),
        (
            bits(1, 0, -1),
            bits(1, 0, 0),
            "NegativeBitCount",
            "bits count",
        ),
        (
            bits(1, 64, 0),
            bits(1, 63, 0),
            "BitStartOutside",
            "bits start",
        ),
        (
            bits(1, 63, 2),
            bits(1, 63, 1),
            "BitCountOutside",
            "bits count",
        ),
        (
            Bits(n(1), n(64), boxed(Mod(n(1), n(0)))),
            bits(63, 1, 1),
            "RuleDivisorInvalid",
            "mod divisor",
        ),
        (
            Bits(n(1), n(63), boxed(Add(n(max), n(1)))),
            bits(63, 2, 1),
            "RuleAddOverflow",
            "add",
        ),
        (
            Digit(n(-1), n(-1)),
            Digit(n(0), n(0)),
            "NegativeDigitExtent",
            "digit extent",
        ),
        (
            Digit(n(0), n(-1)),
            Digit(n(1), n(0)),
            "NegativeDigitStep",
            "digit step",
        ),
        (
            excess(),
            Count(boxed(Range(n(256)))),
            "LimitExceeded",
            "count or length",
        ),
    ] {
        bad_expr(bad, good, name, reason)
    }
    let bounds = Bounds::new();
    let mut meter = Meter { used: 0, cap: 100 };
    let mut r = Run::new(&mut meter, &bounds, true);
    for i in [1, 2] {
        assert_eq!(r.eval(&bits(63, i, 1)).unwrap().span().0, 1);
    }
    assert_eq!(
        r.eval(&Permutation(boxed(int_list(vec![Int(0), Int(0)]))))
            .unwrap()
            .truth(),
        Some(false)
    );
}
#[test]
fn setting_conversions_are_at_the_read() {
    for (setting, name, reason) in [
        (
            SettingType::Number(DType::U64, None, None),
            "RuleSettingOverflow",
            "setting",
        ),
        (
            SettingType::Numbers(DType::U64),
            "RuleItemOverflow",
            "setting item",
        ),
    ] {
        let mut sig = empty();
        sig.settings.push(setting);
        let p = plan(&sig);
        for value in [MAX, MAX + 1] {
            let mut meter = Meter { cap: 100, used: 0 };
            let bounds = Bounds::new();
            let mut r = Run::new(&mut meter, &bounds, true);
            let v = r.int(value);
            if matches!(setting, SettingType::Numbers(_)) {
                r.wide.insert(0);
                let z = r.int(0);
                let list = r.list(vec![z, v], NONE);
                r.settings.push(list)
            } else {
                r.settings.push(v)
            }
            assert!(r.eval(&choose(yes(), Int(0), Slot(0))).is_ok());
            if value == MAX {
                assert!(r.eval(&Slot(0)).is_ok())
            } else {
                let mut expected = error(name, reason).site(RuleSite::Check(name));
                if matches!(setting, SettingType::Numbers(_)) {
                    expected = expected.site(RuleSite::Member(1));
                }
                assert!(matches!(r.eval(&Slot(0)),Err(Stop::Check(_,e)) if *e==expected))
            }
        }
        assert_eq!(prove(&p), Ok(()));
    }
}
#[test]
fn views_admit_products_and_compare_the_last_address_without_wrap() {
    for (dims, digits, safe) in [
        (vec![0], vec![(0, i64::MAX)], true),
        (vec![], vec![], true),
        (vec![0], vec![], false),
        (vec![1], vec![(10, 0)], true),
        (vec![4], vec![(2, 1), (2, 2)], true),
        (vec![3], vec![(2, 1), (2, 2)], false),
        (vec![3], vec![(3, i64::MAX)], false),
        (vec![0], vec![(0, 1), (i64::MAX, 1), (2, 1)], true),
    ] {
        let mut sig = empty();
        sig.operands.push(operand(
            &dims.into_iter().map(Dim::Literal).collect::<Vec<_>>(),
        ));
        let mut p = plan(&sig);
        p.instructions.push(view(
            digits.into_iter().map(|(x, y)| (Int(x), Int(y))).collect(),
        ));
        assert_eq!(
            prove(&p),
            if safe {
                Ok(())
            } else {
                Err(view_failure().site(RuleSite::Instruction(0)))
            }
        );
    }
}
#[test]
fn only_reached_rounds_and_reductions_generate_values() {
    let mut sig = empty();
    sig.settings
        .push(SettingType::Number(DType::U8, Some(1), Some(2)));
    sig.operands.push(operand(&[Dim::Literal(2)]));
    let mut p = plan(&sig);
    let test = |end| Instruction::Need(Expr::Less(boxed(Slot(0)), n(end)));
    p.reduction = Some(Expr::Count(boxed(Expr::Range(boxed(Expr::Add(
        n(255),
        boxed(Slot(0)),
    ))))));
    p.instructions = vec![test(2)];
    assert_eq!(prove(&p), Ok(()));
    p.instructions = vec![test(3)];
    assert_eq!(
        prove(&p),
        Err(limit()
            .site(RuleSite::Range)
            .site(RuleSite::Child(0))
            .site(RuleSite::Reduction))
    );
    p.instructions = vec![Instruction::Let(Int(-1))];
    p.reduction = Some(Expr::Product(boxed(Expr::Each(
        boxed(int_list(vec![Int(1)])),
        boxed(Local(0)),
    ))));
    assert_eq!(prove(&p), Ok(()));
    p.reduction = Some(Int(-1));
    assert_eq!(
        prove(&p),
        Err(error("NegativeReductionLength", "reduction length")
            .site(RuleSite::Check("NegativeReductionLength"))
            .site(RuleSite::Reduction))
    );
    p.reduction = Some(Int(0));
    p.instructions = vec![Instruction::Gives(int_list(vec![Int(-1)]))];
    assert_eq!(
        prove(&p),
        Err(error("NegativeGivenAxis", "gives axis")
            .site(RuleSite::Check("NegativeGivenAxis"))
            .site(RuleSite::Member(0))
            .site(RuleSite::Instruction(0)))
    );
    p.instructions = vec![Instruction::Gives(int_list(vec![Int(0)]))];
    assert_eq!(prove(&p), Ok(()));
    p.emit = Some(Int(3));
    p.data = 3;
    p.instructions = vec![view(vec![(
        Int(2),
        choose(eq(Local(0), Int(2)), Int(2), Int(1)),
    )])];
    assert_eq!(
        prove(&p),
        Err(view_failure()
            .site(RuleSite::Round(2))
            .site(RuleSite::Instruction(0)))
    );
    p.instructions = vec![Instruction::Emit(vec![
        Argument::Scalar(DType::I32, Int(1 << 31)),
        Argument::Scalar(DType::I32, excess()),
    ])];
    assert_eq!(prove(&p), Ok(()));
    p.body = Some(2);
    assert_eq!(prove(&p), Err(count().site(RuleSite::Check("body yields"))));
}

#[test]
fn item_coordinates_determine_the_first_refusal() {
    use Expr::{At, Each, Keep, Product};
    let mut sig = empty();
    sig.settings = vec![SettingType::Number(DType::Bool, None, None); 2];
    let list = List(ExprType::Bool, vec![Slot(1), Slot(0)]);
    let reversed = List(ExprType::Bool, vec![Slot(0), Slot(1)]);
    let nested = List(
        ExprType::List(Box::new(ExprType::Bool)),
        vec![list.clone(), reversed.clone()],
    );
    let body = |x| boxed(choose(x, choose(Slot(0), Int(0), excess()), Int(1)));
    let indices = Expr::Range(n(2));
    let index = choose(eq(Slot(0), Slot(0)), Local(0), Int(1));
    for each in [
        Each(boxed(list.clone()), body(Local(0))),
        Each(
            boxed(Each(boxed(list.clone()), boxed(Local(0)))),
            body(Local(0)),
        ),
        Each(
            boxed(Keep(boxed(list.clone()), boxed(yes()))),
            body(Local(0)),
        ),
        Each(boxed(At(boxed(nested), n(0))), body(Local(0))),
        Each(boxed(indices), body(At(boxed(list), boxed(index)))),
        Each(boxed(reversed), body(Local(0))),
    ]
    .into_iter()
    .enumerate()
    {
        let e = Product(boxed(each.1));
        let mut p = plan(&sig);
        p.body = Some(1);
        p.repeat = Some(&e);
        assert_eq!(
            prove(&p),
            Err(if each.0 == 5 {
                limit()
                    .site(RuleSite::Range)
                    .site(RuleSite::Child(0))
                    .site(RuleSite::Child(2))
                    .site(RuleSite::Child(1))
                    .site(RuleSite::Child(1))
                    .site(RuleSite::Iteration(1))
                    .site(RuleSite::Child(0))
            } else {
                count().site(RuleSite::Check("proof count range"))
            }
            .site(RuleSite::Repeat))
        );
    }
}
#[test]
fn false_premises_do_not_skip_range_or_product_passes() {
    let mut sig = empty();
    sig.settings.push(SettingType::Length(0));
    sig.lengths.push(vec![Source::Setting(0)]);
    sig.operands.push(operand(&[Dim::Literal(2)]));
    let n = Dim::Length(0);
    for (second, admitted) in [
        (
            Constraint::Within(
                n.clone(),
                Range {
                    low: Dim::Literal(3),
                    high: Some(n.clone()),
                },
            ),
            false,
        ),
        (
            Constraint::Within(
                n.clone(),
                Range {
                    low: Dim::Literal(2),
                    high: Some(n.clone()),
                },
            ),
            true,
        ),
        (
            Constraint::Divisible(Dim::Scale(1 << 62, Box::new(n.clone())), 1),
            false,
        ),
        (
            Constraint::Divisible(Dim::Scale(2, Box::new(n.clone())), 1),
            true,
        ),
    ] {
        sig.constraints = vec![Constraint::Conditioned {
            left: n.clone(),
            right: n.clone(),
            premises: vec![Constraint::Equal(n.clone(), Dim::Literal(0)), second],
        }];
        let mut p = plan(&sig);
        p.instructions = vec![view(vec![(
            Int(2),
            choose(eq(Slot(0), Int(2)), Int(2), Int(1)),
        )])];
        assert_eq!(
            prove(&p),
            if admitted {
                Err(view_failure().site(RuleSite::Instruction(0)))
            } else {
                Ok(())
            }
        );
    }
}
#[test]
fn range_split_uses_the_lower_comparison_alone() {
    let mut sig = empty();
    sig.settings = vec![SettingType::Length(0), SettingType::Length(1)];
    sig.lengths = vec![vec![Source::Setting(0)], vec![Source::Setting(1)]];
    sig.operands.push(operand(&[Dim::Literal(2)]));
    sig.constraints.push(Constraint::Within(
        Dim::Length(1),
        Range {
            low: Dim::Literal(1),
            high: Some(Dim::Add(
                Box::new(Dim::Length(0)),
                Box::new(Dim::Literal(1)),
            )),
        },
    ));
    let mut p = plan(&sig);
    let pair = |h, n| Expr::And(boxed(eq(Slot(0), Int(h))), boxed(eq(Slot(1), Int(n))));
    p.instructions = vec![
        Instruction::Let(choose(pair(1, 2), excess(), Int(1))),
        view(vec![(Int(2), choose(pair(2, 1), Int(2), Int(1)))]),
    ];
    let run = |h, n, cap| {
        let bounds = Bounds::from([(1 << 48, h), ((1 << 48) + (1 << 16), n)]);
        let mut meter = Meter { used: 0, cap };
        let result = from_box(&mut meter, false, bounds, |r| r.rule(&p));
        (result, meter.used)
    };
    let span = Span(0, 3);
    let (result, k) = run(span, span, 10000);
    assert!(
        matches!(result,Err(Stop::Check(_,e)) if *e==view_failure().site(RuleSite::Instruction(1)))
    );
    assert!(matches!(run(span, span, k - 1).0, Err(Stop::Exhausted(_))));
    assert!(
        matches!(run(Span::point(1),Span::point(2),10000).0,Err(Stop::Check(_,e)) if *e==limit().site(RuleSite::Range).site(RuleSite::Child(0)).site(RuleSite::Child(1)).site(RuleSite::Instruction(0)))
    );
}
#[test]
fn count_agreement_and_replay_are_charged_once() {
    let sig = empty();
    for (n, events) in [(1, 3), (0, 4), (-1, 4), (65537, 4), (65536, 3)] {
        let e = Int(n);
        let mut p = plan(&sig);
        p.repeat = Some(&e);
        p.body = Some(n as usize);
        let mut meter = Meter {
            used: 0,
            cap: events,
        };
        let result = tree(&mut meter, false, |r| r.counts(&p));
        if events == 3 {
            result.unwrap()
        } else {
            assert!(
                matches!(result,Err(Stop::Check(_,e)) if *e==count().site(RuleSite::Check("proof count range")).site(RuleSite::Repeat))
            )
        }
        assert_eq!(meter.used, events);
        meter.used = 0;
        meter.cap -= 1;
        assert!(matches!(
            tree(&mut meter, false, |r| r.counts(&p)),
            Err(Stop::Exhausted(_))
        ));
    }
}
#[test]
fn a_signature_needs_a_member_even_when_no_invocation_runs() {
    let mut sig = empty();
    sig.settings = vec![SettingType::Length(0)];
    sig.lengths = vec![vec![Source::Setting(0)]];
    sig.operands = vec![operand(&[Dim::Literal(0)])];
    let mut p = plan(&sig);
    p.instructions.push(Instruction::Need(eq(Int(1), Int(0))));
    assert_eq!(prove(&p), Ok(()));
    sig.constraints
        .push(Constraint::Equal(Dim::Length(0), Dim::Literal(1)));
    assert_eq!(prove(&plan(&sig)), Ok(()));
    sig.constraints
        .push(Constraint::Equal(Dim::Length(0), Dim::Literal(2)));
    let (result, k) = test(&plan(&sig), 10000);
    assert_eq!(
        result,
        Err(error("EmptyRuleDomain", "no assignment").site(RuleSite::Check("EmptyRuleDomain")))
    );
    assert_eq!(test(&plan(&sig), k - 1).0, Err(exhausted()));
}
fn boolean_tree(first: u64, len: u64, and: bool) -> Expr {
    if len == 1 {
        return Slot(first);
    }
    let x = boolean_tree(first, len / 2, and);
    let y = boolean_tree(first + len / 2, len / 2, and);
    if and {
        Expr::And(boxed(x), boxed(y))
    } else {
        eq(x, y)
    }
}
#[test]
fn sixty_four_boolean_inputs_do_not_need_a_truth_table() {
    let mut sig = empty();
    sig.settings = vec![SettingType::Number(DType::Bool, None, None); 64];
    sig.operands.push(operand(&[Dim::Literal(2)]));
    let mut p = plan(&sig);
    let all = boolean_tree(0, 64, true);
    let never = Expr::And(boxed(all.clone()), boxed(Expr::Not(boxed(all.clone()))));
    for (condition, step, want) in [
        (
            all.clone(),
            2,
            Err(view_failure().site(RuleSite::Instruction(0))),
        ),
        (all.clone(), 1, Ok(())),
        (never.clone(), 2, Ok(())),
        (boolean_tree(0, 64, false), 1, Err(exhausted())),
    ] {
        p.instructions = vec![view(vec![(Int(2), choose(condition, Int(step), Int(1)))])];
        assert_eq!(prove(&p), want);
    }
    p.instructions.clear();
    p.body = Some(1);
    for (condition, result, want) in [
        (
            all.clone(),
            Int(0),
            Err(count()
                .site(RuleSite::Check("proof count range"))
                .site(RuleSite::EmitCount)),
        ),
        (
            all.clone(),
            Int(2),
            Err(count().site(RuleSite::Check("signature and emit"))),
        ),
        (
            all,
            excess(),
            Err(limit()
                .site(RuleSite::Range)
                .site(RuleSite::Child(0))
                .site(RuleSite::Child(1))
                .site(RuleSite::EmitCount)),
        ),
        (never, excess(), Ok(())),
    ] {
        p.emit = Some(choose(condition, result, Int(1)));
        assert_eq!(prove(&p), want);
    }
}
#[test]
fn limited_definition_exhausts_the_trial_budget() {
    let mut sig = empty();
    sig.elements.push(ElementVariable {
        domain: vec![DType::F64, DType::F32],
        unit_class: None,
    });
    sig.lengths.push(vec![Source::Operand {
        port: 0,
        path: vec![0],
    }]);
    sig.operands.push(operand(&[Dim::Length(0)]));
    sig.results.push(ResultRule::One(port(&[Dim::Length(0)])));
    sig.constraints
        .push(Constraint::Divisible(Dim::Length(0), 2));
    let mut p = plan(&sig);
    let extent = Expr::At(boxed(Expr::Shape(0)), n(0));
    p.instructions = vec![
        Instruction::Need(eq(extent.clone(), Int(6))),
        Instruction::Gives(Expr::Shape(0)),
        view(vec![(extent, Int(1))]),
    ];
    assert_eq!(prove(&p), Err(exhausted()));
}

fn unsigned_setting(n: u64) -> Option<Setting> {
    Some(Setting::Number(DType::U64, n.to_le_bytes().to_vec()))
}
#[test]
fn a_published_proof_does_not_waive_product_admission() {
    let t = |dims: &[i64]| tensor(&dims.iter().copied().map(Dim::Literal).collect::<Vec<_>>());
    let flag = || Some(Setting::Number(DType::Bool, vec![0]));
    let num = unsigned_setting;
    for fits in [false, true] {
        let p = (1 << 60) - i64::from(fits);
        let c = if fits { i64::MAX - 7 } else { i64::MAX };
        for (op, inputs, settings, width) in [
            (
                "bits",
                vec![t(&[0, p - i64::from(fits)])],
                vec![num(16), flag()],
                (1 << 59) - i64::from(fits),
            ),
            (
                "digits",
                vec![t(&[0, p])],
                vec![num(2), num(8), flag(), flag()],
                c,
            ),
            (
                "group_dequantize",
                vec![t(&[0, c]), t(&[0, p]), t(&[0, p])],
                vec![num(8)],
                c,
            ),
            ("codebook", vec![t(&[1, 1, 1, 8]), t(&[0, p, 1])], vec![], c),
            (
                "codebook_scaled",
                vec![t(&[1, 1, 1, 8]), t(&[0, p, 1]), t(&[0])],
                vec![],
                c,
            ),
        ] {
            let m = meaning(&format!("core.weights/{op}@1")).unwrap().bytes();
            let sig = decode::signature(field(m, 4));
            let mut reader = ProofReader::default();
            reader.set_budget(Some(0));
            check(m, &sig, Some(1), &mut reader).unwrap();
            let row = operation::Row {
                m,
                sig: &sig,
                settings: &settings,
                children: vec![],
                body: None,
            };
            let result = table::expand(&row, &inputs, &[t(&[0, width])], &mut Checks::default());
            if fits {
                result.unwrap_or_else(|e| panic!("{op} {e}"));
            } else {
                let failure = result.unwrap_err();
                assert_eq!(
                    (failure.name, failure.reason),
                    ("ProductTooLarge", "i64"),
                    "{op}"
                );
            }
        }
    }
}
#[test]
fn failed_product_stops_before_later_errors_even_beside_zero() {
    let sig = empty();
    let mut p = plan(&sig);
    let error_expr = || Instruction::Let(Expr::Power(n(1), n(-1)));
    for k in [1, 4] {
        for product in [
            Expr::Product(boxed(int_list(vec![Int(1 << 62), Int(k), Int(0)]))),
            Expr::Mul(n(1 << 62), n(k)),
            Expr::Stride(boxed(int_list(vec![Int(1), Int(1 << 62), Int(k)])), n(0)),
        ] {
            let expected = |i| {
                Err(error("NegativeExponent", "power exponent")
                    .site(RuleSite::Check("NegativeExponent"))
                    .site(RuleSite::Instruction(i)))
            };
            p.instructions = vec![error_expr(), Instruction::Let(product.clone())];
            assert_eq!(prove(&p), expected(0));
            p.instructions = vec![Instruction::Let(product.clone()), error_expr()];
            assert_eq!(prove(&p), if k == 4 { Ok(()) } else { expected(1) });
            if k == 4 {
                let failure = table::arity(&product, &[]).unwrap_err();
                assert_eq!((failure.name, failure.reason), ("ProductTooLarge", "i64"));
            }
        }
    }
}
#[test]
fn published_split_checks_its_setting_before_arity() {
    let m = meaning("core.key/rng_split@1").unwrap().bytes();
    let sig = claims::definition(m).unwrap();
    for n in [0, 1, 65536, 65537, 1 << 32, (1 << 32) + 1] {
        let settings = [unsigned_setting(n)];
        assert_eq!(
            settings::matches(&sig.settings[0], settings[0].as_ref().unwrap()),
            n <= 1 << 32
        );
        let row = operation::Row {
            m,
            sig: &sig,
            settings: &settings,
            children: vec![],
            body: None,
        };
        if n <= 1 << 32 {
            assert_eq!(
                row.counts(1, n as usize),
                if (1..=65536).contains(&n) {
                    Ok(())
                } else {
                    Err(count()
                        .site(RuleSite::Check("count range"))
                        .site(RuleSite::Repeat))
                }
            );
        }
    }
}
#[test]
fn a_length_setting_does_not_close_from_the_result_count() {
    let e = choose(Expr::Less(boxed(Slot(0)), n(1)), Int(1), Int(2));
    let mut sig = empty();
    sig.settings.push(SettingType::Length(0));
    sig.lengths.push(vec![Source::Setting(0)]);
    let mut p = plan(&sig);
    p.repeat = Some(&e);
    p.emit = Some(e.clone());
    p.body = Some(1);
    assert_eq!(prove(&p), Ok(()));
    for (dim, expected) in [
        (
            Dim::Length(0),
            Err(error("PortMismatch", "open count").site(RuleSite::Check("open count"))),
        ),
        (Dim::Literal(0), Ok(1)),
        (Dim::Literal(1), Ok(2)),
    ] {
        assert_eq!(table::arity(&e, &[Some(Setting::Length(dim))]), expected);
    }
}

#[test]
fn arity_ignores_named_and_strict_channels_but_counts_keys_and_states() {
    let mut sig = empty();
    let value = port(&[]);
    let token = |channel| {
        ResultRule::One(Port {
            ty: Type::Token(channel),
            ..value.clone()
        })
    };
    sig.results = vec![
        ResultRule::One(value.clone()),
        token(Channel::Named("next".into())),
    ];
    for strict in [false, true] {
        if strict {
            sig.results.push(token(Channel::Strict));
        }
        assert_eq!(body_results(&sig, 1, None), Ok(()));
        assert_eq!(
            body_results(&sig, 2, None),
            Err(count().site(RuleSite::Check("fixed yields")))
        );
    }
    sig.results = vec![
        ResultRule::One(Port {
            ty: Type::Key("key".into(), 1),
            ..value.clone()
        }),
        ResultRule::One(Port {
            ty: Type::State(Box::new(value.ty.clone())),
            ..value.clone()
        }),
        token(Channel::Named("next".into())),
    ];
    assert_eq!(
        body_results(&sig, 1, None),
        Err(count().site(RuleSite::Check("fixed yields")))
    );
    assert_eq!(body_results(&sig, 2, None), Ok(()));
    assert_eq!(body_results(&sig, 1, Some(&Int(2))), Ok(()));
    assert_eq!(
        body_results(&sig, 2, Some(&Int(2))),
        Err(count().site(RuleSite::Check("body yields")))
    );
}
#[test]
fn every_setting_in_a_small_domain_agrees_with_concrete_replay() {
    let mut sig = empty();
    sig.settings
        .push(SettingType::Number(DType::U8, Some(0), Some(3)));
    sig.operands.push(operand(&[Dim::Literal(2)]));
    let mut p = plan(&sig);
    for bad in 0..=4 {
        for stop in [false, true] {
            let fault = eq(Slot(0), Int(bad));
            let guard = if stop {
                Expr::Not(boxed(fault.clone()))
            } else {
                yes()
            };
            p.instructions = vec![
                Instruction::Need(guard),
                view(vec![(Int(2), choose(fault, Int(2), Int(1)))]),
            ];
            let mut concrete = Ok(());
            for x in 0..=3 {
                let bounds = Bounds::from([(1 << 48, Span::point(x))]);
                let mut meter = Meter { used: 0, cap: 1000 };
                match Run::new(&mut meter, &bounds, true).rule(&p) {
                    Ok(()) | Err(Stop::Excluded) => (),
                    Err(Stop::Check(_, e)) => {
                        concrete = Err(e.into());
                        break;
                    }
                    Err(Stop::Exhausted(_)) => panic!(),
                }
            }
            assert_eq!(prove(&p), concrete);
        }
    }
}
#[test]
fn depth_and_event_boundaries_are_inclusive() {
    let sig = empty();
    let mut p = plan(&sig);
    let mut e = Int(0);
    for _ in 1..wire::limit_named("expression_depth") {
        e = Expr::Add(n(0), boxed(e));
    }
    p.instructions = vec![Instruction::Let(e)];
    let (ok, k) = test(&p, 1000);
    assert_eq!(ok, Ok(()));
    assert_eq!(test(&p, k).0, Ok(()));
    assert_eq!(test(&p, k - 1).0, Err(exhausted()));
    let cap = wire::limit_named("proof_steps");
    let mut meter = Meter { used: cap - 2, cap };
    meter.charge().unwrap();
    meter.charge().unwrap();
    assert!(matches!(meter.charge(), Err(Stop::Exhausted(_))));
    assert_eq!(meter.used, cap);
}

mod places;
mod regressions;
pub(super) mod vectors;

mod traversal;
