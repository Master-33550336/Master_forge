use mf_air::v3_types::Length as Declaration;
use mf_air::v3_types::{Dim::*, *};

fn open(n: usize) -> Scope {
    Scope {
        lengths: vec![Declaration::Open(None); n],
        ..Default::default()
    }
}
fn tensor(e: DType, dims: &[Dim]) -> Type {
    Type::Tensor(
        Precision {
            element: Element::Concrete(e),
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
fn array(dims: &[Dim]) -> Type {
    tensor(DType::I32, dims)
}
fn port(ty: Type) -> Port {
    Port {
        ty,
        role: Role::Value,
        name: None,
    }
}
fn signature() -> Signature {
    Signature {
        elements: vec![],
        operands: vec![],
        results: vec![],
        settings: vec![],
        lengths: vec![],
        constraints: vec![],
        children: ChildRule::Exactly(0),
    }
}
fn product(x: Dim, y: Dim) -> Dim {
    Product(Box::new(x), Box::new(y))
}
#[test]
fn stored_comparison_and_proof_are_separate() {
    let p = product(Length(1), Length(2));
    let mut scope = open(3);
    assert_eq!(
        scope
            .check_shape(std::slice::from_ref(&p))
            .unwrap_err()
            .reason,
        "shape"
    );
    scope.constraints.push(Constraint::Conditioned {
        left: Length(0),
        right: p.clone(),
        premises: vec![],
    });
    let flip = product(Length(2), Length(1));
    assert_eq!(p.compare(&flip), Ok(Comparison::True));
    assert!(scope.check_shape(std::slice::from_ref(&flip)).is_ok());
    assert_eq!(Length(0).compare(&flip), Ok(Comparison::Unknown));
    let proof = scope.compose(&Length(0), &flip, 10000).unwrap();
    assert!(matches!(proof.outcome, Outcome::Implied(_)));
    assert!(proof.guard.is_some());
    assert_eq!(proof.run(&[4, 2, 2]), Ok(()));
    assert_eq!(
        proof.run(&[3, 2, 2]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    let scope = open(2);
    assert_eq!(
        scope
            .compose(&Length(0), &Length(1), 10000)
            .unwrap()
            .outcome,
        Outcome::RuntimeSpecialised
    );
    assert_eq!(
        scope
            .compose(&Literal(2), &Literal(3), 10000)
            .unwrap()
            .outcome,
        Outcome::Inconsistent
    );
    assert_eq!(
        scope.compose(&Length(0), &Length(1), 0).unwrap().outcome,
        Outcome::Unknown(Unknown::Budget)
    );
    assert_eq!(
        scope
            .compose(&Length(0), &Literal(i64::MAX), 10000)
            .unwrap()
            .outcome,
        Outcome::Unknown(Unknown::SolverUnknown)
    );
}
#[test]
fn product_limits_survive_zero_and_open_lengths() {
    let s = open(1);
    for first in [Length(0), Literal(0)] {
        assert_eq!(
            s.check_shape(&[first, Literal(1 << 32), Literal(1 << 31)])
                .unwrap_err()
                .kind,
            "ProductTooLarge"
        );
    }
    let zero = Scale(0, Box::new(Length(0)));
    let nested = product(product(zero.clone(), Literal(i64::MAX)), Literal(2));
    assert_eq!(nested.extent(&[1]).unwrap_err().kind, "ProductTooLarge");
    assert_eq!(
        s.check_shape(&[product(zero, Literal(i64::MAX)), Literal(2)])
            .unwrap_err()
            .kind,
        "ProductTooLarge"
    );
    assert_eq!(
        Quotient(Box::new(Length(0)), 0)
            .compare(&Length(0))
            .unwrap_err()
            .reason,
        "shape"
    );
    assert_eq!(
        Add(Box::new(Length(0)), Box::new(Literal(0))).compare(&Length(0)),
        Ok(Comparison::Unknown)
    );
}
#[test]
fn operand_source_is_not_chosen_by_occurrence_or_by_sample() {
    let mut sig = signature();
    sig.operands = vec![
        OperandRule::One(port(array(&[Literal(2), Length(0)]))),
        OperandRule::One(port(array(&[Length(0)]))),
    ];
    sig.lengths = vec![vec![Source::Operand {
        port: 0,
        path: vec![1],
    }]];
    let bind = |sig: &Signature, a, b| {
        sig.bind(&[array(&[Literal(2), a]), array(&[b])], &[], &[], &open(2))
    };
    for n in [0, 3] {
        assert_eq!(
            bind(&sig, Literal(n), Literal(n)).unwrap().bindings,
            [Literal(n)]
        );
    }
    assert_eq!(
        bind(&sig, Literal(3), Literal(4)).unwrap_err().reason,
        "shape"
    );
    let check = bind(&sig, Length(0), Length(1)).unwrap();
    assert!(check.can_stop());
    assert_eq!(check.run(&[3, 4]), Err(Stop::Fault(Fault::ShapeMismatch)));
    assert_eq!(check.run(&[0, 0]), Ok(()));
    sig.lengths[0].push(Source::Setting(0));
    assert_eq!(
        bind(&sig, Literal(3), Literal(3)).unwrap_err().reason,
        "multiple length sources"
    );
    sig.lengths[0].clear();
    assert_eq!(
        bind(&sig, Literal(3), Literal(3)).unwrap_err().reason,
        "unbound length"
    );
}
#[test]
fn control_slices_all_sequences_and_checks_all_branches() {
    let scan = Control::Scan {
        carries: 0,
        sequences: 2,
        axis: 1,
        reverse: true,
    };
    let x = array(&[Literal(2), Literal(3)]);
    let item = array(&[Literal(2)]);
    let body = Boundary {
        parameters: vec![item.clone(), item.clone()],
        yields: vec![item.clone()],
        ..Default::default()
    };
    let args = [x.clone(), x.clone()];
    assert!(
        scan.check(&args, &args[..1], std::slice::from_ref(&body), None)
            .is_ok()
    );
    assert_eq!(
        Control::Map { sliced: 0, axis: 1 }
            .check(&args, &args[..1], &[body], None)
            .unwrap_err()
            .kind,
        "SettingInvalid"
    );
    let switch = Control::Switch;
    let args = [array(&[])];
    let children = [Boundary {
        yields: vec![item.clone()],
        ..Default::default()
    }];
    assert_eq!(
        switch
            .check(&args, std::slice::from_ref(&item), &children, Some(-1))
            .unwrap_err()
            .kind,
        "SwitchIndexOutside"
    );
    assert!(
        switch
            .check(&args, &[item], &children, None)
            .unwrap()
            .can_stop()
    );
}
#[test]
fn named_integer_faults_are_in_the_meaning() {
    for name in ["add", "sub", "mul", "neg", "square", "convert"] {
        let expected = if name == "convert" {
            Fault::NotExact
        } else {
            Fault::IntegerOverflow
        };
        assert_eq!(
            arithmetic_fault(name, DType::U64, DType::I8),
            Some(expected)
        );
        assert_eq!(arithmetic_fault(name, DType::F32, DType::F32), None);
    }
}
#[test]
fn setting_result_and_nested_paths_bind_before_comparison() {
    let mut sig = signature();
    sig.settings = vec![SettingType::Length(0)];
    sig.lengths = vec![vec![Source::Setting(0)]];
    let defaults = [Presence::Default(Setting::Length(Literal(4)))];
    for (given, want) in [(None, 4), (Some(Setting::Length(Literal(0))), 0)] {
        let settings = sig.resolve_settings(&defaults, &[given]).unwrap();
        assert_eq!(
            sig.bind(&[], &[], &settings, &open(0)).unwrap().bindings,
            [Literal(want)]
        );
    }
    assert_eq!(
        sig.resolve_settings(&[Presence::Required], &[None])
            .unwrap_err()
            .kind,
        "SettingInvalid"
    );
    sig.settings.clear();
    let nested = |dim| {
        Type::State(Box::new(Type::Tuple(vec![
            array(&[]),
            array(&[Literal(3), dim]),
        ])))
    };
    sig.results = vec![ResultRule::One(port(nested(Length(0))))];
    sig.lengths = vec![vec![Source::Result {
        port: 0,
        path: vec![0, 1, 1],
    }]];
    assert_eq!(
        sig.bind(&[], &[nested(Literal(2))], &[], &open(0))
            .unwrap()
            .bindings,
        [Literal(2)]
    );
    assert_eq!(
        sig.bind(&[], &[nested(Length(0))], &[], &open(0))
            .unwrap_err()
            .reason,
        "unbound length"
    );
    sig.lengths[0][0] = Source::Result {
        port: 0,
        path: vec![0, 1, 0],
    };
    assert_eq!(
        sig.bind(&[], &[nested(Literal(2))], &[], &open(0))
            .unwrap_err()
            .reason,
        "unbound length"
    );
}
#[test]
fn child_can_bind_yields_but_program_needs_a_source() {
    let child = Boundary {
        scope: open(1),
        yields: vec![array(&[Length(0)])],
        ..Default::default()
    };
    assert_eq!(child.check_root().unwrap_err().reason, "unbound length");
    assert_eq!(
        child.bind(&[], &[array(&[Literal(3)])]).unwrap().bindings,
        [Literal(3)]
    );
    let child = Boundary {
        scope: open(1),
        yields: vec![array(&[Length(0)]); 3],
        ..Default::default()
    };
    for dims in [
        [Length(0), Literal(2), Literal(3)],
        [Literal(3), Length(0), Literal(2)],
        [Literal(2), Literal(3), Length(0)],
    ] {
        assert_eq!(
            child
                .bind(&[], &dims.map(|x| array(&[x])))
                .unwrap_err()
                .reason,
            "shape"
        );
    }
}
#[test]
fn producer_range_checked_before_use_and_at_substitution() {
    let mut sig = signature();
    sig.operands = vec![
        OperandRule::One(port(array(&[Length(0)]))),
        OperandRule::One(port(array(&[]))),
    ];
    sig.results = vec![ResultRule::One(port(array(&[Length(1)])))];
    let range = Range {
        low: Literal(2),
        high: Some(Length(0)),
    };
    sig.lengths = vec![
        vec![Source::Operand {
            port: 0,
            path: vec![0],
        }],
        vec![Source::Fresh(Fresh::Builtin {
            computation: "prefix".into(),
            inputs: vec![0, 1],
            range,
            guard: Guard::WithinRange,
            fault: Fault::ShapeMismatch,
            site: 0,
        })],
    ];
    let caller = Scope {
        lengths: vec![Declaration::Fresh(Range {
            low: Literal(2),
            high: Some(Literal(2)),
        })],
        constraints: vec![],
    };
    let bind = |n| {
        sig.bind(
            &[array(&[Literal(n)]), array(&[])],
            &[array(&[Length(0)])],
            &[],
            &caller,
        )
    };
    assert_eq!(bind(1).unwrap_err().reason, "empty range");
    let checks = bind(2).unwrap();
    assert!(checks.can_stop());
    assert_eq!(checks.run(&[2]), Ok(()));
    assert_eq!(checks.run(&[1]), Err(Stop::Fault(Fault::ShapeMismatch)));
}

#[test]
fn conditional_products_and_bounds_are_scoped() {
    let product = product(Length(1), Length(2));
    let mut s = open(3);
    s.constraints.push(Constraint::Conditioned {
        left: Length(0),
        right: product.clone(),
        premises: vec![Constraint::Divisible(Length(1), 2)],
    });
    let d = s.compose(&Length(0), &product, 10000).unwrap();
    assert_eq!(d.outcome, Outcome::Unknown(Unknown::SolverUnknown));
    assert!(d.guard.is_some());
    assert_eq!(d.run(&[7, 3, 2]), Err(Stop::Fault(Fault::ShapeMismatch)));
    assert_eq!(d.run(&[6, 3, 2]), Ok(()));
    s.constraints.push(Constraint::Divisible(Length(1), 2));
    assert!(matches!(
        s.compose(&Length(0), &product, 10000).unwrap().outcome,
        Outcome::Implied(_)
    ));
    let mut s = open(3);
    s.constraints.push(Constraint::Equal(Length(1), Length(2)));
    assert!(s.check_shape(std::slice::from_ref(&product)).is_err());
    s.lengths[2] = Declaration::Open(Some(Range {
        low: Literal(0),
        high: Some(Literal(3)),
    }));
    s.check_shape(std::slice::from_ref(&product)).unwrap();
    let nested = product_of_three();
    s.lengths[0] = s.lengths[2].clone();
    let decision = s.compose(&nested, &Literal(4), 10000).unwrap();
    assert_eq!(decision.outcome, Outcome::Unknown(Unknown::SolverUnknown));
    assert!(decision.guard.is_some());
    assert_eq!(decision.run(&[1, 2, 2]), Ok(()));
    assert_eq!(
        decision.run(&[2, 2, 2]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    let large = open(1)
        .compose(&Length(0), &Literal(1_i64 << 32), 10000)
        .unwrap();
    assert_eq!(large.outcome, Outcome::Unknown(Unknown::SolverUnknown));
    assert!(large.guard.is_some());
    assert_eq!(large.run(&[0]), Err(Stop::Fault(Fault::ShapeMismatch)));
    assert_eq!(large.run(&[1_i64 << 32]), Ok(()));
}
fn product_of_three() -> Dim {
    product(Length(0), product(Length(1), Length(2)))
}

#[test]
fn scope_refusals_and_substitution_precedence() {
    let check = |c: Constraint| {
        Scope {
            constraints: vec![c],
            ..open(2)
        }
        .validate(&[])
        .unwrap_err()
    };
    assert_eq!(
        check(Constraint::Equal(Length(0), Length(2))).kind,
        "Dangling"
    );
    assert_eq!(
        check(Constraint::Equal(Length(0), Literal(-1))).reason,
        "shape"
    );
    assert_eq!(
        check(Constraint::Equal(Literal(0), Literal(1))).reason,
        "shape"
    );
    assert_eq!(
        check(Constraint::Equal(Literal(0), Literal(0))).reason,
        "spelling"
    );
    assert_eq!(check(Constraint::Divisible(Length(0), 0)).reason, "shape");
    assert_eq!(
        check(Constraint::Conditioned {
            left: Length(0),
            right: Length(1),
            premises: vec![]
        })
        .reason,
        "spelling"
    );
    assert_eq!(
        check(Constraint::Equal(Length(0), product(Length(0), Length(1)))).reason,
        "shape"
    );
    assert_eq!(
        check(Constraint::Within(
            Length(0),
            Range {
                low: Literal(3),
                high: Some(Literal(2))
            }
        ))
        .reason,
        "empty range"
    );
    let mut s = open(2);
    s.lengths[0] = Declaration::Fresh(Range {
        low: Literal(0),
        high: Some(Length(1)),
    });
    assert_eq!(
        s.validate(&[Constraint::Equal(Length(0), Length(1))])
            .unwrap_err()
            .reason,
        "unbound length"
    );
    let checks = Control::Call.check(
        &[],
        &[array(&[Literal(1)])],
        &[Boundary {
            scope: Scope {
                lengths: vec![Declaration::Open(Some(Range {
                    low: Literal(2),
                    high: None,
                }))],
                constraints: vec![],
            },
            yields: vec![array(&[Length(0)])],
            ..Default::default()
        }],
        None,
    );
    assert_eq!(checks.unwrap_err().reason, "shape");
}
#[test]
fn switch_index_domains_and_branches() {
    let result = array(&[]);
    let good = Boundary {
        yields: vec![result.clone()],
        ..Default::default()
    };
    let results = [result];
    let branches = [good.clone(), good.clone()];
    let check = |ty, idx| Control::Switch.check(&[ty], &results, &branches, idx);
    for e in [DType::I32, DType::I64, DType::U32, DType::U64] {
        for i in [-1, 0, 1, 2, i128::from(u64::MAX)] {
            let checked = check(tensor(e, &[]), Some(i));
            if (0..2).contains(&i) {
                assert!(checked.unwrap().can_stop());
            } else {
                assert_eq!(checked.unwrap_err().kind, "SwitchIndexOutside");
            }
        }
    }
    for e in [DType::U8, DType::I16, DType::Bool, DType::F32] {
        assert_eq!(check(tensor(e, &[]), None).unwrap_err().kind, "Unsupported");
    }
    assert_eq!(
        check(array(&[Literal(1)]), None).unwrap_err().reason,
        "shape"
    );
    assert_eq!(
        Control::Switch
            .check(&[array(&[])], &results, &[], None)
            .unwrap_err()
            .kind,
        "PortMismatch"
    );
    let invalid = Boundary {
        scope: open(1),
        ..good.clone()
    };
    for (op, ty) in [
        (Control::Switch, array(&[])),
        (Control::Cond, tensor(DType::Bool, &[])),
    ] {
        assert_eq!(
            op.check(&[ty], &results, &[good.clone(), invalid.clone()], Some(0))
                .unwrap_err()
                .reason,
            "unbound length"
        );
    }
    let mut unit = array(&[]);
    if let Type::Tensor(p, _) = &mut unit {
        p.unit = Some("cm".into());
    }
    assert_eq!(check(unit, None).unwrap_err().kind, "UnitMismatch");
}
#[test]
fn no_lane_or_arm_exports_fresh_but_a_call_bind_is_shared() {
    let range = Range {
        low: Literal(0),
        high: Some(Literal(4)),
    };
    let decl = Declaration::Fresh(range.clone());
    let child = Boundary {
        scope: Scope {
            lengths: vec![decl.clone()],
            constraints: vec![],
        },
        yields: vec![array(&[Length(0)]); 2],
        ..Default::default()
    };
    let results = vec![array(&[Length(2)]); 2];
    let checks = Control::Call
        .check(&[], &results, std::slice::from_ref(&child), None)
        .unwrap();
    assert_eq!(checks.children[0].fresh, [(0, 2)]);
    let mut distinct = child.clone();
    distinct.scope.lengths.push(decl);
    distinct.yields[1] = array(&[Length(1)]);
    assert_eq!(
        Control::Call
            .check(&[], &results, &[distinct], None)
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
    assert_eq!(
        Control::Cond
            .check(
                &[tensor(DType::Bool, &[])],
                &results,
                &[child.clone(), child.clone()],
                None
            )
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
    let body = Boundary {
        parameters: vec![array(&[])],
        ..child
    };
    for op in [
        Control::Map { sliced: 1, axis: 0 },
        Control::Scan {
            carries: 0,
            sequences: 1,
            axis: 0,
            reverse: false,
        },
    ] {
        let err = op
            .check(
                &[array(&[Literal(0)])],
                &[
                    array(&[Literal(0), Length(0)]),
                    array(&[Literal(0), Length(0)]),
                ],
                std::slice::from_ref(&body),
                None,
            )
            .unwrap_err();
        assert_eq!(err.reason, "multiple length sources");
    }
}
#[test]
fn writing_is_a_use_rule_not_a_length_or_name() {
    use mf_air::{InfoFlow, Slot, Writing};
    let s = Slot {
        kind: "opaque-name".into(),
        class: InfoFlow::ScanState,
        writing: Some(Writing {
            port: 0,
            axis: 0,
            backward: false,
        }),
    };
    for reverse in [false, true] {
        let scan = Control::Scan {
            carries: 0,
            sequences: 2,
            axis: 0,
            reverse,
        };
        let a = AxisOrigin::Known(vec![(0, 1)]);
        assert!(scan.check_writing(&s, &[a.clone(), a.clone()]).is_ok());
        assert_eq!(
            scan.check_writing(&s, &[a.clone(), AxisOrigin::Known(vec![(0, 0)])])
                .is_err(),
            reverse
        );
        assert!(scan.check_writing(&s, &[a, AxisOrigin::Unknown]).is_err());
    }
}

#[test]
fn repeated_result_is_a_source_at_every_nesting_level() {
    for n in 1..=3 {
        for path in [vec![0], vec![0, 0], vec![0, 1, 0, 0]] {
            let make = |d| match path.len() {
                1 => array(&[d]),
                2 => Type::State(Box::new(array(&[d]))),
                _ => Type::State(Box::new(Type::Tuple(vec![
                    array(&[]),
                    Type::Tuple(vec![array(&[d])]),
                ]))),
            };
            let mut sig = signature();
            sig.results
                .push(ResultRule::Repeat(port(make(Length(0))), Expr::Int(n)));
            sig.lengths.push(vec![Source::Result {
                port: 0,
                path: path.clone(),
            }]);
            let mut types = vec![make(Literal(3)); n as usize];
            assert_eq!(
                sig.bind(&[], &types, &[], &open(0)).unwrap().bindings,
                [Literal(3)]
            );
            if n > 1 {
                types[n as usize - 1] = make(Literal(4));
                assert_eq!(
                    sig.bind(&[], &types, &[], &open(0)).unwrap_err().reason,
                    "shape"
                );
            }
            sig.lengths[0] = vec![Source::Fresh(Fresh::Builtin {
                computation: "prefix".into(),
                inputs: vec![],
                range: Range {
                    low: Literal(0),
                    high: Some(Literal(4)),
                },
                guard: Guard::WithinRange,
                fault: Fault::ShapeMismatch,
                site: 0,
            })];
            let scope = Scope {
                lengths: vec![Declaration::Fresh(Range {
                    low: Literal(0),
                    high: Some(Literal(4)),
                })],
                constraints: vec![],
            };
            assert_eq!(
                sig.bind(&[], &vec![make(Length(0)); n as usize], &[], &scope)
                    .unwrap()
                    .fresh,
                [(0, 0)]
            );
        }
    }
}

#[test]
fn repeat_guards_survive_a_total_body_promise() {
    for (count, n) in [
        (Expr::Int(1), 1),
        (Expr::Int(2), 2),
        (Expr::Int(3), 3),
        (Expr::Setting(0), 2),
    ] {
        let mut sig = signature();
        let mut settings = vec![];
        if matches!(count, Expr::Setting(_)) {
            sig.settings
                .push(SettingType::Number(DType::I64, None, None));
            settings.push(Some(Setting::Number(
                DType::I64,
                (n as i64).to_le_bytes().to_vec(),
            )));
        }
        sig.results.push(ResultRule::Repeat(
            port(tensor(DType::I64, &[Length(0)])),
            count,
        ));
        sig.lengths.push(vec![Source::Result {
            port: 0,
            path: vec![0],
        }]);
        let types = (0..n)
            .map(|k| tensor(DType::I64, &[Length(k as u64)]))
            .collect::<Vec<_>>();
        let check = sig.bind(&[], &types, &settings, &open(n)).unwrap();
        assert_eq!(check.can_stop(), n > 1);
        assert_eq!(
            check.run(&[3, 4, 3]),
            if n > 1 {
                Err(Stop::Fault(Fault::ShapeMismatch))
            } else {
                Ok(())
            }
        );
        if n == 3 {
            let mut types = types;
            types[1] = tensor(DType::I64, &[Literal(3)]);
            types[2] = tensor(DType::I64, &[Literal(4)]);
            assert_eq!(
                sig.bind(&[], &types, &settings, &open(n))
                    .unwrap_err()
                    .reason,
                "shape"
            );
        }
    }
}

#[test]
fn bounded_search_distinguishes_impossible_from_unproved() {
    let bounded = |n| {
        Declaration::Open(Some(Range {
            low: Literal(0),
            high: Some(Literal(n)),
        }))
    };
    let scope = Scope {
        lengths: vec![bounded(2), bounded(3)],
        constraints: vec![],
    };
    assert_eq!(
        scope
            .compose(&Length(0), &Literal(3), 100000)
            .unwrap()
            .outcome,
        Outcome::Inconsistent
    );
    assert_eq!(
        scope
            .compose(&product(Length(0), Length(1)), &Literal(7), 100000)
            .unwrap()
            .outcome,
        Outcome::Inconsistent
    );
    let mut scope = scope;
    scope
        .constraints
        .push(Constraint::Equal(Length(0), Length(1)));
    let d = scope.compose(&Length(0), &Length(1), 100000).unwrap();
    assert!(matches!(d.outcome, Outcome::Implied(_)));
    assert_eq!(d.run(&[1, 2]), Err(Stop::Fault(Fault::ShapeMismatch)));
}
#[test]
fn fresh_is_unavailable_until_its_unique_producer() {
    let range = Range {
        low: Literal(0),
        high: Some(Literal(2)),
    };
    let caller = Scope {
        lengths: vec![Declaration::Fresh(range.clone())],
        constraints: vec![],
    };
    let mut rows = caller.rows().unwrap();
    assert_eq!(
        rows.admit(&[], &[array(&[Length(0)])], &[], &Checks::default())
            .unwrap_err()
            .reason,
        "unbound length"
    );
    assert_eq!(
        rows.admit(
            &[],
            &[],
            &[Some(Setting::Length(Length(0)))],
            &Checks::default()
        )
        .unwrap_err()
        .reason,
        "unbound length"
    );
    assert_eq!(rows.finish().unwrap_err().reason, "unbound length");
    let mut sig = signature();
    sig.results.push(ResultRule::One(port(array(&[Length(0)]))));
    sig.lengths.push(vec![Source::Fresh(Fresh::Builtin {
        computation: "prefix".into(),
        inputs: vec![],
        range,
        guard: Guard::WithinRange,
        fault: Fault::ShapeMismatch,
        site: 0,
    })]);
    let result = [array(&[Length(0)])];
    let checks = sig.bind(&[], &result, &[], &caller).unwrap();
    assert_eq!(checks.run(&[-1]), Err(Stop::Fault(Fault::ShapeMismatch)));
    rows.admit(&[], &result, &[], &checks).unwrap();
    assert_eq!(
        rows.admit(&[], &result, &[], &checks).unwrap_err().reason,
        "multiple length sources"
    );
    rows.admit(&result, &[], &[], &Checks::default()).unwrap();
    rows.finish().unwrap();
    sig.lengths[0] = vec![Source::Fresh(Fresh::Row {
        row: 0,
        result: 0,
        path: vec![0],
    })];
    assert_eq!(
        sig.bind(&[], &result, &[], &caller).unwrap_err().reason,
        "unbound length"
    );
    assert!(
        sig.bind_body(&[], &result, &[], &caller, &rows)
            .unwrap()
            .can_stop()
    );
    sig.lengths[0] = vec![Source::Fresh(Fresh::Row {
        row: 1,
        result: 0,
        path: vec![0],
    })];
    assert_eq!(
        sig.bind_body(&[], &result, &[], &caller, &rows)
            .unwrap_err()
            .reason,
        "unbound length"
    );
}

#[test]
fn elementwise_body_and_reshape_keep_their_own_checks() {
    let x = array(&[Literal(2), Literal(3)]);
    let checked = elementwise(&[x.clone(), x]).unwrap();
    assert_eq!(checked.bindings[0].extent(&[]), Ok(6));
    let h = reshape(&[Length(0), Length(1)], &[Length(2)]).unwrap();
    assert!(h.can_stop());
    assert_eq!(h.run(&[2, 3, 6]), Ok(()));
    assert_eq!(h.run(&[2, 3, 7]), Err(Stop::Fault(Fault::ElementCount)));
    assert_eq!(
        reshape(&[Literal(3)], &[Literal(4)]).unwrap_err().kind,
        "ElementCount"
    );
    assert!(
        !reshape(&[Literal(2), Literal(3)], &[Literal(6)])
            .unwrap()
            .can_stop()
    );
    let s = reshape(&[Literal(0), Literal(i64::MAX), Literal(2)], &[Literal(0)]);
    assert_eq!(s.unwrap_err().kind, "ProductTooLarge");
}
#[test]
fn program_ranges_and_entry_are_checked_without_assumptions() {
    let mut scope = open(1);
    scope.lengths[0] = Declaration::Open(Some(Range {
        low: Literal(1),
        high: Some(Literal(10)),
    }));
    scope
        .constraints
        .push(Constraint::Equal(Length(0), Literal(5)));
    let root = Boundary {
        scope,
        parameters: vec![array(&[Length(0)])],
        entry: vec![Constraint::Divisible(Length(0), 2)],
        ..Default::default()
    };
    let checks = root.entry_checks().unwrap();
    assert_eq!(checks.run(&[4]), Ok(()));
    for n in [-1, 0, 3, 12] {
        assert_eq!(checks.run(&[n]), Err(Stop::Fault(Fault::ShapeMismatch)));
    }
    assert_eq!(
        root.bind(&[array(&[Literal(4)])], &[]).unwrap_err().reason,
        "shape"
    );
}

#[test]
fn repeated_cut_uses_all_earlier_axes_and_rejects_linear_constants() {
    let args = [array(&[Length(0)]), array(&[Literal(2)])];
    let mut body = Boundary {
        parameters: vec![array(&[]); 2],
        yields: vec![array(&[])],
        ..Default::default()
    };
    let scan = Control::Scan {
        carries: 0,
        sequences: 2,
        axis: 0,
        reverse: false,
    };
    let output = [array(&[Literal(2)])];
    let child = std::slice::from_ref(&body);
    assert_eq!(
        scan.check(&args, &[array(&[Literal(3)])], child, None)
            .unwrap_err()
            .reason,
        "shape"
    );
    let check = scan.check(&args, &output, child, None).unwrap();
    assert!(check.can_stop());
    assert_eq!(check.run(&[3]), Err(Stop::Fault(Fault::ShapeMismatch)));
    assert_eq!(check.run(&[2]), Ok(()));
    assert_eq!(
        scan.check(&args, &[array(&[])], child, None)
            .unwrap_err()
            .kind,
        "AxisMissing"
    );
    assert_eq!(
        scan.check(&args[..1], &output, child, None)
            .unwrap_err()
            .kind,
        "PortMismatch"
    );
    let none = Control::Scan {
        carries: 0,
        sequences: 0,
        axis: 0,
        reverse: false,
    };
    assert_eq!(
        none.check(&args, &output, child, None).unwrap_err().kind,
        "SettingInvalid"
    );
    for (ty, error) in [
        (Type::Key("threefry2x32".into(), 1), "KeyReused"),
        (Type::State(Box::new(array(&[]))), "StateMisused"),
        (Type::Token(Channel::Named("event".into())), "TokenMisused"),
    ] {
        let mut all = args.to_vec();
        all.push(ty.clone());
        body.parameters.push(ty);
        assert_eq!(
            scan.check(&all, &output, std::slice::from_ref(&body), None)
                .unwrap_err()
                .kind,
            error
        );
        body.parameters.pop();
    }
}

#[test]
fn unit_floor_and_element_must_match_at_repeated_tensor_positions() {
    let ty = |element, unit: Option<&str>, floor| {
        Type::Tensor(
            Precision {
                element,
                floor,
                unit: unit.map(String::from),
            },
            vec![],
        )
    };
    let concrete = |floor| ty(Element::Concrete(DType::F32), Some("cm"), floor);
    let mut sig = signature();
    sig.elements.push(ElementVariable {
        domain: vec![DType::F32],
        unit_class: Some(0),
    });
    let variable = ty(Element::Variable(0), None, None);
    sig.operands.push(OperandRule::One(port(variable.clone())));
    sig.results.push(ResultRule::One(port(variable)));
    let bad = ty(Element::Concrete(DType::I32), None, None);
    assert_eq!(
        sig.bind(
            std::slice::from_ref(&bad),
            std::slice::from_ref(&bad),
            &[],
            &open(0)
        )
        .unwrap_err()
        .kind,
        "Unsupported"
    );
    let bind = |out| sig.bind(&[concrete(None)], &[out], &[], &open(0));
    assert!(bind(concrete(None)).is_ok());
    assert_eq!(
        bind(concrete(Some(DType::F64))).unwrap_err().kind,
        "FloorMismatch"
    );
    assert_eq!(
        bind(ty(Element::Concrete(DType::F32), None, None))
            .unwrap_err()
            .kind,
        "UnitMismatch"
    );
    assert_eq!(
        bind(ty(Element::Concrete(DType::I32), None, None))
            .unwrap_err()
            .kind,
        "Unsupported"
    );
}
#[test]
fn entry_equalities_bound_both_caller_ports_and_settings() {
    let mut s = open(4);
    for i in [2, 3] {
        s.lengths[i] = Declaration::Open(Some(Range {
            low: Literal(0),
            high: Some(Literal(5)),
        }));
    }
    let entry = [
        Constraint::Equal(Length(0), Length(2)),
        Constraint::Equal(Length(1), Length(3)),
    ];
    let p = product(Length(0), Length(1));
    let mut sig = signature();
    sig.results = vec![ResultRule::One(port(array(&[Length(0)])))];
    sig.lengths = vec![vec![Source::Result {
        port: 0,
        path: vec![0],
    }]];
    let result = [array(std::slice::from_ref(&p))];
    assert_eq!(sig.bind(&[], &result, &[], &s).unwrap_err().reason, "shape");
    let checks = sig.bind_with_entry(&[], &result, &[], &s, &entry).unwrap();
    assert_eq!(checks.bindings, std::slice::from_ref(&p));
    sig.settings.push(SettingType::Length(0));
    sig.lengths[0] = vec![Source::Setting(0)];
    let settings = [Some(Setting::Length(p.clone()))];
    assert!(
        sig.bind_with_entry(&[], &result, &settings, &s, &entry)
            .is_ok()
    );
    assert!(s.compose_with_entry(&p, &Literal(1), 100, &entry).is_ok());
    let decision = s
        .compose_with_entry(&Length(0), &Length(2), 10000, &entry)
        .unwrap();
    assert!(matches!(decision.outcome, Outcome::Implied(used) if used.contains(&entry[0])));
    assert_eq!(decision.guard, Some(entry[0].clone()));
    s.constraints.push(Constraint::Equal(Length(3), p));
    assert!(s.rows().is_err());
    s.rows_with_entry(&entry).unwrap().finish().unwrap();
}

#[test]
fn runtime_product_overflow_is_a_limit_even_for_empty_tensors() {
    let x = [Literal(0), Length(0), Length(1)];
    let checks = reshape(&x, &[Literal(0)]).unwrap();
    assert!(!checks.can_stop());
    assert_eq!(checks.run(&[i64::MAX, 1]), Ok(()));
    assert_eq!(checks.run(&[i64::MAX, 2]), Err(Stop::Limit));
    let checks = reshape(&[Length(0), Length(1)], &[Literal(2)]).unwrap();
    assert_eq!(checks.run(&[2, 2]), Err(Stop::Fault(Fault::ElementCount)));
    assert_eq!(checks.run(&[i64::MAX, 2]), Err(Stop::Limit));
    let scope = open(1);
    let decision = scope
        .compose(&Scale(2, Box::new(Length(0))), &Literal(2), 1000)
        .unwrap();
    assert_eq!(decision.run(&[2]), Err(Stop::Fault(Fault::ShapeMismatch)));
    assert_eq!(decision.run(&[i64::MAX]), Err(Stop::Limit));
}

#[test]
fn empty_fresh_ranges_are_refused_on_calls_even_when_unused() {
    let child = Boundary {
        parameters: vec![array(&[Length(0)])],
        yields: vec![array(&[])],
        scope: Scope {
            lengths: vec![
                Declaration::Open(None),
                Declaration::Fresh(Range {
                    low: Literal(2),
                    high: Some(Length(0)),
                }),
            ],
            constraints: vec![],
        },
        entry: vec![],
    };
    assert_eq!(
        child
            .bind(&[array(&[Literal(1)])], &[array(&[])])
            .unwrap_err()
            .reason,
        "empty range"
    );
    let checks = child.bind(&[array(&[Literal(2)])], &[array(&[])]).unwrap();
    assert!(checks.can_stop());
    assert_eq!(checks.run_entry(&[]), Ok(()));
    assert!(checks.run_with_fresh(&[], &[]).is_err());
    assert_eq!(checks.run_with_fresh(&[], &[(1, 2)]), Ok(()));
    assert!(checks.run_with_fresh(&[], &[(1, 3)]).is_err());
}

#[test]
fn an_explicit_equality_to_a_setting_is_not_an_extra_source() {
    let mut sig = signature();
    sig.operands
        .push(OperandRule::One(port(array(&[Length(0)]))));
    sig.settings.push(SettingType::Length(0));
    sig.lengths.push(vec![
        Source::Operand {
            port: 0,
            path: vec![0],
        },
        Source::Setting(0),
    ]);
    let check = |s: &Signature, n| {
        s.bind(
            &[array(&[Literal(3)])],
            &[],
            &[Some(Setting::Length(Literal(n)))],
            &open(0),
        )
    };
    for n in [3, 4] {
        assert_eq!(
            check(&sig, n).unwrap_err().reason,
            "multiple length sources"
        );
    }
    sig.lengths[0].pop();
    assert!(check(&sig, 3).is_ok());
    assert_eq!(check(&sig, 4).unwrap_err().reason, "shape");
}

#[test]
fn each_precision_check_covers_the_whole_row_before_shape_checks() {
    let mut sig = signature();
    let mut cm = tensor(DType::F32, &[]);
    if let Type::Tensor(p, _) = &mut cm {
        p.unit = Some("cm".into());
    }
    sig.operands = vec![OperandRule::One(port(cm.clone())); 2];
    sig.results = vec![ResultRule::One(port(cm.clone()))];
    let mut low = cm.clone();
    if let Type::Tensor(p, _) = &mut low {
        p.floor = Some(DType::F16);
    }
    let args = [low, tensor(DType::F32, &[])];
    assert_eq!(
        sig.bind(&args, &[array(&[])], &[], &open(0))
            .unwrap_err()
            .kind,
        "Unsupported"
    );
    assert_eq!(
        sig.bind(&args, std::slice::from_ref(&cm), &[], &open(0))
            .unwrap_err()
            .kind,
        "UnitMismatch"
    );
    let args = [tensor(DType::F32, &[Literal(3)]), cm];
    assert_eq!(
        sig.bind(&args, &[array(&[])], &[], &open(0))
            .unwrap_err()
            .kind,
        "Unsupported"
    );
}

fn fresh_range(n: i64) -> Range {
    Range {
        low: Literal(0),
        high: Some(Literal(n)),
    }
}
fn fresh_child(outputs: Vec<Dim>) -> Boundary {
    Boundary {
        scope: Scope {
            lengths: vec![Declaration::Fresh(fresh_range(4))],
            constraints: vec![],
        },
        yields: outputs.into_iter().map(|d| array(&[d])).collect(),
        ..Default::default()
    }
}

#[test]
fn signed_equations_do_not_constrain_intermediate_values_to_sizes() {
    let mut s = open(2);
    s.lengths.fill(Declaration::Open(Some(fresh_range(12))));
    for sign in [-1, -2] {
        let scaled = |k| Scale(sign, Box::new(Length(k)));
        s.constraints = vec![Constraint::Equal(scaled(0), scaled(1))];
        for k in 0..=12 {
            let d = s.compose(&Length(0), &Literal(k), 100000).unwrap();
            assert!(matches!(
                d.outcome,
                Outcome::RuntimeSpecialised | Outcome::Unknown(_)
            ));
            assert!(d.guard.is_some());
            for x in 0..=12 {
                assert_eq!(d.run(&[x, x]).is_ok(), x == k);
            }
        }
    }
}

#[test]
fn shared_fresh_calls_allow_either_literal_position() {
    let b = fresh_child(vec![Length(0); 2]);
    for pair in [
        [Length(0), Length(0)],
        [Literal(3), Literal(3)],
        [Length(0), Literal(3)],
        [Literal(3), Length(0)],
        [Length(0), Length(1)],
    ] {
        let outputs = pair.map(|d| array(&[d]));
        Control::Call
            .check(&[], &outputs, std::slice::from_ref(&b), None)
            .unwrap();
    }
    assert_eq!(
        b.bind(&[], &[array(&[Literal(2)]), array(&[Literal(3)])])
            .unwrap_err()
            .reason,
        "shape"
    );
}

#[test]
fn local_fresh_expressions_never_capture_the_caller() {
    let b = fresh_child(vec![Add(Box::new(Length(0)), Box::new(Literal(1)))]);
    let results = [array(&[Literal(3)])];
    let branches = [b.clone(), b.clone()];
    assert_eq!(
        Control::Cond
            .check(&[tensor(DType::Bool, &[])], &results, &branches, None)
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
    let call = Control::Call.check(&[], &results, &[b], None).unwrap();
    assert!(call.children[0].run(&[2]).is_err());
}

fn producing_signature() -> Signature {
    let mut s = signature();
    s.lengths.push(vec![Source::Fresh(Fresh::Builtin {
        computation: "prefix".into(),
        inputs: vec![],
        range: fresh_range(3),
        guard: Guard::WithinRange,
        fault: Fault::ShapeMismatch,
        site: 0,
    })]);
    s.results.push(ResultRule::One(port(array(&[Length(0)]))));
    s
}

#[test]
fn a_result_source_must_predate_the_row() {
    let caller = fresh_child(vec![]).scope;
    let mut s = producing_signature();
    s.lengths.push(vec![Source::Result {
        port: 1,
        path: vec![0],
    }]);
    s.results.push(ResultRule::One(port(array(&[Length(1)]))));
    let ys = [array(&[Length(0)]), array(&[Length(0)])];
    let mut rows = caller.rows().unwrap();
    let err = s
        .bind(&[], &ys, &[], &caller)
        .and_then(|c| rows.admit(&[], &ys, &[], &c))
        .unwrap_err();
    assert_eq!(err.reason, "unbound length");
    assert_eq!(rows.finish().unwrap_err().reason, "unbound length");
}

#[test]
fn builtin_and_body_exports_must_meet_the_receiving_range() {
    let mut caller = fresh_child(vec![]).scope;
    caller.lengths[0] = Declaration::Fresh(fresh_range(1));
    let mut sig = producing_signature();
    let ys = [array(&[Length(0)])];
    let mut body = caller.rows().unwrap();
    let c = sig.bind(&[], &ys, &[], &caller).unwrap();
    body.admit(&[], &ys, &[], &c).unwrap();
    body.finish().unwrap();
    assert_eq!(c.run(&[2]), Err(Stop::Fault(Fault::ShapeMismatch)));
    sig.lengths[0] = vec![Source::Fresh(Fresh::Row {
        row: 0,
        result: 0,
        path: vec![0],
    })];
    let export = sig.bind_body(&[], &ys, &[], &caller, &body).unwrap();
    assert_eq!(export.run(&[2]), Err(Stop::Fault(Fault::ShapeMismatch)));
}

#[test]
fn true_predicates_and_full_cut_shapes_keep_their_product_limits() {
    let mut s = open(1);
    let d = Scale(2, Box::new(Length(0)));
    s.constraints.push(Constraint::Equal(d.clone(), d));
    let args = [array(&[Length(0)])];
    let child = Boundary {
        parameters: args.to_vec(),
        scope: s,
        ..Default::default()
    };
    let checks = child.bind(&args, &[]).unwrap();
    assert!(!checks.can_stop());
    assert_eq!(checks.run(&[i64::MAX]), Err(Stop::Limit));
    let xs = [array(&[Scale(0, Box::new(Length(0))), Literal(2)])];
    let body = Boundary {
        parameters: vec![array(&[Literal(2)])],
        yields: vec![array(&[Literal(2)])],
        ..Default::default()
    };
    let checks = Control::Map { sliced: 1, axis: 0 }
        .check(&xs, &xs, &[body], None)
        .unwrap();
    assert!(!checks.can_stop());
    assert_eq!(checks.run(&[i64::MAX]), Err(Stop::Limit));
}

#[test]
fn port_errors_precede_constants_and_missing_sources() {
    let child = Boundary {
        parameters: vec![array(&[]); 2],
        yields: vec![array(&[])],
        ..Default::default()
    };
    let x = array(&[Literal(2)]);
    for op in [
        Control::Map { sliced: 1, axis: 0 },
        Control::Scan {
            carries: 0,
            sequences: 1,
            axis: 0,
            reverse: false,
        },
    ] {
        let err = op
            .check(
                &[x.clone(), Type::Key("rng".into(), 1)],
                std::slice::from_ref(&x),
                std::slice::from_ref(&child),
                None,
            )
            .unwrap_err();
        assert_eq!(err.kind, "ShapeMismatch");
    }
    let child = Boundary {
        scope: open(1),
        parameters: vec![array(&[Literal(3)])],
        ..Default::default()
    };
    assert_eq!(
        child.bind(&[array(&[Literal(4)])], &[]).unwrap_err().reason,
        "shape"
    );
}

#[test]
fn one_fresh_producer_checks_each_result_at_return() {
    let b = fresh_child(vec![Length(0); 2]);
    for pair in [
        [Length(0), Length(0)],
        [Literal(3), Literal(3)],
        [Length(0), Literal(3)],
        [Literal(3), Length(0)],
        [Length(0), Length(1)],
    ] {
        let fixed = pair.contains(&Literal(3));
        let outputs = pair.map(|d| array(&[d]));
        let c = b.bind(&[], &outputs).unwrap();
        for n in [2, 3] {
            let r = c.run_with_fresh(&[n, n], &[(0, n)]);
            assert_eq!(r.is_ok(), !fixed || n == 3);
        }
        assert!(c.run_with_fresh(&[3, 3], &[(0, 3), (0, 3)]).is_err());
        assert!(c.run_with_fresh(&[3, 3], &[]).is_err());
    }
    let b = fresh_child(vec![Add(Box::new(Length(0)), Box::new(Literal(1)))]);
    let c = b.bind(&[], &[array(&[Literal(3)])]).unwrap();
    assert!(c.run_with_fresh(&[9], &[(0, 2)]).is_ok());
    assert!(c.run_with_fresh(&[2], &[(0, 3)]).is_err());
}

#[test]
fn call_checks_the_declared_range_of_its_export() {
    let mut caller = open(1);
    caller.lengths[0] = Declaration::Fresh(fresh_range(1));
    let b = fresh_child(vec![Length(0)]);
    let ys = [array(&[Length(0)])];
    let check = Control::Call
        .check_row(&[], &ys, &[b], None, &caller)
        .unwrap();
    let mut rows = caller.rows().unwrap();
    rows.admit(&[], &ys, &[], &check).unwrap();
    assert!(check.children[0].run_entry(&[2]).is_ok());
    assert!(check.run_with_fresh(&[1], &[(0, 1)]).is_ok());
    assert!(check.run_with_fresh(&[2], &[(0, 2)]).is_err());
}

#[test]
fn region_checks_survive_finish_in_phase_order() {
    let s = open(0);
    let mut rows = s.rows().unwrap();
    let add = |rows: &mut RowSources<'_>, t: Type| {
        let xs = [array(&[Literal(1)]), t.clone()];
        let b = Boundary {
            parameters: vec![array(&[]), t],
            yields: vec![array(&[])],
            ..Default::default()
        };
        let c = Control::Map { sliced: 1, axis: 0 }
            .check_row(&xs, &xs[..1], &[b], None, &s)
            .unwrap();
        rows.admit(&xs, &xs[..1], &[], &c).unwrap();
    };
    add(&mut rows, Type::Token(Channel::Named("e".into())));
    rows.finish().unwrap();
    let check = |rows: &RowSources<'_>, links, uses| -> std::result::Result<(), &'static str> {
        links?;
        rows.check_constants().map_err(|e| e.kind)?;
        uses?;
        rows.check_token_constants().map_err(|e| e.kind)?;
        Err("token use")
    };
    assert_eq!(check(&rows, Ok(()), Ok(())), Err("TokenMisused"));
    assert_eq!(check(&rows, Ok(()), Err("key use")), Err("key use"));
    add(&mut rows, Type::Key("rng".into(), 1));
    rows.finish().unwrap();
    assert_eq!(check(&rows, Ok(()), Err("key use")), Err("KeyReused"));
    add(&mut rows, Type::State(Box::new(array(&[]))));
    rows.finish().unwrap();
    assert_eq!(check(&rows, Ok(()), Ok(())), Err("StateMisused"));
    assert_eq!(check(&rows, Err("state link"), Ok(())), Err("state link"));
}

#[test]
fn builtin_results_share_a_single_produced_value_even_when_literals_come_first() {
    let caller = fresh_child(vec![]).scope;
    let mut sig = producing_signature();
    sig.results = vec![ResultRule::Repeat(port(array(&[Length(0)])), Expr::Int(2))];
    for pair in [
        [Literal(3), Length(0)],
        [Length(0), Literal(3)],
        [Literal(3), Literal(3)],
    ] {
        let named = pair.contains(&Length(0));
        let ys = pair.map(|x| array(&[x]));
        let c = sig.bind(&[], &ys, &[], &caller).unwrap();
        assert_eq!(c.fresh.len(), usize::from(named));
        assert!(c.run_with_fresh(&[3], &[(0, 3)]).is_ok());
        assert!(c.run_with_fresh(&[3], &[(0, 2)]).is_err());
        assert!(c.run_with_fresh(&[2], &[(0, 2)]).is_err());
        assert!(c.run_with_fresh(&[3], &[]).is_err());
    }
    let ys = vec![array(&[Literal(4)]); 2];
    let c = sig.bind(&[], &ys, &[], &caller).unwrap();
    assert!(c.run_with_fresh(&[], &[(0, 4)]).is_err());
}

#[test]
fn product_limits_are_checked_also_in_true_premises_at_the_root() {
    let mut scope = open(1);
    let term = Scale(2, Box::new(Length(0)));
    let premise = Constraint::Equal(term.clone(), term);
    scope.constraints.push(Constraint::Conditioned {
        left: Length(0),
        right: Length(0),
        premises: vec![premise],
    });
    let root = Boundary {
        scope,
        parameters: vec![array(&[Length(0)])],
        ..Default::default()
    };
    let entry = root.entry_checks().unwrap();
    assert!(!entry.can_stop());
    assert_eq!(entry.run(&[i64::MAX]), Err(Stop::Limit));
    let proof = root.scope.compose(&Length(0), &Length(0), 1000).unwrap();
    assert_eq!(proof.run(&[i64::MAX]), Err(Stop::Limit));
}

#[test]
fn open_yield_source_must_exist_before_call_in_both_orders() {
    for swap in [false, true] {
        let mut b = fresh_child(vec![Length(0), Length(1)]);
        b.scope.lengths = vec![
            Declaration::Open(None),
            Declaration::Fresh(Range {
                low: Literal(0),
                high: Some(Length(0)),
            }),
        ];
        if swap {
            b.yields.reverse();
        }
        let caller = fresh_child(vec![]).scope;
        let mut rows = caller.rows().unwrap();
        let ys = vec![array(&[Length(0)]); 2];
        let c = Control::Call
            .check_row(&[], &ys, std::slice::from_ref(&b), None, &caller)
            .unwrap();
        assert_eq!(
            rows.admit(&[], &ys, &[], &c).unwrap_err().reason,
            "unbound length"
        );
        let mut valid = [array(&[Literal(3)]), array(&[Length(0)])];
        if swap {
            valid.reverse();
        }
        let c = Control::Call
            .check_row(&[], &valid, &[b], None, &caller)
            .unwrap();
        rows.admit(&[], &valid, &[], &c).unwrap();
        rows.finish().unwrap();
    }
}

fn two_names() -> Scope {
    Scope {
        lengths: vec![
            Declaration::Fresh(fresh_range(4)),
            Declaration::Fresh(fresh_range(2)),
        ],
        ..Default::default()
    }
}

#[test]
fn one_call_source_binds_all_receiving_names_and_checks_their_ranges() {
    let caller = two_names();
    for order in [[0, 1], [1, 0]] {
        let ys = order.map(|k| array(&[Length(k)]));
        let c = Control::Call
            .check_row(&[], &ys, &[fresh_child(vec![Length(0); 2])], None, &caller)
            .unwrap();
        let mut rows = caller.rows().unwrap();
        rows.admit(&[], &ys, &[], &c).unwrap();
        rows.finish().unwrap();
        assert!(c.run_with_fresh(&[], &[(0, 2)]).is_ok());
        assert!(c.run_with_fresh(&[], &[(0, 3)]).is_err());
        assert!(c.run_with_fresh(&[2, 1], &[(0, 2)]).is_err());
        assert_eq!(
            rows.admit(&[], &ys, &[], &c).unwrap_err().reason,
            "multiple length sources"
        );
    }
}

#[test]
fn one_signature_source_can_supply_two_axes() {
    let caller = two_names();
    let mut sig = producing_signature();
    sig.results = vec![ResultRule::One(port(array(&[Length(0), Length(0)])))];
    for pair in [[Length(0), Length(1)], [Length(1), Length(0)]] {
        let ys = [array(&pair)];
        let c = sig.bind(&[], &ys, &[], &caller).unwrap();
        let mut rows = caller.rows().unwrap();
        rows.admit(&[], &ys, &[], &c).unwrap();
        rows.finish().unwrap();
        assert!(c.run_with_fresh(&[], &[(0, 2)]).is_ok());
        assert!(c.run_with_fresh(&[], &[(0, 3)]).is_err());
        assert!(c.run(&[2, 1]).is_err());
    }
}

#[test]
fn caller_does_not_have_to_predict_a_fresh_result() {
    let b = fresh_child(vec![Length(0)]);
    let caller = b.scope.clone();
    let ys = b.yields.clone();
    let c = Control::Call
        .check_row(&[], &ys, &[b], None, &caller)
        .unwrap();
    let mut rows = caller.rows().unwrap();
    rows.admit(&[], &ys, &[], &c).unwrap();
    rows.finish().unwrap();
    assert_eq!(c.children[0].run_entry(&[]), Ok(()));
    assert_eq!(c.run_entry(&[]), Ok(()));
    assert_eq!(c.run_with_fresh(&[], &[(0, 3)]), Ok(()));
    assert!(c.run_with_fresh(&[], &[]).is_err());
    assert!(c.run_with_fresh(&[2], &[(0, 3)]).is_err());
}

#[test]
fn private_lengths_in_constraints_become_available_after_the_visit() {
    let mut b = fresh_child(vec![]);
    b.yields = vec![array(&[])];
    b.scope.constraints = vec![Constraint::Equal(Length(0), Literal(2))];
    let c = b.bind(&[], &b.yields).unwrap();
    assert_eq!(c.run_entry(&[]), Ok(()));
    assert_eq!(c.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    assert!(c.run_with_fresh(&[], &[(0, 3)]).is_err());
    assert!(c.run_with_fresh(&[], &[]).is_err());
}

#[test]
fn root_products_wait_only_for_their_fresh_factors() {
    let mut b = fresh_child(vec![Length(0)]);
    let d = Scale(2, Box::new(Length(0)));
    b.scope.constraints = vec![Constraint::Equal(d.clone(), d)];
    let c = b.entry_checks().unwrap();
    assert_eq!(c.run_entry(&[]), Ok(()));
    assert_eq!(c.run(&[3]), Ok(()));
    assert_eq!(c.run(&[i64::MAX]), Err(Stop::Limit));
    assert_eq!(c.run_with_fresh(&[], &[(0, i64::MAX)]), Err(Stop::Limit));
}

#[test]
fn range_endpoint_products_are_checked_before_the_candidate_exists() {
    let mut b = fresh_child(vec![Length(1)]);
    b.scope.lengths = vec![
        Declaration::Open(None),
        Declaration::Fresh(Range {
            low: Literal(0),
            high: Some(Scale(2, Box::new(Length(0)))),
        }),
    ];
    b.parameters = vec![array(&[Literal(0), Length(0)])];
    let root = b.entry_checks().unwrap();
    let child = b.bind(&b.parameters, &[array(&[Literal(3)])]).unwrap();
    let d = b.scope.compose(&Length(0), &Length(0), 1000).unwrap();
    for n in [i64::MAX / 2, i64::MAX / 2 + 1] {
        let expected = if n > i64::MAX / 2 {
            Err(Stop::Limit)
        } else {
            Ok(())
        };
        assert_eq!(root.run_entry(&[n]), expected);
        assert_eq!(child.run_entry(&[n]), expected);
        assert_eq!(d.run(&[n]), expected);
        assert_eq!(child.run_with_fresh(&[n], &[(1, 3)]), expected);
    }
}

#[test]
fn a_prior_producer_can_supply_an_open_yield() {
    let caller = two_names();
    let mut rows = caller.rows().unwrap();
    let first = [array(&[Length(0)])];
    let sig = producing_signature();
    let check = sig.bind(&[], &first, &[], &caller).unwrap();
    rows.admit(&[], &first, &[], &check).unwrap();
    let mut b = fresh_child(vec![Length(0), Length(1)]);
    b.scope.lengths.insert(0, Declaration::Open(None));
    let ys = b.yields.clone();
    let call = Control::Call
        .check_row(&[], &ys, &[b], None, &caller)
        .unwrap();
    rows.admit(&[], &ys, &[], &call).unwrap();
    rows.finish().unwrap();
    assert!(call.run_entry(&[]).is_err());
    assert!(call.run_entry(&[3]).is_ok());
    assert!(call.run_with_fresh(&[3], &[(1, 2)]).is_ok());
}

#[test]
fn pending_slots_do_not_hide_known_factors_or_create_a_strict_edge() {
    let mut b = fresh_child(vec![]);
    b.scope.lengths.insert(0, Declaration::Open(None));
    b.parameters = vec![array(&[Length(0)])];
    let d = Scale(2, Box::new(Length(1)));
    b.scope.constraints = vec![Constraint::Equal(d.clone(), d)];
    let proof = b.scope.compose(&Length(0), &Length(0), 100).unwrap();
    assert_eq!(proof.run(&[2]), Ok(()));
    assert_eq!(proof.run(&[2, i64::MAX]), Err(Stop::Limit));
    let root = b.entry_checks().unwrap();
    assert!(!root.can_stop());
    assert_eq!(root.run_entry(&[2]), Ok(()));
    assert_eq!(root.run_entry(&[]), Err(Stop::Fault(Fault::ShapeMismatch)));
    b.yields = vec![array(&[Length(0), Literal(2), Length(1)])];
    let c = b
        .bind(
            &b.parameters,
            &[array(&[Length(0), Literal(2), Literal(0)])],
        )
        .unwrap();
    assert_eq!(c.run_entry(&[i64::MAX]), Err(Stop::Limit));
}

#[test]
fn all_repeat_names_of_one_builtin_share_the_candidate() {
    let caller = two_names();
    let mut sig = producing_signature();
    sig.results = vec![ResultRule::Repeat(port(array(&[Length(0)])), Expr::Int(3))];
    let ys = [0, 1, 0].map(|k| array(&[Length(k)]));
    let check = sig.bind(&[], &ys, &[], &caller).unwrap();
    let mut rows = caller.rows().unwrap();
    rows.admit(&[], &ys, &[], &check).unwrap();
    rows.finish().unwrap();
    assert_eq!(check.fresh, [(0, 0), (0, 1)]);
    assert_eq!(check.run_entry(&[]), Ok(()));
    assert_eq!(check.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    assert!(check.run_with_fresh(&[], &[(0, 3)]).is_err());
    sig.lengths[0] = vec![Source::Fresh(Fresh::Row {
        row: 0,
        result: 1,
        path: vec![0],
    })];
    let export = sig.bind_body(&[], &ys, &[], &caller, &rows).unwrap();
    let mut outer = caller.rows().unwrap();
    outer.admit(&[], &ys, &[], &export).unwrap();
    outer.finish().unwrap();
    assert_eq!(export.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    assert!(export.run_with_fresh(&[], &[(0, 3)]).is_err());
}

#[test]
fn internal_signature_producer_precedes_its_dependent_comparisons() {
    let mut sig = producing_signature();
    let Source::Fresh(Fresh::Builtin { fault, .. }) = &mut sig.lengths[0][0] else {
        unreachable!()
    };
    *fault = Fault::IndexOutside;
    sig.results = vec![ResultRule::One(port(array(&[Add(
        Box::new(Length(0)),
        Box::new(Literal(1)),
    )])))];
    let c = sig
        .bind(&[], &[array(&[Literal(3)])], &[], &open(0))
        .unwrap();
    assert_eq!(c.run_entry(&[]), Ok(()));
    assert_eq!(c.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    assert_eq!(
        c.run_with_fresh(&[], &[(0, 3)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    assert_eq!(
        c.run_with_fresh(&[], &[(0, 4)]),
        Err(Stop::Fault(Fault::IndexOutside))
    );
}

#[test]
fn fresh_guard_precedes_sign_alias_and_product_checks() {
    let mut sig = producing_signature();
    let Source::Fresh(Fresh::Builtin { fault, .. }) = &mut sig.lengths[0][0] else {
        unreachable!()
    };
    *fault = Fault::IndexOutside;
    let caller = fresh_child(vec![]).scope;
    let c = sig.bind(&[], &[array(&[Length(0)])], &[], &caller).unwrap();
    assert!(c.can_stop());
    for n in [-1, 4, 1_i64 << 62] {
        assert_eq!(
            c.run_with_fresh(&[3], &[(0, n)]),
            Err(Stop::Fault(Fault::IndexOutside))
        );
        assert_eq!(c.run(&[n]), Err(Stop::Fault(Fault::IndexOutside)));
    }
    assert_eq!(c.run(&[3]), Ok(()));
    assert_eq!(
        c.run_with_fresh(&[3], &[(0, 2)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    sig.results = vec![ResultRule::One(port(array(&[Scale(
        2,
        Box::new(Length(0)),
    )])))];
    let c = sig
        .bind(&[], &[array(&[Literal(6)])], &[], &open(0))
        .unwrap();
    for n in [-1, 4, 1_i64 << 62] {
        assert_eq!(
            c.run_with_fresh(&[], &[(0, n)]),
            Err(Stop::Fault(Fault::IndexOutside))
        );
    }
    assert_eq!(c.run_with_fresh(&[], &[(0, 3)]), Ok(()));
}

#[test]
fn fresh_root_cannot_take_a_future_length_from_a_parameter() {
    let mut b = fresh_child(vec![Length(0)]);
    b.check_root().unwrap();
    b.parameters = b.yields.clone();
    assert_eq!(b.check_root().unwrap_err().reason, "unbound length");
    assert_eq!(
        b.bind(&b.parameters, &b.yields).unwrap_err().reason,
        "unbound length"
    );
}

#[test]
fn fresh_retry_after_empty_range_never_changes_the_definition() {
    let mut b = fresh_child(vec![]);
    b.yields = vec![array(&[])];
    b.parameters = vec![array(&[Length(0)])];
    b.scope.lengths = vec![
        Declaration::Open(None),
        Declaration::Fresh(Range {
            low: Literal(2),
            high: Some(Length(0)),
        }),
    ];
    for n in [0, 1, 2, 1, 0, 3, 0] {
        let r = b.bind(&[array(&[Literal(n)])], &b.yields);
        if n < 2 {
            assert_eq!(r.unwrap_err().reason, "empty range");
        } else {
            assert!(r.unwrap().can_stop());
        }
    }
}

fn unbound<T>(result: std::result::Result<T, Refusal>) {
    let Err(error) = result else {
        panic!("expected an unavailable length")
    };
    assert_eq!(
        (error.kind, error.reason),
        ("ShapeMismatch", "unbound length")
    );
}

#[test]
fn body_sources_cannot_reexport_a_row_or_its_alias() {
    let scope = open(2);
    let mut rows = scope.rows().unwrap();
    let outputs = [0, 1, 0].map(|k| array(&[Length(k)]));
    rows.admit(&[], &outputs, &[], &Checks::default()).unwrap();
    rows.finish().unwrap();
    let mut sig = producing_signature();
    sig.results = vec![ResultRule::Repeat(port(array(&[Length(0)])), Expr::Int(3))];
    let row_source = |row, result| {
        vec![Source::Fresh(Fresh::Row {
            row,
            result,
            path: vec![0],
        })]
    };
    for (row, result) in [(0, 0), (0, 1), (1, 0)] {
        sig.lengths[0] = row_source(row, result);
        unbound(sig.bind(&[], &outputs, &[], &scope));
        unbound(sig.bind_body(&[], &outputs, &[], &scope, &rows));
    }
    sig.results = outputs[..2]
        .iter()
        .cloned()
        .map(|t| ResultRule::One(port(t)))
        .collect();
    sig.lengths = vec![row_source(0, 0), row_source(0, 1)];
    unbound(sig.bind_body(&[], &outputs[..2], &[], &scope, &rows));
}

#[test]
fn later_open_slot_does_not_predict_the_earlier_producer() {
    let mut region = fresh_child(vec![Length(1)]);
    region.scope.lengths.push(Declaration::Open(None));
    region.bind(&[], &[array(&[Literal(5)])]).unwrap();
    let mut inner = region.clone();
    inner.yields.insert(0, array(&[Length(0)]));
    let c = Control::Call
        .check_row(
            &[],
            &inner.yields,
            std::slice::from_ref(&inner),
            None,
            &region.scope,
        )
        .unwrap();
    for expected in [None, Some(2), Some(3), Some(0)] {
        let inputs = [expected, Some(5)];
        let entry = c.entry_values(&inputs).unwrap();
        assert_eq!(entry.extent(&Length(0)), Ok(None));
        assert_eq!(entry.extent(&Length(1)), Ok(Some(5)));
        for n in [2, 3] {
            assert_eq!(
                c.return_values(&inputs, &[(0, n)]).is_ok(),
                expected.is_none_or(|x| x == n)
            );
        }
    }
    inner.parameters = vec![array(&[Length(0)])];
    unbound(inner.bind(&inner.parameters, &inner.yields));
}

#[test]
fn products_combine_prior_and_new_publications() {
    let mut b = fresh_child(vec![Length(0), Length(1)]);
    b.scope.lengths = vec![Declaration::Fresh(fresh_range(i64::MAX)); 2];
    let p = product(Length(0), Length(1));
    b.scope.constraints = vec![Constraint::Equal(p.clone(), p)];
    let c = b.entry_checks().unwrap();
    let (m, n) = (1_i64 << 32, 1_i64 << 31);
    assert_eq!(c.run(&[]), Ok(()));
    assert_eq!(c.run(&[m]), Ok(()));
    assert_eq!(c.run(&[m, n]), Err(Stop::Limit));
    assert_eq!(c.run_with_fresh(&[], &[(0, m), (1, n)]), Err(Stop::Limit));
    assert_eq!(c.run_with_fresh(&[m], &[(1, n)]), Err(Stop::Limit));
}

#[test]
fn two_body_names_of_one_producer_are_one_source() {
    let caller = two_names();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    let c = Control::Call
        .check_row(&[], &ys, &[fresh_child(vec![Length(0); 2])], None, &caller)
        .unwrap();
    let mut rows = caller.rows().unwrap();
    unbound(rows.admit(&ys, &ys, &[], &c));
    rows.admit(&[], &ys, &[], &c).unwrap();
    rows.finish().unwrap();
    let mut sig = producing_signature();
    sig.results.push(ResultRule::One(port(ys[1].clone())));
    sig.lengths = (0..2)
        .map(|result| {
            vec![Source::Fresh(Fresh::Row {
                row: 0,
                result,
                path: vec![0],
            })]
        })
        .collect();
    assert_eq!(
        sig.bind_body(&[], &ys, &[], &caller, &rows)
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
    sig.lengths[0].push(Source::Result {
        port: 0,
        path: vec![0],
    });
    assert_eq!(
        sig.bind_body(&[], &ys, &[], &caller, &rows)
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
}

#[test]
fn open_expectation_in_either_position_remains_independent() {
    let mut scope = two_names();
    scope.lengths[0] = Declaration::Open(None);
    for order in [[0, 1], [1, 0]] {
        let ys = order.map(|k| array(&[Length(k)]));
        let c = Control::Call
            .check_row(&[], &ys, &[fresh_child(vec![Length(0); 2])], None, &scope)
            .unwrap();
        assert_eq!(c.fresh, [(0, 1)]);
        for n in [3, 2, 4, 3] {
            assert_eq!(c.run_with_fresh(&[2, n], &[(0, n)]).is_ok(), n == 2);
        }
    }
}

#[test]
fn guard_sites_only_read_available_sources() {
    let mut sig = producing_signature();
    let ys = [array(&[Literal(2)])];
    let first = sig.lengths[0][0].clone();
    let mut second = first.clone();
    let Source::Fresh(Fresh::Builtin { site, range, .. }) = &mut second else {
        unreachable!()
    };
    *site = 1;
    range.high = Some(Length(0));
    sig.lengths.push(vec![second.clone()]);
    let c = sig.bind(&[], &ys, &[], &open(0)).unwrap();
    assert_eq!(c.run_with_fresh(&[], &[(1, 2), (0, 2)]), Ok(()));
    assert_eq!(
        c.run_with_fresh(&[], &[(0, 2), (1, 3)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    sig.lengths.swap(0, 1);
    unbound(sig.bind(&[], &ys, &[], &open(0)));
    sig.lengths.swap(0, 1);
    sig.lengths[1][0] = first.clone();
    unbound(sig.bind(&[], &ys, &[], &open(0)));
    sig.lengths.truncate(1);
    for invalid in 0..5 {
        let mut source = first.clone();
        let Source::Fresh(Fresh::Builtin {
            site,
            range,
            inputs,
            computation,
            ..
        }) = &mut source
        else {
            unreachable!()
        };
        match invalid {
            0 => *site = 1,
            1 => inputs.push(0),
            2 => computation.clear(),
            3 => range.high = Some(Length(0)),
            _ => range.low = Length(0),
        }
        sig.lengths[0][0] = source;
        unbound(sig.bind(&[], &ys, &[], &open(0)));
    }
}

#[test]
fn result_dependency_must_exist_on_entry_in_either_order() {
    for swap in [false, true] {
        let caller = fresh_child(vec![]).scope;
        let mut sig = producing_signature();
        sig.results.push(ResultRule::One(port(array(&[Length(1)]))));
        let result = u64::from(!swap);
        sig.lengths.push(vec![Source::Result {
            port: result,
            path: vec![0],
        }]);
        if swap {
            sig.lengths.reverse();
        }
        let ys = [array(&[Length(0)]), array(&[Length(0)])];
        let mut rows = caller.rows().unwrap();
        unbound(
            sig.bind(&[], &ys, &[], &caller)
                .and_then(|c| rows.admit(&[], &ys, &[], &c)),
        );
        unbound(rows.finish());
        let mut good = ys;
        good[result as usize] = array(&[Literal(3)]);
        let c = sig.bind(&[], &good, &[], &caller).unwrap();
        rows.admit(&[], &good, &[], &c).unwrap();
        rows.finish().unwrap();
    }
}

#[test]
fn every_shared_call_form_has_one_source_after_admission() {
    for (a, b, count) in [
        (0, 0, 1),
        (3, 3, 0),
        (0, 3, 1),
        (3, 0, 1),
        (0, 1, 2),
        (1, 0, 2),
    ] {
        let outputs = [a, b].map(|k| array(&[if k == 3 { Literal(3) } else { Length(k) }]));
        let caller = Scope {
            lengths: vec![Declaration::Fresh(fresh_range(4)); count],
            ..Default::default()
        };
        let c = Control::Call
            .check_row(
                &[],
                &outputs,
                &[fresh_child(vec![Length(0); 2])],
                None,
                &caller,
            )
            .unwrap();
        let mut rows = caller.rows().unwrap();
        rows.admit(&[], &outputs, &[], &c).unwrap();
        rows.finish().unwrap();
        assert_eq!(c.fresh.len(), count);
        assert_eq!(c.run_with_fresh(&[], &[(0, 3)]), Ok(()));
    }
}

#[test]
fn duplicate_producers_report_both_sites() {
    let caller = fresh_child(vec![]).scope;
    let mut rows = caller.rows().unwrap();
    let ys = [array(&[Length(0)])];
    let c = producing_signature().bind(&[], &ys, &[], &caller).unwrap();
    rows.admit(&[], &ys, &[], &c).unwrap();
    let e = rows.admit(&[], &ys, &[], &c).unwrap_err();
    assert_eq!(e.binder, Some(0));
    assert_eq!(e.reason, "multiple length sources");
    assert_eq!(
        e.sites,
        (0..2)
            .map(|row| Source::Fresh(Fresh::Row {
                row,
                result: 0,
                path: vec![0]
            }))
            .collect::<Vec<_>>()
    );
}

#[test]
fn fresh_signature_conflicts_distinguish_both_producers() {
    let caller = fresh_child(vec![]).scope;
    let ys = [array(&[Length(0)]), array(&[Length(0)])];
    let mut sig = producing_signature();
    let mut second = sig.lengths[0][0].clone();
    let Source::Fresh(Fresh::Builtin { site, .. }) = &mut second else {
        unreachable!()
    };
    *site = 1;
    sig.lengths.push(vec![second]);
    sig.results.push(ResultRule::One(port(array(&[Length(1)]))));
    let e = sig.bind(&[], &ys, &[], &caller).unwrap_err();
    assert_eq!((e.reason, e.binder), ("multiple length sources", Some(0)));
    assert_eq!(e.sites, sig.lengths.concat());
    let open = sig.bind(&[], &ys, &[], &open(1)).unwrap();
    assert!(open.fresh.is_empty());
    assert_eq!(open.run_with_fresh(&[2], &[(0, 2), (1, 2)]), Ok(()));
    assert_eq!(
        open.run_with_fresh(&[2], &[(0, 2), (1, 3)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
}

#[test]
fn missing_or_later_fresh_dependencies_cannot_be_used_on_entry() {
    let mut sig = producing_signature();
    sig.operands
        .push(OperandRule::One(port(array(&[Length(0)]))));
    unbound(sig.bind(
        &[array(&[Literal(3)])],
        &[array(&[Length(0)])],
        &[],
        &fresh_child(vec![]).scope,
    ));
    let mut caller = two_names();
    caller.lengths[0] = Declaration::Fresh(Range {
        low: Literal(0),
        high: Some(Length(1)),
    });
    let mut rows = caller.rows().unwrap();
    let ys = [array(&[Length(0)])];
    let c = producing_signature().bind(&[], &ys, &[], &caller).unwrap();
    unbound(rows.admit(&[], &ys, &[], &c));
    let later = [array(&[Length(1)])];
    let source = producing_signature()
        .bind(&[], &later, &[], &caller)
        .unwrap();
    rows.admit(&[], &later, &[], &source).unwrap();
    rows.admit(&[], &ys, &[], &c).unwrap();
    rows.finish().unwrap();
}

#[test]
fn switch_checks_sources_before_the_literal_index() {
    use mf_air::se3;
    let iface = Interface {
        observations: vec![Observation::Completion],
        entry: vec![],
    };
    let x = port(array(&[Literal(2)]));
    let child = se3::Region {
        parameters: vec![x.clone()],
        yields: vec![(x.clone(), se3::Input::Parameter(0))],
        interface: iface.clone(),
        ..Default::default()
    };
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    for i in [0i32, 2] {
        let mut root = se3::Region {
            parameters: vec![x.clone()],
            scope: fresh_child(vec![]).scope,
            interface: iface.clone(),
            ..Default::default()
        };
        root.parameters[0].role = Role::Input;
        root.rows.push(se3::Node {
            operation: "core.tensor/const@1".into(),
            results: vec![port(array(&[]))],
            attributes: Attributes {
                settings: vec![Some(Setting::Literal(i.to_le_bytes().to_vec()))],
                instance: None,
            },
            ..Default::default()
        });
        let out = port(array(&[Length(0)]));
        root.rows.push(se3::Node {
            operation: "core.ctrl/switch@1".into(),
            inputs: vec![se3::Input::Result(0, 0), se3::Input::Parameter(0)],
            children: vec![0, 0],
            results: vec![out.clone()],
            ..Default::default()
        });
        root.yields.push((out, se3::Input::Result(1, 0)));
        let e = se3::Program {
            regions: vec![child.clone(), root],
        }
        .encode(&[pin], &Default::default())
        .unwrap_err();

        assert_eq!((e.name, e.reason), ("ShapeMismatch", "unbound length"));
    }
}
#[test]
fn substituted_body_range_includes_unused_producers() {
    let range = Range {
        low: Literal(2),
        high: Some(Length(0)),
    };
    let scope = Scope {
        lengths: vec![Declaration::Open(None), Declaration::Fresh(range.clone())],
        ..Default::default()
    };
    let mut inner = producing_signature();
    let xs = [array(&[Length(0)])];
    let ys = [array(&[Length(1)])];
    inner.operands.push(OperandRule::One(port(xs[0].clone())));
    inner.lengths.insert(
        0,
        vec![Source::Operand {
            port: 0,
            path: vec![0],
        }],
    );
    if let Source::Fresh(Fresh::Builtin { range: r, .. }) = &mut inner.lengths[1][0] {
        *r = range;
    }
    inner.results = vec![ResultRule::One(port(ys[0].clone()))];
    let b = Boundary {
        parameters: xs.to_vec(),
        yields: ys.to_vec(),
        scope: scope.clone(),
        entry: vec![],
    };
    let mut body = b.rows().unwrap();
    let checked = inner.bind(&xs, &ys, &[], &scope).unwrap();
    body.admit(&xs, &ys, &[], &checked).unwrap();
    inner.lengths[1] = vec![Source::Fresh(Fresh::Row {
        row: 0,
        result: 0,
        path: vec![0],
    })];
    let caller = fresh_child(vec![]).scope;
    for export in [true, false] {
        if !export {
            inner.lengths.truncate(1);
            inner.results = vec![ResultRule::One(port(array(&[])))];
        }
        let results = [if export { xs[0].clone() } else { array(&[]) }];
        for n in [2, 1] {
            let result = inner.bind_body(&[array(&[Literal(n)])], &results, &[], &caller, &body);
            if n == 1 {
                assert_eq!(result.unwrap_err().reason, "empty range");
            } else {
                let checked = result.unwrap();
                if export {
                    assert_eq!(checked.run_with_fresh(&[], &[(1, 2)]), Ok(()));
                    assert_eq!(
                        checked.run_with_fresh(&[], &[(1, 1)]),
                        Err(Stop::Fault(Fault::ShapeMismatch))
                    );
                }
            }
        }
    }
}
fn sibling_scope() -> Scope {
    Scope {
        lengths: vec![
            Declaration::Fresh(fresh_range(7)),
            Declaration::Fresh(Range {
                low: Literal(0),
                high: Some(Length(0)),
            }),
        ],
        ..Default::default()
    }
}
#[test]
fn receiving_ranges_follow_guard_sites_even_in_reverse_port_order() {
    let caller = sibling_scope();
    let mut sig = producing_signature();
    let mut second = sig.lengths[0][0].clone();
    let Source::Fresh(Fresh::Builtin {
        site, range, fault, ..
    }) = &mut second
    else {
        unreachable!()
    };
    *site = 1;
    *fault = Fault::IndexOutside;
    range.high = Some(Length(0));
    sig.lengths.push(vec![second]);
    let ys = [array(&[Length(1)]), array(&[Length(0)])];
    sig.results = ys
        .iter()
        .cloned()
        .map(|t| ResultRule::One(port(t)))
        .collect();
    let checks = sig.bind(&[], &ys, &[], &caller).unwrap();
    assert_eq!(
        checks.run_with_fresh(&[], &[(0, 2), (1, 3)]),
        Err(Stop::Fault(Fault::IndexOutside))
    );
    let mut rows = caller.rows().unwrap();
    let reversed = [ys[1].clone(), ys[0].clone()];
    let backwards = sig.bind(&[], &reversed, &[], &caller).unwrap();
    unbound(rows.admit(&[], &reversed, &[], &backwards));
    rows.admit(&[], &ys, &[], &checks).unwrap();
    rows.finish().unwrap();
}
#[test]
fn a_call_can_return_dependent_length_ranges() {
    let caller = sibling_scope();
    let ys = [array(&[Length(1)]), array(&[Length(0)])];
    let child = Boundary {
        scope: caller.clone(),
        yields: ys.to_vec(),
        ..Default::default()
    };
    let checks = Control::Call
        .check_row(&[], &ys, &[child], None, &caller)
        .unwrap();
    assert_eq!(checks.run_with_fresh(&[], &[(0, 2), (1, 2)]), Ok(()));
    assert_eq!(
        checks.run_with_fresh(&[], &[(0, 2), (1, 3)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    let mut rows = caller.rows().unwrap();
    rows.admit(&[], &ys, &[], &checks).unwrap();
    rows.finish().unwrap();
}
#[test]
fn child_source_errors_retain_result_paths() {
    let child = Boundary {
        scope: two_names(),
        yields: vec![array(&[Length(0), Length(1)])],
        ..Default::default()
    };
    let result = [array(&[Length(0), Length(0)])];
    let e = Control::Call
        .check_row(&[], &result, &[child], None, &two_names())
        .unwrap_err();
    assert_eq!(e.reason, "multiple length sources");
    assert_eq!(e.binder, Some(0));
    assert_eq!(
        e.sites,
        [0, 1].map(|i| Source::Result {
            port: 0,
            path: vec![i]
        })
    );
}
#[test]
fn branch_export_reports_the_child_axis() {
    let b = fresh_child(vec![Length(0)]);
    let e = Control::Cond
        .check(
            &[tensor(DType::Bool, &[])],
            &[array(&[Literal(2)])],
            &[b.clone(), b],
            None,
        )
        .unwrap_err();
    assert_eq!(e.reason, "multiple length sources");
    assert_eq!(e.binder, Some(0));
    assert_eq!(
        e.sites,
        [Source::Result {
            port: 0,
            path: vec![0]
        }]
    );
}
#[test]
fn receiving_ranges_cannot_reverse_child_dependencies_or_read_aliases() {
    let caller = sibling_scope();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    for k in [0, 1] {
        let child = Boundary {
            scope: caller.clone(),
            yields: vec![ys[1].clone(), ys[k].clone()],
            ..Default::default()
        };
        let c = Control::Call
            .check_row(&[], &ys, &[child], None, &caller)
            .unwrap();
        unbound(caller.rows().unwrap().admit(&[], &ys, &[], &c));
    }
}

fn wrapper(inputs: &[Type], outputs: &[Type], exports: usize) -> Signature {
    let mut sig = signature();
    sig.operands = inputs
        .iter()
        .cloned()
        .map(|ty| OperandRule::One(port(ty)))
        .collect();
    sig.results = outputs
        .iter()
        .cloned()
        .map(|ty| ResultRule::One(port(ty)))
        .collect();
    if !inputs.is_empty() {
        sig.lengths.push(vec![Source::Operand {
            port: 0,
            path: vec![0],
        }]);
    }
    for i in 0..exports {
        sig.lengths.push(vec![Source::Fresh(Fresh::Row {
            row: 0,
            result: i as u64,
            path: vec![0],
        })]);
    }
    sig
}
fn at_least_two(k: u64) -> Range {
    Range {
        low: Literal(2),
        high: Some(Length(k)),
    }
}

#[test]
fn body_parameter_numbers_are_independent_of_signature_numbers() {
    let b = Boundary {
        parameters: vec![array(&[Length(0), Length(1)])],
        yields: vec![array(&[Length(2)])],
        scope: Scope {
            lengths: vec![
                Declaration::Open(None),
                Declaration::Open(None),
                Declaration::Fresh(at_least_two(1)),
            ],
            constraints: vec![],
        },
        entry: vec![],
    };
    let mut rows = b.rows().unwrap();
    let c = producing_signature()
        .bind(&[], &b.yields, &[], &b.scope)
        .unwrap();
    rows.admit(&[], &b.yields, &[], &c).unwrap();
    let sig = wrapper(&[array(&[Length(0), Length(0)])], &[array(&[Length(1)])], 1);
    let ys = [array(&[Length(0)])];
    for n in [1, 2] {
        let args = [array(&[Literal(n), Literal(n)])];
        let checked = sig.bind_body(&args, &ys, &[], &two_names(), &rows);
        if n == 1 {
            assert_eq!(checked.unwrap_err().reason, "empty range");
        } else {
            let c = checked.unwrap();
            assert_eq!(c.run_with_fresh(&[], &[(1, 2)]), Ok(()));
            assert_eq!(
                c.run_with_fresh(&[], &[(1, 3)]),
                Err(Stop::Fault(Fault::ShapeMismatch))
            );
        }
    }
}

#[test]
fn private_child_ranges_survive_a_body_even_on_an_unselected_arm() {
    let xs = [array(&[Length(0)])];
    let child = Boundary {
        parameters: xs.to_vec(),
        yields: xs.to_vec(),
        scope: Scope {
            lengths: vec![Declaration::Open(None), Declaration::Fresh(at_least_two(0))],
            constraints: vec![],
        },
        entry: vec![],
    };
    let simple = Boundary {
        scope: open(1),
        parameters: xs.to_vec(),
        yields: xs.to_vec(),
        entry: vec![],
    };
    let caller = open(1);
    let sig = wrapper(&xs, &xs, 0);
    let predicate = Boundary {
        yields: vec![tensor(DType::Bool, &[])],
        ..simple.clone()
    };
    let empty = [array(&[Literal(0), Length(0)])];
    for (control, args, results, children) in [
        (Control::Call, xs.to_vec(), &xs, vec![child.clone()]),
        (
            Control::Cond,
            vec![tensor(DType::Bool, &[]), xs[0].clone()],
            &xs,
            vec![simple.clone(), child.clone()],
        ),
        (
            Control::Switch,
            vec![tensor(DType::I32, &[]), xs[0].clone()],
            &xs,
            vec![simple.clone(), child.clone()],
        ),
        (
            Control::While {
                carries: 1,
                maximum: Some(1),
            },
            xs.to_vec(),
            &xs,
            vec![predicate, child.clone()],
        ),
        (
            Control::Map { sliced: 1, axis: 0 },
            empty.to_vec(),
            &empty,
            vec![child.clone()],
        ),
        (
            Control::Scan {
                carries: 0,
                sequences: 1,
                axis: 0,
                reverse: false,
            },
            empty.to_vec(),
            &empty,
            vec![child],
        ),
    ] {
        let literal = (control == Control::Switch).then_some(0);
        let c = control
            .check_row(&args, results, &children, literal, &caller)
            .unwrap();
        let mut rows = simple.rows().unwrap();
        rows.admit(&args, results, &[], &c).unwrap();
        for n in [2, 1] {
            let actual = [array(&[Literal(n)])];
            let result = sig.bind_body(&actual, &actual, &[], &open(0), &rows);
            if n == 1 {
                assert_eq!(result.unwrap_err().reason, "empty range")
            } else {
                result.unwrap();
            }
        }
    }
}

#[test]
fn two_body_exports_keep_the_producers_own_range() {
    let sc = Scope {
        lengths: vec![Declaration::Open(None), Declaration::Fresh(fresh_range(10))],
        constraints: vec![],
    };
    let xs = [array(&[Length(0)])];
    let ys = [array(&[Length(1)])];
    let sig = wrapper(&xs, &ys, 1);
    let mut builtin = sig.clone();
    builtin.lengths[1] = vec![Source::Fresh(Fresh::Builtin {
        computation: "count".into(),
        inputs: vec![0],
        range: at_least_two(0),
        fault: Fault::IndexOutside,
        guard: Guard::WithinRange,
        site: 0,
    })];
    let b = Boundary {
        parameters: xs.to_vec(),
        yields: ys.to_vec(),
        scope: sc.clone(),
        entry: vec![],
    };
    let mut rows = b.rows().unwrap();
    rows.admit(&xs, &ys, &[], &builtin.bind(&xs, &ys, &[], &sc).unwrap())
        .unwrap();
    let mut level = b.rows().unwrap();
    level
        .admit(
            &xs,
            &ys,
            &[],
            &sig.bind_body(&xs, &ys, &[], &sc, &rows).unwrap(),
        )
        .unwrap();
    let arg = [array(&[Literal(1)])];
    for body in [&rows, &level] {
        assert_eq!(
            sig.bind_body(&arg, &xs, &[], &two_names(), body)
                .unwrap_err()
                .reason,
            "empty range"
        );
    }
    let c = sig
        .bind_body(&[array(&[Literal(2)])], &xs, &[], &two_names(), &level)
        .unwrap();
    assert_eq!(
        c.run_with_fresh(&[], &[(1, 1)]),
        Err(Stop::Fault(Fault::IndexOutside))
    );
}

#[test]
fn explicit_returns_keep_named_faults_in_guard_site_order() {
    let scope = two_names();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    let sig = wrapper(&[], &ys, 2);
    let mut builtin = sig.clone();
    for (k, fault) in [Fault::IndexOutside, Fault::NotExact]
        .into_iter()
        .enumerate()
    {
        builtin.lengths[k] = vec![Source::Fresh(Fresh::Builtin {
            computation: "count".into(),
            inputs: vec![],
            range: Range {
                low: Literal(2),
                high: Some(Literal(2)),
            },
            guard: Guard::WithinRange,
            fault,
            site: 1 - k as u64,
        })];
    }
    let mut rows = scope.rows().unwrap();
    let c = builtin.bind(&[], &ys, &[], &scope).unwrap();
    rows.admit(&[], &ys, &[], &c).unwrap();
    let out = sig.bind_body(&[], &ys, &[], &scope, &rows).unwrap();
    for (a, b) in [(2, 2), (1, 2), (1, 1), (-1, -1), (2, 3)] {
        let values = [(0, a), (1, b)];
        assert_eq!(
            out.run_with_fresh(&[], &values),
            c.run_with_fresh(&[], &values)
        );
    }
}
#[test]
fn a_wrapper_cannot_order_independent_call_results() {
    let sc = two_names();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    let child = Boundary {
        yields: ys.to_vec(),
        scope: sc.clone(),
        ..Default::default()
    };
    let check = Control::Call
        .check_row(&[], &ys, &[child], None, &sc)
        .unwrap();
    let mut rows = sc.rows().unwrap();
    rows.admit(&[], &ys, &[], &check).unwrap();
    let sig = wrapper(&[], &ys, 2);
    for reverse in [false, true] {
        let mut scope = sibling_scope();
        if reverse {
            scope.lengths = vec![
                Declaration::Fresh(Range {
                    low: Literal(0),
                    high: Some(Length(1)),
                }),
                Declaration::Fresh(fresh_range(4)),
            ];
        }
        let c = sig.bind_body(&[], &ys, &[], &scope, &rows).unwrap();
        let mut outer = scope.rows().unwrap();
        outer.admit(&[], &ys, &[], &c).unwrap();
        outer.finish().unwrap();
        assert_eq!(c.run_with_fresh(&[], &[(0, 2), (1, 2)]), Ok(()));
    }
}

#[test]
fn a_call_keeps_the_body_guard_and_its_site_edges() {
    let scope = two_names();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    let b = Boundary {
        scope: scope.clone(),
        yields: ys.to_vec(),
        ..Default::default()
    };
    let mut inner = wrapper(&[], &ys, 2);
    for k in 0..2 {
        inner.lengths[k] = vec![Source::Fresh(Fresh::Builtin {
            computation: "count".into(),
            inputs: vec![],
            range: Range {
                low: Literal(2),
                high: Some(Literal(2)),
            },
            guard: Guard::WithinRange,
            fault: if k == 0 {
                Fault::NotExact
            } else {
                Fault::IndexOutside
            },
            site: 1 - k as u64,
        })];
    }
    let mut child = b.rows().unwrap();
    let original = inner.bind(&[], &ys, &[], &scope).unwrap();
    child.admit(&[], &ys, &[], &original).unwrap();
    child.finish().unwrap();
    let checked = Control::Call
        .check_row_with_sources(&[], &ys, &[&child], None, &scope)
        .unwrap();
    assert_eq!(
        checked.run_with_fresh(&[], &[(0, 1), (1, 1)]),
        Err(Stop::Fault(Fault::IndexOutside))
    );
    let mut body = b.rows().unwrap();
    body.admit(&[], &ys, &[], &checked).unwrap();
    let sig = wrapper(&[], &ys, 2);
    let via = sig.bind_body(&[], &ys, &[], &scope, &body).unwrap();
    for pair in [[(0, 1), (1, 1)], [(0, 1), (1, 2)], [(0, 2), (1, 2)]] {
        assert_eq!(
            via.run_with_fresh(&[], &pair),
            original.run_with_fresh(&[], &pair)
        );
    }
    // The declared sites require 1 before 0. An outer dependency in the
    // other direction contradicts that order even after two exports.
    let reverse = sibling_scope();
    let wrong = sig.bind_body(&[], &ys, &[], &reverse, &body).unwrap();
    unbound(reverse.rows().unwrap().admit(&[], &ys, &[], &wrong));
}
#[test]
fn a_body_open_range_needs_a_real_port() {
    let b = Boundary {
        parameters: vec![array(&[Length(0)])],
        scope: Scope {
            lengths: vec![Declaration::Open(None), Declaration::Fresh(at_least_two(0))],
            constraints: vec![],
        },
        yields: vec![array(&[Length(1)])],
        entry: vec![],
    };
    let mut body = b.rows().unwrap();
    let c = producing_signature()
        .bind(&[], &b.yields, &[], &b.scope)
        .unwrap();
    body.admit(&[], &b.yields, &[], &c).unwrap();
    let ys = [array(&[Length(0)])];
    unbound(wrapper(&[], &ys, 1).bind_body(&[], &ys, &[], &two_names(), &body));
}

#[test]
fn a_checked_call_keeps_one_producer_for_two_receiving_names() {
    let scope = two_names();
    let ys = [array(&[Length(0)]), array(&[Length(1)])];
    let b = Boundary {
        scope: scope.clone(),
        yields: ys.to_vec(),
        ..Default::default()
    };
    let mut inner = producing_signature();
    inner.results.push(inner.results[0].clone());
    let mut child = b.rows().unwrap();
    child
        .admit(&[], &ys, &[], &inner.bind(&[], &ys, &[], &scope).unwrap())
        .unwrap();
    let c = Control::Call
        .check_row_with_sources(&[], &ys, &[&child], None, &scope)
        .unwrap();
    assert_eq!(
        c.run_with_fresh(&[], &[(0, 1), (1, 2)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    assert_eq!(c.run_with_fresh(&[], &[(0, 2), (1, 2)]), Ok(()));
    assert_eq!(c.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    assert_eq!(c.run_with_fresh(&[], &[(1, 2)]), Ok(()));
    assert_eq!(
        c.run_with_fresh(&[], &[(1, 3)]),
        Err(Stop::Fault(Fault::ShapeMismatch))
    );
    let same = [ys[0].clone(), ys[0].clone()];
    let shared = Control::Call
        .check_row_with_sources(&[], &same, &[&child], None, &scope)
        .unwrap();
    assert_eq!(shared.fresh, [(0, 0)]);
    assert_eq!(shared.run_with_fresh(&[], &[(0, 2)]), Ok(()));
    let mut body = b.rows().unwrap();
    body.admit(&[], &ys, &[], &c).unwrap();
    assert_eq!(
        wrapper(&[], &ys, 2)
            .bind_body(&[], &ys, &[], &scope, &body)
            .unwrap_err()
            .reason,
        "multiple length sources"
    );
}

#[test]
fn body_open_ranges_can_read_the_first_bare_yield() {
    let b = Boundary {
        yields: vec![array(&[Length(1)]), array(&[Length(0)])],
        scope: Scope {
            lengths: vec![Declaration::Fresh(at_least_two(1)), Declaration::Open(None)],
            constraints: vec![],
        },
        ..Default::default()
    };
    let mut rows = b.rows().unwrap();
    let result = &b.yields[1..];
    let c = producing_signature()
        .bind(&[], result, &[], &b.scope)
        .unwrap();
    rows.admit(&[], result, &[], &c).unwrap();
    let mut sig = wrapper(&[], &[array(&[Length(0)]), array(&[Length(1)])], 1);
    sig.lengths.insert(
        0,
        vec![Source::Result {
            port: 0,
            path: vec![0],
        }],
    );
    for n in [2, 1] {
        let ys = [array(&[Literal(n)]), array(&[Length(0)])];
        let bound = sig.bind_body(&[], &ys, &[], &two_names(), &rows);
        if n == 1 {
            assert_eq!(bound.unwrap_err().reason, "empty range");
        } else {
            assert_eq!(bound.unwrap().run_with_fresh(&[], &[(1, 2)]), Ok(()));
        }
    }
}

// Two private producers, with the shared one guarded first. Give sibling
// children different aliases so using the first child's ledger twice fails.
fn private_producers(b: &Boundary, shared: u64) -> RowSources<'_> {
    let mut sig = signature();
    for k in 0..2 {
        let first = k == shared;
        sig.lengths.push(vec![Source::Fresh(Fresh::Builtin {
            computation: "count".into(),
            inputs: vec![],
            range: Range {
                low: Literal(2),
                high: Some(Literal(4)),
            },
            guard: Guard::WithinRange,
            fault: if first {
                Fault::IndexOutside
            } else {
                Fault::NotExact
            },
            site: if first { 0 } else { 1 },
        })]);
    }
    sig.results = [0, shared, 1]
        .map(|k| ResultRule::One(port(array(&[Length(k)]))))
        .to_vec();
    let names = [0, 1, 2].map(|k| array(&[Length(k)]));
    let mut rows = b.rows().unwrap();
    let checked = sig.bind(&[], &names, &[], &b.scope).unwrap();
    rows.admit(&[], &names, &[], &checked).unwrap();
    rows
}

#[test]
fn private_aliases_keep_equality_and_guard_order_in_every_child() {
    let scalar = array(&[]);
    let boolean = tensor(DType::Bool, &[]);
    let sliced = array(&[Literal(2)]);
    let b = Boundary {
        parameters: vec![scalar.clone()],
        yields: vec![scalar.clone()],
        scope: Scope {
            lengths: vec![Declaration::Fresh(fresh_range(10)); 3],
            constraints: vec![],
        },
        entry: vec![],
    };
    let pred = Boundary {
        yields: vec![boolean.clone()],
        ..b.clone()
    };
    let first = private_producers(&b, 1);
    let second = private_producers(&b, 0);
    let test = private_producers(&pred, 1);
    let mut failures = vec![];
    for (op, args, result, children) in [
        (Control::Call, vec![scalar.clone()], &scalar, vec![&first]),
        (
            Control::Cond,
            vec![boolean, scalar.clone()],
            &scalar,
            vec![&first, &second],
        ),
        (
            Control::Switch,
            vec![scalar.clone(), scalar.clone()],
            &scalar,
            vec![&first, &second],
        ),
        (
            Control::While {
                carries: 1,
                maximum: Some(2),
            },
            vec![scalar.clone()],
            &scalar,
            vec![&test, &second],
        ),
        (
            Control::Map { sliced: 1, axis: 0 },
            vec![sliced.clone()],
            &sliced,
            vec![&first],
        ),
        (
            Control::Scan {
                carries: 0,
                sequences: 1,
                axis: 0,
                reverse: false,
            },
            vec![sliced.clone()],
            &sliced,
            vec![&first],
        ),
    ] {
        let c = op
            .check_row_with_sources(
                &args,
                std::slice::from_ref(result),
                &children,
                None,
                &open(0),
            )
            .unwrap();
        assert_eq!(c.children.len(), children.len());
        for (i, child) in c.children.iter().enumerate() {
            let (source, alias, other) = if i == 0 { (1, 2, 0) } else { (0, 1, 2) };
            let outside = Err(Stop::Fault(Fault::IndexOutside));
            for (case, values, expected) in [
                (
                    "conflict",
                    vec![(source, 2), (alias, 3), (other, 2)],
                    Err(Stop::Fault(Fault::ShapeMismatch)),
                ),
                ("alias guard", vec![(alias, 1), (other, 2)], outside),
                ("guard order", vec![(other, 1), (alias, 1)], outside),
                (
                    "second guard",
                    vec![(alias, 2), (other, 1)],
                    Err(Stop::Fault(Fault::NotExact)),
                ),
                ("alias only", vec![(alias, 2), (other, 3)], Ok(())),
                (
                    "agreement",
                    vec![(source, 2), (alias, 2), (other, 3)],
                    Ok(()),
                ),
            ] {
                let actual = child.run_with_fresh(&[], &values);
                if actual != expected {
                    failures.push(format!(
                        "{op:?} child {i} {case}: got {actual:?}, expected {expected:?}"
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn two_prefix_calls_cannot_supply_one_fresh_result_length() {
    let arg = tensor(DType::I32, &[]);
    let vector = tensor(DType::I32, &[Length(0)]);
    let child = Boundary {
        parameters: vec![arg.clone()],
        yields: vec![vector.clone()],
        ..fresh_child(vec![])
    };
    let caller = child.scope.clone();
    let mut rows = caller.rows().unwrap();
    let args = [arg];
    let results = [vector];
    let call = || {
        Control::Call
            .check_row(&args, &results, std::slice::from_ref(&child), None, &caller)
            .unwrap()
    };
    rows.admit(&args, &results, &[], &call()).unwrap();
    let e = rows.admit(&args, &results, &[], &call()).unwrap_err();
    assert_eq!(
        (e.kind, e.reason),
        ("ShapeMismatch", "multiple length sources")
    );
    assert_eq!(e.binder, Some(0));
    assert_eq!(
        e.sites,
        (0..2)
            .map(|row| Source::Fresh(Fresh::Row {
                row,
                result: 0,
                path: vec![0]
            }))
            .collect::<Vec<_>>()
    );
}
