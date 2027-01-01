use mf_air::inspection::v3_types::{
    Axis, AxisRole, Boundary, Control, DType, Dim, Element as E, Precision, Type as Port,
};
use mf_reference::{Element, Error, Number, Tensor, Type, v3::*};
fn ints(shape: &[usize], data: &[i128]) -> Tensor {
    Tensor {
        ty: Type::Array(Element::I32, shape.to_vec()),
        data: data.iter().copied().map(Number::Int).collect(),
    }
}
fn ty(dims: &[i64]) -> Port {
    Port::Tensor(
        Precision {
            element: E::Concrete(DType::I32),
            floor: None,
            unit: None,
        },
        dims.iter()
            .map(|&n| Axis {
                dim: Dim::Literal(n),
                role: AxisRole::None,
            })
            .collect(),
    )
}
fn child(parameters: Vec<Port>, yields: Vec<Port>) -> Boundary {
    Boundary {
        parameters,
        yields,
        ..Default::default()
    }
}
#[test]
fn multi_sequence_reverse_keeps_positions_and_axis() {
    let args = [
        ints(&[2, 3], &[1, 2, 3, 4, 5, 6]),
        ints(&[2, 3], &[10, 20, 30, 40, 50, 60]),
    ];
    let scan = Control::Scan {
        carries: 0,
        sequences: 2,
        axis: 1,
        reverse: true,
    };
    let mut visits = vec![];
    let result = run_control(
        scan,
        &args,
        std::slice::from_ref(&args[0].ty),
        &[child(vec![ty(&[2]); 2], vec![ty(&[2])])],
        |_, j, items| {
            visits.push(j);
            Ok(vec![arithmetic("add", Element::I32, items)?])
        },
    )
    .unwrap();
    assert_eq!(visits, [2, 1, 0]);
    assert_eq!(
        result[0].data,
        ints(&[2, 3], &[11, 22, 33, 44, 55, 66]).data
    );
}
#[test]
fn map_faults_stop_at_first_lane_and_zero_visits_skip_child() {
    let map = Control::Map { sliced: 1, axis: 0 };
    let mut visits = vec![];
    let body = child(vec![ty(&[])], vec![ty(&[])]);
    for xs in [ints(&[0], &[]), ints(&[3], &[1, -1, 2])] {
        let result = run_control(
            map,
            std::slice::from_ref(&xs),
            std::slice::from_ref(&xs.ty),
            std::slice::from_ref(&body),
            |_, i, args| {
                visits.push(i);
                prefix(&ints(&[1], &[2]), &args[0])?;
                Ok(args.to_vec())
            },
        );
        if xs.data.is_empty() {
            assert!(result.unwrap()[0].data.is_empty());
            assert!(visits.is_empty());
        } else {
            assert_eq!(result.unwrap_err(), Error::ShapeMismatch);
            assert_eq!(visits, [0, 1]);
        }
    }
}
#[test]
fn dynamic_switch_never_clamps_or_rounds() {
    let children = vec![child(vec![], vec![ty(&[])]); 2];
    for n in [-1, 0, 1, 2, i128::from(u64::MAX)] {
        let mut visits = vec![];
        let mut input = ints(&[], &[n]);
        if n > 2 {
            input.ty = Type::Array(Element::U64, vec![]);
        }
        let result = run_control(
            Control::Switch,
            &[input],
            &[Type::Array(Element::I32, vec![])],
            &children,
            |i, _, _| {
                visits.push(i);
                Ok(vec![ints(&[], &[i as i128])])
            },
        );
        if (0..2).contains(&n) {
            assert_eq!(visits, [n as usize]);
            assert_eq!(result.unwrap()[0].data[0], Number::Int(n));
        } else {
            assert_eq!(result.unwrap_err(), Error::SwitchIndexOutside);
            assert!(visits.is_empty());
        }
    }
}
#[test]
fn source_variants_and_ordered_faults() {
    let x = ints(&[3], &[8, 5, 3]);
    for n in [0, 2, 3] {
        assert_eq!(prefix(&x, &ints(&[], &[n])).unwrap().data.len(), n as usize);
        assert_eq!(positions(n as i64).unwrap().data.len(), n as usize);
    }
    for n in [-1, 4] {
        assert_eq!(
            prefix(&x, &ints(&[], &[n])).unwrap_err(),
            Error::ShapeMismatch
        );
    }
    let max = i128::from(i32::MAX);
    for (op, args) in [
        ("add", vec![max, 1]),
        ("sub", vec![-max - 1, 1]),
        ("mul", vec![max, 2]),
        ("neg", vec![-max - 1]),
        ("square", vec![max]),
        ("convert", vec![256]),
    ] {
        let args = args
            .into_iter()
            .map(|x| ints(&[], &[x]))
            .collect::<Vec<_>>();
        let (dst, err) = if op == "convert" {
            (Element::U8, Error::NotExact)
        } else {
            (Element::I32, Error::IntegerOverflow)
        };
        assert_eq!(arithmetic(op, dst, &args).unwrap_err(), err);
    }
}

