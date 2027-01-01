use super::*;
#[test]
fn length_copy_is_not_an_independent_setting() {
    let mut sig = empty();
    sig.operands.push(operand(&[Dim::Length(0)]));
    sig.lengths.push(vec![Source::Operand {
        port: 0,
        path: vec![0],
    }]);
    sig.settings.push(SettingType::Length(0));
    let mut p = plan(&sig);
    p.form = 1;
    let axis = Expr::At(boxed(Expr::Shape(0)), n(0));
    p.reduction = Some(choose(eq(Slot(0), axis), Int(1), Int(-1)));
    assert_eq!(prove(&p), Ok(()));
}
#[test]
fn optional_without_a_present_value_can_be_absent() {
    let mut sig = empty();
    sig.settings
        .push(SettingType::Number(DType::U8, Some(256), None));
    let mut p = plan(&sig);
    p.optional.insert(0);
    p.form = 1;
    assert_eq!(prove(&p), Ok(()));
}
#[test]
fn gives_an_input_shape_has_no_sign_pass() {
    let mut sig = empty();
    sig.operands.push(operand(&[Dim::Literal(3)]));
    sig.results.push(ResultRule::One(port(&[Dim::Literal(3)])));
    let mut p = plan(&sig);
    p.instructions.push(Instruction::Gives(Expr::Shape(0)));
    p.instructions.push(Instruction::Emit(vec![]));
    // Case + two (port, dimension, factor) + gives + shape + result visit
    // + list and axis comparisons + emit and invocation.
    let mut meter = Meter { used: 0, cap: 14 };
    assert!(tree(&mut meter, false, |r| r.rule(&p)).is_ok());
    assert_eq!(meter.used, 14);
}
#[test]
fn count_is_checked_before_expansion_caps() {
    let range = || boxed(Expr::Range(n(256)));
    let inner = Expr::Each(range(), boxed(Expr::Digit(n(1), n(0))));
    let outer = Expr::Each(range(), boxed(inner));
    let e = Expr::Count(boxed(outer));
    assert_eq!(table::arity(&e, &[]), Ok(256));
    assert_eq!(
        table::test_expression(&e),
        Err(limit()
            .site(RuleSite::Check("rule_live_bytes"))
            .site(RuleSite::Child(1))
            .site(RuleSite::Iteration(253))
            .site(RuleSite::Child(0)))
    );
}
#[test]
fn large_power_is_closed_at_step_five() {
    let e = Expr::Power(n(1), n(i64::MAX));
    assert_eq!(table::arity(&e, &[]), Ok(1));
}
#[test]
fn identical_open_counts() {
    let x = choose(Expr::Less(boxed(Slot(0)), n(1)), Int(2), Int(1));
    let e = choose(eq(x.clone(), x), Int(1), Int(2));
    let values = [Some(Setting::Length(Dim::Length(0)))];
    assert_eq!(table::arity(&e, &values), Ok(1));
}
#[test]
fn replay_reports_the_failing_operation() {
    use claims::field_changed as change;
    use claims::registration::{exchange_for, refusal};
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let t = arg(field(base, 6), 0);
    let bad = registry::test_expression("mod(int(7),int(0))");
    let first = boundary::sum(0, &[&bad]);
    let mut inst = vec![first.as_slice()];
    inst.extend(items(field(t, 1)));
    let m = change(base, 6, &boundary::sum(3, &[&change(t, 1, &tuple(&inst))]));
    let (bytes, _) = exchange_for(&m, false, false);
    let (e, _) = refusal(&m, false, false);
    assert_eq!(e.name, "RuleDivisorInvalid");
    let pos = bytes
        .windows(bad.len())
        .position(|b| b == bad.as_slice())
        .unwrap();
    assert_eq!(e.offset, pos);
}
#[test]
fn optional_absence_across_exchange() {
    use boundary::{sum, unit};
    use claims::{
        field_changed as change,
        registration::{changed_builtin, refusal},
    };
    let m = changed_builtin();
    let number = sum(0, &[&unit(11), &sum(1, &[&256i64.to_le_bytes()]), &unit(0)]);
    let sig = change(field(&m, 4), 3, &tuple(&[&number]));
    let m = change(&change(&m, 4, &sig), 5, &tuple(&[&unit(2)]));
    let e = refusal(&m, false, false).0;
    assert_eq!((e.name, e.reason), ("Unsupported", "operation"));
}
#[test]
fn length_copy_across_exchange() {
    use boundary::{sum, unit};
    use claims::{
        field_changed as change,
        registration::{refusal, view},
    };
    let m = view(2, 1);
    let z = 0u64.to_le_bytes();
    let sig = field(&m, 4);
    let old = arg(field(field(sig, 1), 0), 0);
    let axis = tuple(&[&sum(0, &[&z]), &unit(1)]);
    let input = change(old, 0, &sum(0, &[arg(field(old, 0), 0), &tuple(&[&axis])]));
    let source = sum(0, &[&z, &tuple(&[&z])]);
    let sig = change(sig, 1, &tuple(&[&sum(0, &[&input])]));
    let sig = change(&sig, 3, &tuple(&[&sum(3, &[&z])]));
    let sig = change(&sig, 4, &tuple(&[&tuple(&[&source])]));
    let m = change(&m, 4, &sig);
    let m = change(&m, 6, &unit(1));
    let expr =
        registry::test_expression("choose(equal(setting(0),at(shape(0),int(0))),int(1),int(-1))");
    let m = change(&m, 10, &sum(1, &[&expr]));
    let e = refusal(&m, false, false).0;
    assert_eq!((e.name, e.reason), ("Unsupported", "operation"));
}
#[test]
fn unreadable_required_float_still_needs_one_value() {
    use boundary::{sum, unit};
    use claims::{
        field_changed as change,
        registration::{changed_builtin, refusal},
    };
    let m = changed_builtin();
    let number = sum(
        0,
        &[
            &unit(1),
            &sum(1, &[&2i64.to_le_bytes()]),
            &sum(1, &[&1i64.to_le_bytes()]),
        ],
    );
    let sig = change(field(&m, 4), 3, &tuple(&[&number]));
    let m = change(&change(&m, 4, &sig), 5, &tuple(&[&unit(0)]));
    let e = refusal(&m, false, false).0;
    assert_eq!((e.name, e.reason), ("EmptyRuleDomain", "no assignment"));
}

