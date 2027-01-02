use super::{Facts, analyse};
use mf_air::se3::{self, Input, Node, Region};
use mf_air::v3_types::{
    Axis, AxisRole, DType, Dim, Element, Interface, Length, Observation, Port, Precision, Role,
    Type,
};

fn vector(dtype: DType, dim: Dim) -> Port {
    Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(dtype),
                floor: None,
                unit: None,
            },
            vec![Axis {
                dim,
                role: AxisRole::None,
            }],
        ),
        role: Role::Value,
        name: None,
    }
}

fn chain(dtype: DType, dim: Dim) -> se3::Program {
    let p = vector(dtype, dim);
    let op = |name: &str, arg: Input| Node {
        operation: name.into(),
        inputs: vec![arg, arg],
        results: vec![p.clone()],
        ..Default::default()
    };
    let region = Region {
        parameters: vec![p.clone()],
        rows: vec![
            op("core.tensor/add@1", Input::Parameter(0)),
            op("core.tensor/mul@1", Input::Result(0, 0)),
        ],
        yields: vec![(p, Input::Result(1, 0))],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    };
    se3::Program {
        regions: vec![region],
    }
}

#[test]
fn two_reads_keep_one_value_live_until_the_last_user() {
    let mut design = chain(DType::F32, Dim::Literal(3));
    let report = analyse::<Facts>(&design).unwrap();
    let facts = report.entry();
    assert_eq!(facts.parameters[0].last_use, 1);
    assert_eq!(facts.rows[0].results[0].last_use, 2);
    assert_eq!(facts.rows[1].results[0].last_use, 3);
    assert_eq!(facts.rows[1].depth, 2);
    assert_eq!(facts.rows[1].node.inputs.len(), 2);
    assert_eq!(facts.flops, Some(6));
    assert_eq!(facts.peak_bytes, Some(24));
    assert!(!report.effects.can_stop);
    let id = report.root;
    let region = &mut design.regions[0];
    region
        .yields
        .push((region.parameters[0].clone(), Input::Parameter(0)));
    region.interface.observations.push(Observation::Checkpoint);
    let updated = analyse::<Facts>(&design).unwrap();
    assert_ne!(updated.root, id);
    assert_eq!(updated.entry().peak_bytes, Some(36));
    design.regions[0].rows[0].inputs[0] = Input::Parameter(1);
    assert!(analyse::<Facts>(&design).is_err());
}

#[test]
fn possible_overflow_survives_even_when_its_output_is_unused() {
    let mut design = chain(DType::I32, Dim::Literal(3));
    let region = &mut design.regions[0];
    region.yields[0].1 = Input::Parameter(0);
    let report = analyse::<Facts>(&design).unwrap();
    assert!(report.effects.can_stop);
    assert!(!report.effects.nondeterministic);
    assert_eq!(report.entry().flops, Some(0));
}

#[test]
fn zero_extent_and_unresolved_extent_are_distinct() {
    let empty = chain(DType::F32, Dim::Literal(0));
    let report = analyse::<Facts>(&empty).unwrap();
    assert_eq!(report.entry().peak_bytes, Some(0));
    assert_eq!(report.entry().flops, Some(0));
    let mut open = chain(DType::F32, Dim::Length(0));
    open.regions[0].scope.lengths.push(Length::Open(None));
    let report = analyse::<Facts>(&open).unwrap();
    assert_eq!(report.entry().peak_bytes, None);
    assert_eq!(report.entry().flops, None);
    assert_eq!(
        report.entry().parameters[0].port,
        &open.regions[0].parameters[0]
    );
}

#[test]
fn a_shared_body_is_analysed_once_but_costs_each_call() {
    let mut design = chain(DType::F32, Dim::Literal(3));
    let p = design.regions[0].parameters[0].clone();
    let call = |arg| Node {
        operation: "core.ctrl/call@1".into(),
        inputs: vec![arg],
        children: vec![0],
        results: vec![p.clone()],
        ..Default::default()
    };
    design.regions.push(Region {
        parameters: vec![p.clone()],
        rows: vec![call(Input::Parameter(0)), call(Input::Result(0, 0))],
        yields: vec![(p, Input::Result(1, 0))],
        interface: design.regions[0].interface.clone(),
        ..Default::default()
    });
    let report = analyse::<Facts>(&design).unwrap();
    assert_eq!(report.regions().len(), 2);
    assert_eq!(report.entry().flops, Some(12));
}

mod kernel;
mod memory;
mod order;
mod rewrite;

mod records;