#[test]
fn first_fault_and_prefix_are_in_source_order() {
    for overflow_first in [true, false] {
        let mut events = vec![];
        let mut run = || {
            events.push(0);
            for overflow in [overflow_first, !overflow_first] {
                if overflow {
                    arithmetic("square", Element::I32, &[ints(&[], &[50000])])?;
                } else {
                    prefix(&ints(&[0], &[]), &ints(&[], &[1]))?;
                }
            }
            events.push(1);
            Ok::<_, Error>(())
        };
        assert_eq!(
            run().unwrap_err(),
            if overflow_first {
                Error::IntegerOverflow
            } else {
                Error::ShapeMismatch
            }
        );
        assert_eq!(events, [0]);
    }
}

#[test]
fn zero_rounds_preserve_carry_even_with_empty_slices() {
    let scan = Control::Scan {
        carries: 1,
        sequences: 1,
        axis: 1,
        reverse: true,
    };
    let args = [ints(&[], &[8]), ints(&[4, 0, 2], &[])];
    let ys = run_control(
        scan,
        &args,
        &[args[0].ty.clone(), args[1].ty.clone()],
        &[child(
            vec![ty(&[]), ty(&[4, 2])],
            vec![ty(&[]), ty(&[4, 2])],
        )],
        |_, _, _| panic!("zero visits"),
    )
    .unwrap();
    assert_eq!(ys[0].data, args[0].data);
    assert_eq!(ys[1].data.len(), 0);
}
#[test]
fn axis_views_and_extent() {
    let x = ints(&[2, 3, 4], &(0..24).collect::<Vec<_>>());
    let y = roll(&x, 1, 1).unwrap();
    assert_eq!(y.data[0], Number::Int(4));
    assert_eq!(y.data[11], Number::Int(3));
    assert_eq!(y.data[12], Number::Int(16));
    assert_eq!(
        extent(&Dim::Length(0), &[0]).unwrap().data[0],
        Number::Int(0)
    );
    assert_eq!(roll(&x, 3, 0).unwrap_err(), Error::AxisMissing);
    assert_eq!(roll(&x, 1, 8388608).unwrap_err(), Error::SettingInvalid);
    let f = Tensor::floats(vec![2, 2], [1., 4., 5., 2.]);
    assert_eq!(
        &*reduce_max(&f, &[0]).unwrap().data,
        &[Number::Float(5.), Number::Float(4.)]
    );
    assert_eq!(reduce_max(&f, &[1, 1]).unwrap_err(), Error::AxisRepeated);
    assert_eq!(reduce_max(&f, &[2]).unwrap_err(), Error::AxisMissing);
}
#[test]
fn rows_cross_lengths_and_reachability() {
    use mf_air::inspection::v3_types::{Dim::*, elementwise};
    let mut cells = 0;
    for op in [
        "add",
        "sub",
        "mul",
        "neg",
        "square",
        "convert",
        "roll",
        "reduce_max",
    ] {
        let empty = matches!(op, "roll" | "reduce_max");
        let width = if empty { 0 } else { 1 };
        let closed = Literal(width);
        for (x, y) in [
            (closed.clone(), closed.clone()),
            (Length(0), closed),
            (Length(0), Length(0)),
            (Length(0), Length(1)),
        ] {
            let port = |d| {
                let mut t = ty(&[width]);
                if let Port::Tensor(p, axes) = &mut t {
                    if op == "reduce_max" {
                        p.element = E::Concrete(DType::F64)
                    }
                    axes[0].dim = d;
                }
                t
            };
            let checks = elementwise(&[port(x.clone()), port(y.clone())]).unwrap();
            assert_eq!(checks.can_stop(), x != y);
            assert!(checks.run(&[width, width]).is_ok());
            if x != y {
                assert_eq!(
                    checks.run(&[2, 3]),
                    Err(mf_air::inspection::v3_types::Stop::Fault(
                        mf_air::inspection::v3_types::Fault::ShapeMismatch
                    ))
                );
            }
            let eval = || {
                checks
                    .run(&[width, width])
                    .map_err(|_| Error::ShapeMismatch)?;
                if op == "roll" {
                    return roll(&ints(&[0], &[]), 0, 0);
                }
                if op == "reduce_max" {
                    return reduce_max(&Tensor::floats(vec![0], []), &[0]);
                }
                let max = i128::from(i32::MAX);
                let mut args = vec![ints(
                    &[1],
                    &[if matches!(op, "neg" | "sub") {
                        -max - 1
                    } else {
                        max
                    }],
                )];
                if matches!(op, "add" | "sub" | "mul") {
                    args.push(ints(&[1], &[2]))
                }
                arithmetic(
                    op,
                    if op == "convert" {
                        Element::I8
                    } else {
                        Element::I32
                    },
                    &args,
                )
            };
            for context in ["used", "unused", "unselected", "child"] {
                let result = match context {
                    "used" => eval().map(|x| vec![x]),
                    "unused" => eval().map(|_| vec![]),
                    "child" => run_control(
                        Control::Call,
                        &[],
                        &[Type::Array(Element::I32, vec![])],
                        &[child(vec![], vec![ty(&[])])],
                        |_, _, _| eval().map(|x| vec![x]),
                    ),
                    _ => run_control(
                        Control::Switch,
                        &[ints(&[], &[1])],
                        &[Type::Array(Element::I32, vec![])],
                        &[child(vec![], vec![ty(&[])]), child(vec![], vec![ty(&[])])],
                        |i, _, _| {
                            if i == 0 {
                                eval().map(|x| vec![x])
                            } else {
                                Ok(vec![ints(&[], &[3])])
                            }
                        },
                    ),
                };
                if context == "unselected" {
                    assert_eq!(result.unwrap()[0].data[0], Number::Int(3));
                } else {
                    assert_eq!(
                        result.unwrap_err(),
                        if empty {
                            Error::EmptyAxis
                        } else if op == "convert" {
                            Error::NotExact
                        } else {
                            Error::IntegerOverflow
                        }
                    );
                }
                cells += 1;
            }
        }
    }
    assert_eq!(cells, 128);
}

