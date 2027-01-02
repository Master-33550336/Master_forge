use super::*;
use mf_air::{
    DType,
    se3::{Approvals, Codec, Input, Node, Pin, Program, Region},
    v3_types::{
        Axis, AxisRole, Constraint, Dim, Element, Interface, Length, Observation, Port, Precision,
        Range, Role, Scope, Type,
    },
};

fn limits() -> Budget {
    Budget {
        bytes: 1 << 20,
        regions: 128,
        rows: 4096,
        depth: 64,
        work: 100_000,
    }
}

fn pin() -> Pin {
    Pin::new(
        mf_air::se3::PROFILE,
        Some(*mf_air::se3::schema()),
        Codec::Se3,
    )
    .unwrap()
}

fn design(width: i64, repeat: bool) -> Program {
    let port = Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: None,
                unit: None,
            },
            vec![Axis {
                dim: Dim::Literal(width),
                role: AxisRole::None,
            }],
        ),
        role: Role::Value,
        name: None,
    };
    Program {
        regions: vec![Region {
            parameters: vec![port.clone(); if repeat { 1 } else { 2 }],
            rows: vec![Node {
                operation: "core.tensor/add@1".into(),
                inputs: vec![Input::Parameter(0), Input::Parameter(usize::from(!repeat))],
                results: vec![port.clone()],
                ..Default::default()
            }],
            interface: Interface {
                observations: vec![Observation::Completion],
                entry: vec![],
            },
            yields: vec![(port, Input::Result(0, 0))],
            ..Default::default()
        }],
    }
}

#[test]
fn every_width_and_both_ordered_links_survive_the_real_reader() {
    let mut ids = std::collections::BTreeSet::new();
    for width in 1..=100 {
        for repeat in [false, true] {
            let p = design(width, repeat);
            let pins = [pin()];
            let rights = Approvals::default();
            let bytes = p.encode(&pins, &rights).unwrap();
            let checked = inspect(&p, &bytes, &pins, &rights, limits()).unwrap();
            assert!(ids.insert(checked.design()));
            assert_eq!(checked.domains()[0].admitted, 1);
            assert_eq!(
                checked.domains()[0].largest_tensor_bytes,
                (width * 4) as u64
            );
            let mut links = vec![];
            let mut whole = 0;
            checked
                .walk(limits(), |_, _, point| {
                    match point {
                        Point::Operand {
                            row,
                            position,
                            source: Input::Parameter(input),
                        } => links.push((row, position, input)),
                        Point::Whole => whole += 1,
                        _ => (),
                    }
                    Ok(())
                })
                .unwrap();
            assert_eq!(links, [(0, 0, 0), (0, 1, usize::from(!repeat))]);
            assert_eq!(whole, 1);
        }
    }
    assert_eq!(ids.len(), 200);
}

#[test]
fn damaged_or_crossed_designs_and_short_budgets_leave_the_check_open() {
    let pins = [pin()];
    let rights = Approvals::default();
    let p = design(2, false);
    let mut bytes = p.encode(&pins, &rights).unwrap();
    for budget in [
        Budget {
            bytes: bytes.len() - 1,
            ..limits()
        },
        Budget {
            rows: 0,
            ..limits()
        },
        Budget {
            regions: 0,
            ..limits()
        },
        Budget {
            work: 0,
            ..limits()
        },
        Budget {
            depth: 0,
            ..limits()
        },
    ] {
        assert!(inspect(&p, &bytes, &pins, &rights, budget).is_err());
    }
    assert!(inspect(&design(2, true), &bytes, &pins, &rights, limits()).is_err());
    bytes.pop();
    assert!(inspect(&p, &bytes, &pins, &rights, limits()).is_err());
}

#[test]
fn dependent_intervals_preserve_exclusions_and_refuse_empty_coverage() {
    let mut r = Region {
        scope: Scope {
            lengths: vec![
                Length::Open(Some(Range {
                    low: Dim::Literal(1),
                    high: Some(Dim::Literal(3)),
                })),
                Length::Open(Some(Range {
                    low: Dim::Literal(0),
                    high: Some(Dim::Length(0)),
                })),
            ],
            constraints: vec![Constraint::Divisible(Dim::Length(1), 2)],
        },
        ..Default::default()
    };
    let mut work = 500;
    let report = finite::domain(&r, &mut work).unwrap();
    assert_eq!(
        (report.visited, report.admitted, report.excluded),
        (9, 5, 4)
    );
    assert!(finite::domain(&r, &mut 2).is_err());
    r.interface
        .entry
        .push(Constraint::Equal(Dim::Length(0), Dim::Literal(4)));
    assert!(finite::domain(&r, &mut work).is_err());
    r.scope.lengths[0] = Length::Open(None);
    assert!(finite::domain(&r, &mut work).is_err());
    r.scope.lengths[0] = Length::Fresh(Range {
        low: Dim::Literal(0),
        high: Some(Dim::Literal(1)),
    });
    assert!(finite::domain(&r, &mut work).is_err());
}

#[test]
fn omitted_port_or_answer_from_another_child_blocks_the_entire_list() {
    let pins = [pin()];
    let rights = Approvals::default();
    let p = design(2, true);
    let bytes = p.encode(&pins, &rights).unwrap();
    let checked = inspect(&p, &bytes, &pins, &rights, limits()).unwrap();
    let (mut independent, example) = super::comparison_tests::example();
    independent.design = *checked.design().as_bytes();
    let mut saw_whole = false;
    let generated = generate(&checked, limits(), |_, _, point| match point {
        Point::Operand { position, .. } => Ok(vec![independent.required[position].clone()]),
        Point::Whole => {
            saw_whole = true;
            Ok(vec![])
        }
        _ => Ok(vec![]),
    })
    .unwrap();
    assert!(saw_whole);
    let response = check_all(&independent, &generated, limits(), |n, _| {
        Ok(example.answers[n].answer.clone())
    })
    .unwrap();
    assert_eq!(response.answers.len(), 2);
    let mut omitted = generated.clone();
    omitted.required.pop();
    assert!(
        check_all(&independent, &omitted, limits(), |_, _| panic!(
            "wrong list"
        ))
        .is_err()
    );
    let other = design(3, true);
    let other_bytes = other.encode(&pins, &rights).unwrap();
    let mut changed = generated.clone();
    changed.design = *ObjectType::BLOB.id_of(&other_bytes).as_bytes();
    assert!(
        check_coverage(
            &changed,
            &changed,
            &response,
            limits().bytes,
            limits().depth
        )
        .is_err()
    );
    assert!(
        check_all(&independent, &generated, limits(), |n, _| {
            let mut a = example.answers[n].answer.clone();
            a.claim[0] ^= 1;
            Ok(a)
        })
        .is_err()
    );
}