#[test]
fn bounded_float_requires_a_representable_value() {
    for (d, n) in [
        (DType::F16, 65505),
        (DType::BF16, 257),
        (DType::F32, 16777217),
        (DType::F64, 9007199254740993),
    ] {
        for v in [n, -n] {
            let mut sig = empty();
            sig.settings.push(SettingType::Number(d, Some(v), Some(v)));
            assert_eq!(
                prove(&plan(&sig)),
                Err(error("EmptyRuleDomain", "no assignment")
                    .site(RuleSite::Check("EmptyRuleDomain")))
            );
            sig.settings[0] =
                SettingType::Number(d, Some(v.min(v - v.signum())), Some(v.max(v - v.signum())));
            assert_eq!(prove(&plan(&sig)), Ok(()));
        }
    }
}

#[test]
fn distinct_or_undefined_open_counts_do_not_compare_equal() {
    let values = [Some(Setting::Length(Dim::Length(0)))];
    let open = |arm| choose(Expr::Less(boxed(Slot(0)), n(1)), arm, Int(1));
    let bad = || open(Expr::Mod(n(1), n(0)));
    for (a, b, expected) in [
        (
            open(Int(2)),
            open(Int(3)),
            error("PortMismatch", "open count").site(RuleSite::Check("open count")),
        ),
        (
            bad(),
            bad(),
            error("PortMismatch", "count").site(RuleSite::Check("no value")),
        ),
    ] {
        let e = choose(eq(a, b), Int(1), Int(2));
        assert_eq!(table::arity(&e, &values), Err(expected));
    }
    let x = open(Int(1));
    let y = open(Expr::Add(n(0), n(1)));
    let left = Expr::Mul(boxed(x), n(2));
    let right = Expr::Mul(n(2), boxed(y));
    assert_eq!(
        table::arity(&choose(eq(left, right), Int(1), Int(2)), &values),
        Ok(1)
    );
}

#[test]
fn cached_nested_error_uses_the_selected_occurrence() {
    use claims::{field_changed as change, registration::exchange_for};
    let base = meaning("core.tensor/reshape@1").unwrap().bytes();
    let t = arg(field(base, 6), 0);
    let expr = registry::test_expression(
        "choose(equal(int(1),int(2)),mod(int(7),int(0)),add(int(1),mod(int(7),int(0))))",
    );
    let bad = arg(arg(&expr, 2), 1);
    let folder = std::env::temp_dir().join(format!("mf-nested-proof-{}", std::process::id()));
    std::fs::create_dir(&folder).unwrap();
    let mut reader = ProofReader::default();
    reader.set_cache(Some(&folder));
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap();
    let nested = registry::test_expression(
        "each(range(int(2)),choose(equal(local(0),int(0)),int(0),choose(equal(int(1),int(2)),mod(int(7),int(0)),add(int(1),mod(int(7),int(0))))))",
    );
    for (expr, place) in [(&expr, vec![]), (&nested, vec![RuleSite::Iteration(1)])] {
        let first = boundary::sum(0, &[expr]);
        let mut inst = vec![first.as_slice()];
        inst.extend(items(field(t, 1)));
        let m = change(base, 6, &boundary::sum(3, &[&change(t, 1, &tuple(&inst))]));
        for earlier in [false, true] {
            let (bytes, _) = exchange_for(&m, earlier, false);
            let pos = bytes.windows(bad.len()).rposition(|b| b == bad).unwrap();
            let Err(ProofError::Format { error, .. }) =
                reader.read_regions(&bytes, &[pin], &Approvals::default())
            else {
                panic!()
            };
            assert_eq!((error.name, error.offset), ("RuleDivisorInvalid", pos));
            let mut expected = vec![
                RuleSite::Check("RuleDivisorInvalid"),
                RuleSite::Child(1),
                RuleSite::Child(2),
            ];
            if !place.is_empty() {
                expected.extend([RuleSite::Child(2), RuleSite::Child(1)]);
                expected.extend_from_slice(&place);
            }
            expected.push(RuleSite::Instruction(0));
            assert_eq!(error.place, expected);
        }
    }
    std::fs::remove_dir_all(folder).unwrap();
}