#[test]
fn only_a_selected_child_checks_its_entry_guards() {
    use mf_air::inspection::v3_types::{Constraint, Length, Scope};
    let mut seq = ty(&[2]);
    if let Port::Tensor(_, xs) = &mut seq {
        xs[0].dim = Dim::Length(0);
    }
    let mut first = child(vec![seq.clone()], vec![seq.clone()]);
    first.scope = Scope {
        lengths: vec![Length::Open(None)],
        constraints: vec![],
    };
    let mut second = first.clone();
    second.entry.push(Constraint::Divisible(Dim::Length(0), 3));
    let branches = [first, second];
    let inputs = [ty(&[]), seq.clone()];
    let outputs = [seq];
    let control = TypedControl {
        op: Control::Switch,
        inputs: &inputs,
        outputs: &outputs,
        children: &branches,
    };
    for index in [0, 1] {
        let mut visits = 0;
        let result = control.run(
            &[ints(&[], &[index]), ints(&[2], &[3, 6])],
            &[Type::Array(Element::I32, vec![2])],
            &[2],
            |_, _, xs| {
                visits += 1;
                Ok(xs.to_vec())
            },
        );
        if index == 0 {
            assert!(result.is_ok());
            assert_eq!(visits, 1);
        } else {
            assert_eq!(result.unwrap_err(), Error::ShapeMismatch);
            assert_eq!(visits, 0);
        }
    }
}

#[test]
fn an_empty_tensor_can_exceed_the_product_limit() {
    let shape = vec![0, 65536, 65536, 65536, 65536];
    let a = ints(&shape, &[]);
    let t = ty(&[0, 65536, 65536, 65536, 65536]);
    let result = run_control(
        Control::Call,
        std::slice::from_ref(&a),
        std::slice::from_ref(&a.ty),
        &[child(vec![t.clone()], vec![t])],
        |_, _, _| panic!("over limit"),
    );
    assert_eq!(result.unwrap_err(), Error::Budget);
}

