//! Compare reference control visits, body issues, committed values and
//! observable prefixes. The writer and eight-step supervisor are test-only.
use mf_air::inspection::v3_types::{
    Boundary, Control, DType, Element as E, Precision, Type as Port,
};
use mf_reference::{Element, Error, Number, Tensor, Type, v3};
type Outcome = Result<Vec<Tensor>, Error>;

fn scalar(e: Element, x: i128) -> Tensor {
    Tensor {
        ty: Type::Array(e, vec![]),
        data: [Number::Int(x)].into(),
    }
}
fn port(d: DType) -> Port {
    Port::Tensor(
        Precision {
            element: E::Concrete(d),
            floor: None,
            unit: None,
        },
        vec![],
    )
}
fn branch(inputs: &[DType], output: DType) -> Boundary {
    Boundary {
        parameters: inputs.iter().copied().map(port).collect(),
        yields: vec![port(output)],
        ..Default::default()
    }
}
fn fail() -> Result<Tensor, Error> {
    let max = scalar(Element::I32, i32::MAX.into());
    v3::arithmetic("add", Element::I32, &[max.clone(), max])
}

// Count actual visits to an inner, unbounded loop. Only the supervisor
// may stop this path. Exhaustion does not give the caller a result.
fn exhaust() -> Outcome {
    let mut fuel = 8;
    let step = scalar(Element::I32, 0);
    let outcome = v3::run_control(
        Control::While {
            carries: 1,
            maximum: None,
        },
        std::slice::from_ref(&step),
        std::slice::from_ref(&step.ty),
        &[
            branch(&[DType::I32], DType::Bool),
            branch(&[DType::I32], DType::I32),
        ],
        |i, _, frame| {
            if i == 0 {
                if fuel == 0 {
                    return Err(Error::Budget);
                }
                fuel -= 1;
                return Ok(vec![scalar(Element::Bool, 1)]);
            }
            Ok(frame.to_vec())
        },
    );
    assert_eq!(fuel, 0);
    outcome
}

#[derive(Default)]
struct Trace {
    events: String,
    guards: usize,
    issues: usize,
    commits: usize,
}

fn run(arm: usize, order: usize, maximum: usize, predicate: usize) -> Trace {
    let mut trace = Trace::default();
    let mut visits = vec![];
    let depth = scalar(Element::I32, 0);
    let result = v3::run_control(
        Control::Switch,
        &[scalar(Element::I32, arm as i128)],
        std::slice::from_ref(&depth.ty),
        &[branch(&[], DType::I32), branch(&[], DType::I32)],
        |chosen, _, _| {
            visits.push(chosen);
            let values = v3::run_control(
                Control::While {
                    carries: 1,
                    maximum: Some(maximum as u64),
                },
                std::slice::from_ref(&depth),
                std::slice::from_ref(&depth.ty),
                &[
                    branch(&[DType::I32], DType::Bool),
                    branch(&[DType::I32], DType::I32),
                ],
                |child, round, frame| {
                    assert_eq!(frame[0].data[0], Number::Int(round as i128));
                    if child == 0 {
                        trace.guards += 1;
                        assert!(trace.guards <= 8);
                        let keep = match predicate {
                            0 => false,
                            1 => round < maximum,
                            3 => return exhaust(),
                            4 if round == maximum => {
                                fail()?;
                                unreachable!()
                            }
                            _ => true,
                        };
                        if !keep {
                            trace.events.push('F');
                        }
                        return Ok(vec![scalar(Element::Bool, keep.into())]);
                    }
                    trace.issues += 1;
                    assert!(trace.issues <= 8);
                    trace.events.push('T');
                    if predicate == 5 {
                        return exhaust();
                    }
                    let value = v3::arithmetic(
                        "add",
                        Element::I32,
                        &[frame[0].clone(), scalar(Element::I32, 1)],
                    )?;
                    trace.commits += 1;
                    trace.events.push('C');
                    Ok(vec![value])
                },
            )?;
            assert_eq!(values[0].data[0], Number::Int(trace.commits as i128));
            if chosen == 1 {
                if order == 0 {
                    trace.events.push('W');
                }
                fail()?;
                trace.events.push('W');
            }
            Ok(values)
        },
    );
    assert_eq!(visits, [arm]);
    match result {
        Ok(_) => assert_eq!(arm, 0),
        Err(Error::LoopBoundExceeded) => trace.events.push('B'),
        Err(Error::Budget) => trace.events.push('D'),
        Err(Error::IntegerOverflow) => trace.events.push('E'),
        Err(e) => panic!("{e:?}"),
    }
    trace
}

fn switches() {
    for (dtype, e, low) in [
        (DType::I32, Element::I32, -1),
        (DType::I64, Element::I64, -1),
        (DType::U32, Element::U32, 0),
        (DType::U64, Element::U64, 0),
    ] {
        for index in low..=2 {
            let children = [branch(&[], DType::I32), branch(&[], DType::I32)];
            let admission =
                Control::Switch.check(&[port(dtype)], &[port(DType::I32)], &children, Some(index));
            let literal =
                admission.map_or_else(|e| format!("{}/{}", e.kind, e.reason), |_| "accept".into());
            for first in [true, false] {
                let mut visited = Vec::new();
                let mut events = Vec::new();
                let mut execute = || -> Outcome {
                    if first {
                        events.push("A");
                    }
                    let value = v3::run_control(
                        Control::Switch,
                        &[scalar(e, index)],
                        &[Type::Array(Element::I32, vec![])],
                        &children,
                        |i, _, _| {
                            visited.push(i);
                            Ok(vec![scalar(Element::I32, i as i128)])
                        },
                    )?;
                    if !first {
                        events.push("A");
                    }
                    Ok(value)
                };
                let actual = match execute() {
                    Ok(y) => {
                        assert_eq!(visited, [index as usize]);
                        assert_eq!(y[0].data[0], Number::Int(index));
                        index.to_string()
                    }
                    Err(e) => {
                        assert!(visited.is_empty());
                        e.kind().to_string()
                    }
                };
                println!("{dtype:?} {index} {literal} {first} {actual} {visited:?} {events:?}");
            }
        }
    }
}

fn main() {
    mf_reference::arithmetic().unwrap();
    if std::env::args().nth(1).as_deref() == Some("switch") {
        return switches();
    }
    for arm in 0..2 {
        for order in 0..2 {
            for maximum in [0, 1, 3] {
                for predicate in 0..4 {
                    let t = run(arm, order, maximum, predicate);
                    assert_eq!(t.guards, t.commits + 1);
                    assert_eq!(t.issues, t.commits);
                    println!(
                        "{arm} {order} {maximum} {predicate} {} {}",
                        t.commits, t.events
                    );
                }
                let at_limit = run(arm, order, maximum, 4);
                assert_eq!(at_limit.events, "TC".repeat(maximum) + "E");
                let inner = run(arm, order, maximum, 5);
                assert_eq!(inner.events, if maximum == 0 { "B" } else { "TD" });
                assert_eq!(inner.commits, 0);
            }
        }
    }
}