#[test]
fn test_runs_before_the_loop_limit_and_the_body() {
    let mut boolean = ty(&[]);
    if let Port::Tensor(p, _) = &mut boolean {
        p.element = E::Concrete(DType::Bool);
    }
    let children = [
        child(vec![ty(&[])], vec![boolean]),
        child(vec![ty(&[])], vec![ty(&[])]),
    ];
    for stop in [None, Some(0), Some(2)] {
        let mut seen = vec![];
        let answer = run_control(
            Control::While {
                carries: 1,
                maximum: Some(2),
            },
            &[ints(&[], &[0])],
            &[Type::Array(Element::I32, vec![])],
            &children,
            |i, j, frame| {
                seen.push((i, j));
                assert_eq!(frame[0].data[0], Number::Int(j as i128));
                if i == 0 {
                    let mut t = ints(&[], &[i128::from(stop != Some(j))]);
                    t.ty = Type::Array(Element::Bool, vec![]);
                    Ok(vec![t])
                } else {
                    Ok(vec![ints(&[], &[j as i128 + 1])])
                }
            },
        );
        if let Some(n) = stop {
            assert_eq!(answer.unwrap()[0].data[0], Number::Int(n as i128));
        } else {
            assert_eq!(answer.unwrap_err(), Error::LoopBoundExceeded);
        }
        if stop == Some(0) {
            assert_eq!(seen, [(0, 0)]);
        } else {
            assert_eq!(seen, [(0, 0), (1, 0), (0, 1), (1, 1), (0, 2)]);
        }
    }
}

#[test]
fn prefix_runs_for_unused_results_at_the_first_failing_visit() {
    let x = ints(&[3], &[8, 5, 3]);
    let mut seen = vec![];
    let result = run_control(
        Control::Map { sliced: 1, axis: 0 },
        &[ints(&[4], &[2, 0, 4, -1]), x.clone()],
        &[Type::Array(Element::I32, vec![4])],
        &[child(vec![ty(&[]), ty(&[3])], vec![ty(&[])])],
        |_, j, frame| {
            seen.push(j);
            prefix(&frame[1], &frame[0])?;
            Ok(vec![frame[0].clone()])
        },
    );
    assert_eq!(result.unwrap_err(), Error::ShapeMismatch);
    assert_eq!(seen, [0, 1, 2]);
    let ys = run_control(
        Control::Call,
        &[x, ints(&[], &[2])],
        &[Type::Array(Element::I32, vec![2])],
        &[child(vec![ty(&[3]), ty(&[])], vec![ty(&[2])])],
        |_, _, frame| Ok(vec![prefix(&frame[0], &frame[1])?]),
    )
    .unwrap();
    assert_eq!(&*ys[0].data, &[Number::Int(8), Number::Int(5)]);
}

#[test]
fn direct_tensor_operations_recheck_zero_shapes() {
    let shape = [0, 65536, 65536, 65536, 65536];
    let a = ints(&shape, &[]);
    let b = Tensor::floats(shape.to_vec(), []);
    for result in [
        arithmetic("neg", Element::I32, std::slice::from_ref(&a)),
        roll(&a, 1, 0),
        reduce_max(&b, &[1]),
    ] {
        assert_eq!(result.unwrap_err(), Error::Budget);
    }
}
#[test]
fn zero_visits_do_not_remove_the_cut_axis_from_product_checks() {
    let mut seq = ty(&[0, 2]);
    if let Port::Tensor(_, axes) = &mut seq {
        axes[0].dim = Dim::Scale(0, Box::new(Dim::Length(0)));
    }
    let ports = [seq];
    let op = TypedControl {
        op: Control::Map { sliced: 1, axis: 0 },
        inputs: &ports,
        outputs: &ports,
        children: &[child(vec![ty(&[2])], vec![ty(&[2])])],
    };
    let a = ints(&[0, 2], &[]);
    assert_eq!(
        op.run(
            std::slice::from_ref(&a),
            std::slice::from_ref(&a.ty),
            &[i64::MAX],
            |_, _, _| panic!("empty")
        )
        .unwrap_err(),
        Error::Budget
    );
}

fn vector(d: Dim) -> Port {
    let mut v = ty(&[1]);
    if let Port::Tensor(_, axes) = &mut v {
        axes[0].dim = d;
    }
    v
}
fn range(high: i64) -> mf_air::inspection::v3_types::Range {
    mf_air::inspection::v3_types::Range {
        low: Dim::Literal(0),
        high: Some(Dim::Literal(high)),
    }
}

#[test]
fn open_yields_check_the_bound_length_before_the_callback() {
    use mf_air::inspection::v3_types::{Length, Scope};
    let outputs = [vector(Dim::Length(0)), vector(Dim::Length(0))];
    let caller = Scope {
        lengths: vec![Length::Open(None)],
        ..Default::default()
    };
    for second in [Length::Open(None), Length::Fresh(range(4))] {
        let mut b = child(vec![], vec![vector(Dim::Length(0)), vector(Dim::Length(1))]);
        b.scope.lengths = vec![Length::Open(Some(range(2))), second.clone()];
        let children = [b];
        let call = TypedControl {
            op: Control::Call,
            inputs: &[],
            outputs: &outputs,
            children: &children,
        };
        for n in [2, 3] {
            let expected = vec![Type::Array(Element::I32, vec![n as usize]); 2];
            let mut visits = 0;
            let r = call.run_in(&caller, &[], &expected, &[Some(n)], |_, _, _, _| {
                visits += 1;
                Err(Error::IntegerOverflow)
            });
            assert_eq!(
                r.unwrap_err(),
                if n == 2 {
                    Error::IntegerOverflow
                } else {
                    Error::ShapeMismatch
                }
            );
            assert_eq!(visits, usize::from(n == 2));
        }
    }
}

#[test]
fn one_visit_per_shared_result_with_and_without_expectations() {
    use mf_air::inspection::v3_types::Length;
    let m = Dim::Length(0);
    let q = Dim::Length(1);
    let three = Dim::Literal(3);
    let mut b = child(vec![], vec![vector(m.clone()); 2]);
    b.scope.lengths.push(Length::Fresh(range(3)));
    let mut visits = 0;
    for pair in [
        [m.clone(), m.clone()],
        [three.clone(), three.clone()],
        [m.clone(), three.clone()],
        [three.clone(), m.clone()],
        [m.clone(), q.clone()],
        [q.clone(), m.clone()],
    ] {
        let outputs = pair.clone().map(vector);
        let fixed = pair.contains(&three);
        let call = TypedControl {
            op: Control::Call,
            inputs: &[],
            outputs: &outputs,
            children: std::slice::from_ref(&b),
        };
        for n in [2, 3, 4] {
            let expected = pair
                .clone()
                .map(|d| Type::Array(Element::I32, vec![if d == three { 3 } else { n }]));
            for lengths in [&[][..], &[n as i64; 2][..]] {
                let before = visits;
                let r = call.run(&[], &expected, lengths, |_, _, _| {
                    visits += 1;
                    Ok(vec![ints(&[n], &(0..n as i128).collect::<Vec<_>>()); 2])
                });
                assert_eq!(visits, before + 1);
                if n <= 3 && (!fixed || n == 3) {
                    let ys = r.unwrap();
                    assert_eq!(ys[0].data, ys[1].data);
                    assert_eq!(
                        ys[0].data.iter().copied().collect::<Vec<_>>(),
                        (0..n as i128).map(Number::Int).collect::<Vec<_>>()
                    );
                } else {
                    assert_eq!(r.unwrap_err(), Error::ShapeMismatch);
                }
            }
            // At a symbolic row the earlier fault wins. With literal
            // declarations a known contradiction fails admission (§5.7).
            for lengths in [&[][..], &[n as i64; 2][..]] {
                let r = call.run(&[], &expected, lengths, |_, _, _| {
                    Err(Error::IntegerOverflow)
                });
                assert_eq!(r.unwrap_err(), Error::IntegerOverflow);
            }
            if expected[0] != expected[1] {
                let r = run_control(
                    Control::Call,
                    &[],
                    &expected,
                    std::slice::from_ref(&b),
                    |_, _, _| panic!("inconsistent literals"),
                );
                assert_eq!(r.unwrap_err(), Error::ShapeMismatch);
            }
        }
    }
}

#[test]
fn fresh_child_preserves_an_earlier_fault() {
    use mf_air::inspection::v3_types::Length;
    let mut b = child(vec![], vec![vector(Dim::Length(0))]);
    b.scope.lengths.push(Length::Fresh(range(4)));
    let r = run_control(
        Control::Call,
        &[],
        &[Type::Array(Element::I32, vec![3])],
        &[b],
        |_, _, _| Err(Error::IntegerOverflow),
    );
    assert_eq!(r.unwrap_err(), Error::IntegerOverflow);
}

use mf_air::inspection::v3_types::{
    ChildRule, Constraint, Fault, Fresh, Guard, Length, OperandRule, Port as RulePort, ResultRule,
    Role, Scope, Signature, Source,
};

fn rule(ty: Port) -> RulePort {
    RulePort {
        ty,
        role: Role::Value,
        name: None,
    }
}
fn builtin(computation: &str, site: u64, fault: Fault) -> Source {
    Source::Fresh(Fresh::Builtin {
        computation: computation.into(),
        inputs: vec![1],
        range: range(3),
        guard: Guard::WithinRange,
        fault,
        site,
    })
}
fn indices() -> Signature {
    Signature {
        elements: vec![],
        settings: vec![],
        constraints: vec![],
        children: ChildRule::Exactly(0),
        operands: vec![OperandRule::One(rule(ty(&[]))); 2],
        results: vec![ResultRule::One(rule(vector(Dim::Length(0)))); 2],
        lengths: vec![vec![builtin("indices", 0, Fault::IndexOutside)]],
    }
}

#[test]
fn guarded_computation_runs_once_before_exposure_and_body_reuses_it() {
    let mut sig = indices();
    let args = [ty(&[]), ty(&[])];
    let ys = [vector(Dim::Length(0)), vector(Dim::Length(1))];
    let scope = Scope {
        lengths: vec![Length::Fresh(range(4)); 2],
        ..Default::default()
    };
    let checks = sig.bind(&args, &ys, &[], &scope).unwrap();
    let mut rows = scope.rows().unwrap();
    rows.admit(&args, &ys, &[], &checks).unwrap();
    sig.lengths = vec![vec![Source::Fresh(Fresh::Row {
        row: 0,
        result: 1,
        path: vec![0],
    })]];
    let export = sig.bind_body(&args, &ys, &[], &scope, &rows).unwrap();
    for n in [-1, 4, 3, 2, 3] {
        let mut visits = 0;
        let values = run_producer(
            &checks,
            &[ints(&[], &[42]), ints(&[], &[n])],
            &[Some(3)],
            &[],
            |name, selected| {
                visits += 1;
                assert_eq!(name, "indices");
                assert_eq!(selected.len(), 1);
                assert_eq!(selected[0].data, ints(&[], &[n]).data);
                Ok(n as i64)
            },
        );
        assert_eq!(visits, 1);
        if n == 3 {
            let body = [values.unwrap()];
            let actual =
                run_producer(&export, &[], &[], &body, |_, _| panic!("recomputed")).unwrap();
            for k in [0, 1] {
                let width = actual.extent(&Dim::Length(k)).unwrap().unwrap();
                assert_eq!(
                    positions(width).unwrap().data.as_ref(),
                    &[Number::Int(0), Number::Int(1), Number::Int(2)]
                );
            }
        } else {
            assert_eq!(
                values.unwrap_err(),
                if n == 2 {
                    Error::ShapeMismatch
                } else {
                    Error::IndexOutside
                }
            );
        }
    }
}

#[test]
fn unused_producers_preserve_site_order_and_overflow() {
    let mut sig = indices();
    sig.results = vec![ResultRule::One(rule(ty(&[])))];
    sig.lengths = vec![
        vec![builtin("second", 1, Fault::EmptyAxis)],
        vec![builtin("first", 0, Fault::IndexOutside)],
    ];
    let c = sig
        .bind(&[ty(&[]), ty(&[])], &[ty(&[])], &[], &Scope::default())
        .unwrap();
    assert!(c.can_stop());
    for first in [Err(Error::IntegerOverflow), Ok(4), Ok(3)] {
        let mut calls = vec![];
        let result = run_producer(
            &c,
            &[ints(&[], &[1]), ints(&[], &[2])],
            &[],
            &[],
            |name, _| {
                calls.push(name.to_owned());
                if name == "first" {
                    first.clone()
                } else {
                    Ok(-1)
                }
            },
        );
        let expected = match first {
            Err(e) => e,
            Ok(4) => Error::IndexOutside,
            _ => Error::EmptyAxis,
        };
        assert_eq!(result.unwrap_err(), expected);
        if expected == Error::EmptyAxis {
            assert_eq!(calls, ["first", "second"])
        } else {
            assert_eq!(calls, ["first"])
        }
    }
}

#[test]
fn independent_producers_can_check_an_existing_open_value() {
    let caller = Scope {
        lengths: vec![Length::Open(None)],
        ..Default::default()
    };
    let mut b = child(vec![], vec![vector(Dim::Length(0)), vector(Dim::Length(1))]);
    b.scope.lengths = vec![Length::Fresh(range(4)); 2];
    let op = TypedControl {
        op: Control::Call,
        inputs: &[],
        outputs: &[vector(Dim::Length(0)), vector(Dim::Length(0))],
        children: &[b],
    };
    for n in [2, 3, 2] {
        let r = op.run_in(
            &caller,
            &[],
            &vec![Type::Array(Element::I32, vec![2]); 2],
            &[Some(2)],
            |_, _, _, produced| {
                produced.extend([(0, 2), (1, n)]);
                Ok(vec![ints(&[2], &[1, 2]); 2])
            },
        );
        assert_eq!(r.is_ok(), n == 2);
    }
}

#[test]
fn private_lengths_only_run_on_selected_visits() {
    let mut b = child(vec![], vec![ty(&[])]);
    b.scope.lengths = vec![Length::Fresh(range(4))];
    b.scope.constraints = vec![Constraint::Equal(Dim::Length(0), Dim::Literal(2))];
    let op = TypedControl {
        op: Control::Switch,
        inputs: &[ty(&[])],
        outputs: &[ty(&[])],
        children: &[child(vec![], vec![ty(&[])]), b.clone()],
    };
    for (i, n) in [(0, 3), (1, 2), (1, 3), (0, 2)] {
        let mut visits = vec![];
        let r = op.run_in(
            &Scope::default(),
            &[ints(&[], &[i])],
            &[Type::Array(Element::I32, vec![])],
            &[],
            |arm, _, _, v| {
                visits.push(arm);
                if arm == 1 {
                    v.push((0, n))
                }
                Ok(vec![ints(&[], &[1])])
            },
        );
        assert_eq!(visits, [i as usize]);
        assert_eq!(r.is_ok(), i == 0 || n == 2);
    }

    b.parameters = vec![ty(&[])];
    b.scope.constraints.clear();
    let mut sig = indices();
    sig.results = vec![ResultRule::One(rule(ty(&[])))];
    let c = sig
        .bind(&[ty(&[]), ty(&[])], &[ty(&[])], &[], &Scope::default())
        .unwrap();
    for n in [0, 1, 3, 5] {
        let op = TypedControl {
            op: Control::Scan {
                carries: 0,
                sequences: 1,
                axis: 0,
                reverse: false,
            },
            inputs: &[ty(&[n])],
            outputs: &[ty(&[n])],
            children: std::slice::from_ref(&b),
        };
        let mut visits = 0;
        let a = ints(&[n as usize], &vec![0; n as usize]);
        let r = op.run_in(
            &Scope::default(),
            std::slice::from_ref(&a),
            std::slice::from_ref(&a.ty),
            &[],
            |_, round, frame, values| {
                let published = run_producer(
                    &c,
                    &[frame[0].clone(), ints(&[], &[round as i128])],
                    &[],
                    &[],
                    |_, _| {
                        visits += 1;
                        Ok(round as i64)
                    },
                )?;
                values.push((0, published.produced(0).unwrap()));
                Ok(frame.to_vec())
            },
        );
        assert_eq!(visits, n);
        if n > 4 {
            assert_eq!(r.unwrap_err(), Error::IndexOutside)
        } else {
            assert_eq!(r.unwrap()[0].data, a.data)
        }
    }
}

#[test]
fn expression_yield_never_inverts_the_declared_width() {
    let mut b = child(
        vec![],
        vec![vector(Dim::Add(
            Box::new(Dim::Length(0)),
            Box::new(Dim::Literal(1)),
        ))],
    );
    b.scope.lengths = vec![Length::Fresh(range(4))];
    let op = TypedControl {
        op: Control::Call,
        inputs: &[],
        outputs: &[ty(&[3])],
        children: &[b],
    };
    for n in [None, Some(2), Some(3)] {
        let r = op.run_in(
            &Scope::default(),
            &[],
            &[Type::Array(Element::I32, vec![3])],
            &[Some(9)],
            |_, _, _, v| {
                if let Some(n) = n {
                    v.push((0, n));
                }
                Ok(vec![ints(&[3], &[1, 2, 3])])
            },
        );
        assert_eq!(r.is_ok(), n == Some(2));
    }
}

#[test]
fn dynamic_call_publishes_only_after_both_results_match() {
    let mut b = child(vec![], vec![vector(Dim::Length(0)); 2]);
    b.scope.lengths = vec![Length::Fresh(range(4))];
    let caller = Scope {
        lengths: vec![Length::Fresh(range(4)), Length::Fresh(range(3))],
        ..Default::default()
    };
    let op = TypedControl {
        op: Control::Call,
        inputs: &[],
        outputs: &[vector(Dim::Length(0)), vector(Dim::Length(1))],
        children: &[b],
    };
    let checks = indices()
        .bind(&[ty(&[]), ty(&[])], op.outputs, &[], &caller)
        .unwrap();
    for (n, wrong) in [(2, false), (3, true), (4, false), (3, false)] {
        let mut allocations = 0;
        let result = op.call_in(&caller, &[], &[], |_, published| {
            let producer = run_producer(
                &checks,
                &[ints(&[], &[0]), ints(&[], &[n])],
                &[],
                &[],
                |_, xs| {
                    let [Number::Int(k)] = *xs[0].data else {
                        panic!()
                    };
                    i64::try_from(k).map_err(|_| Error::IntegerOverflow)
                },
            )?;
            let value = producer.produced(0).unwrap();
            published.push((0, value));
            allocations += 1;
            let k = value as usize;
            let data = (0..k as i128).collect::<Vec<_>>();
            let ys = ints(&[k], &data);
            Ok(vec![ys.clone(), if wrong { ints(&[1], &[0]) } else { ys }])
        });
        if n == 4 {
            assert_eq!(allocations, 0);
            assert_eq!(result.unwrap_err(), Error::IndexOutside);
        } else if wrong {
            assert_eq!(result.unwrap_err(), Error::ShapeMismatch);
        } else {
            let (ys, bindings) = result.unwrap();
            assert_eq!(ys[0].data, ys[1].data);
            assert_eq!(bindings.extent(&Dim::Length(1)), Ok(Some(n as i64)));
        }
    }
}

// Exercise the local source interface. This signature has no registration.
fn prefix_checks() -> mf_air::inspection::v3_types::Checks {
    let mut sig = indices();
    sig.operands[0] = OperandRule::One(rule(ty(&[3])));
    sig.results.truncate(1);
    sig.lengths = vec![vec![builtin("prefix", 0, Fault::ShapeMismatch)]];
    let result = vector(Dim::Length(0));
    let scope = Scope {
        lengths: vec![Length::Fresh(range(3))],
        ..Default::default()
    };
    let checks = sig
        .bind(&[ty(&[3]), ty(&[])], &[result], &[], &scope)
        .unwrap();
    assert!(checks.can_stop());
    checks
}

#[test]
fn prefix_checks_before_allocation_with_and_without_a_reader() {
    let checks = prefix_checks();
    let data = [8, 5, 3];
    for live in [false, true] {
        for k in [-1, 0, 2, 3, 4] {
            let args = [ints(&[3], &data), ints(&[], &[k])];
            let mut visits = 0;
            let values = run_producer(&checks, &args, &[], &[], |name, selected| {
                visits += 1;
                assert_eq!(name, "prefix");
                assert_eq!(selected.len(), 1);
                let Number::Int(n) = selected[0].data[0] else {
                    panic!("expected an integer length")
                };
                Ok(n as i64)
            });
            assert_eq!(visits, 1);
            if !(0..=3).contains(&k) {
                assert_eq!(values.unwrap_err(), Error::ShapeMismatch);
                continue;
            }
            let n = values.unwrap().extent(&Dim::Length(0)).unwrap();
            assert_eq!(n, Some(k as i64));
            if live {
                let y = prefix(&args[0], &args[1]).unwrap();
                assert_eq!(y.ty, Type::Array(Element::I32, vec![k as usize]));
                assert_eq!(y.data, ints(&[k as usize], &data[..k as usize]).data);
            }
        }
    }
}

#[test]
fn a_dead_prefix_in_a_map_stops_at_the_negative_lane() {
    let mut seen = vec![];
    let out = run_control(
        Control::Map { sliced: 1, axis: 0 },
        &[ints(&[3], &[2, -1, 1]), ints(&[3], &[8, 5, 3])],
        &[Type::Array(Element::I32, vec![3])],
        &[child(vec![ty(&[]), ty(&[3])], vec![ty(&[])])],
        |_, j, frame| {
            seen.push(j);
            prefix(&frame[1], &frame[0])?;
            Ok(vec![frame[0].clone()])
        },
    );
    assert_eq!(out.unwrap_err(), Error::ShapeMismatch);
    assert_eq!(seen, [0, 1]);
}

#[test]
fn exact_positions_extents_and_reduction_edges() {
    for n in [0, 2, 3] {
        let x = positions(n).unwrap();
        assert_eq!(x.ty, Type::Array(Element::I64, vec![n as usize]));
        let expected: Vec<_> = (0..n).map(|i| Number::Int(i.into())).collect();
        assert_eq!(x.data.as_ref(), expected);
    }
    for n in [0, 4] {
        let width = extent(&Dim::Literal(n), &[]).unwrap();
        assert_eq!(width.data.as_ref(), [Number::Int(n.into())]);
    }
    let z = Tensor::floats(vec![2], [-0.0, 0.0]);
    let Number::Float(best) = reduce_max(&z, &[0]).unwrap().data[0] else {
        panic!("expected a float maximum")
    };
    assert_eq!(best.to_bits(), 0);
    let empty = Tensor::floats(vec![0], []);
    assert_eq!(reduce_max(&empty, &[0]).unwrap_err(), Error::EmptyAxis);
}
