use super::{Gap, Metric, estimate_static, estimate_with_groups};
use mf_air::learning::Group;
use mf_air::se3::{self, Input, Node, Region};
use mf_air::v3_types::{
    Axis, AxisRole, DType, Dim, Element, Interface, Length, Observation, Port, Precision, Reset,
    Role, Start, StateLaw, StateLink, Type,
};

fn tensor(dim: Dim, role: Role) -> Port {
    Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: Some(DType::F32),
                unit: None,
            },
            vec![Axis {
                dim,
                role: AxisRole::None,
            }],
        ),
        role,
        name: None,
    }
}

fn model(dim: Dim) -> se3::Program {
    let weight = |instance| tensor(dim.clone(), Role::Parameter { slot: 9, instance });
    let p = tensor(dim.clone(), Role::Value);
    let mut state = tensor(
        Dim::Literal(2),
        Role::State {
            law: StateLaw::Recurrent,
            delay: 3,
        },
    );
    state.ty = Type::State(Box::new(state.ty));
    let add = |left, right| Node {
        operation: "core.tensor/add@1".into(),
        inputs: vec![left, right],
        results: vec![p.clone()],
        ..Default::default()
    };
    se3::Program {
        regions: vec![Region {
            parameters: vec![weight(1), weight(1), weight(2), state.clone()],
            states: vec![StateLink {
                parameter: 3,
                yield_index: 1,
            }],
            starts: vec![Start::Given],
            resets: vec![Reset::Never],
            rows: vec![
                add(Input::Parameter(0), Input::Parameter(1)),
                add(Input::Result(0, 0), Input::Parameter(2)),
            ],
            yields: vec![(p, Input::Result(1, 0)), (state, Input::Parameter(3))],
            interface: Interface {
                observations: vec![Observation::Completion, Observation::Checkpoint],
                entry: vec![],
            },
            ..Default::default()
        }],
    }
}

#[test]
fn static_counts_do_not_claim_training_or_execution() {
    let d = model(Dim::Literal(5));
    let report = estimate_static(&d).unwrap();
    assert_eq!(report.parameters, Metric::Computed(10));
    assert_eq!(report.trainable, Metric::Unknown(Gap::Partition));
    assert_eq!(report.state_bytes, Metric::Computed(24));
    assert_eq!(report.operations, Metric::Computed(2));
    assert_eq!(report.by_operation["core.tensor/add@1"], 2);
    // No-reuse estimate: three materialized inputs, two results, three
    // delayed versions and one draft. No credit for tied input storage.
    assert_eq!(report.materialized_bytes, Metric::Estimated(132));
    assert_eq!(report.device_peak_bytes, Metric::Unknown(Gap::Placement));
    assert!(report.open.contains(&Gap::Stability));
    assert!(report.open.contains(&Gap::Derivatives));
    assert!(report.open.contains(&Gap::Partition));
}

#[test]
fn tied_parameters_count_once_and_roles_must_be_exhaustive() {
    let d = model(Dim::Literal(5));
    let active = ((9, 1), Group::Local);
    let frozen = ((9, 2), Group::Frozen);
    let report = estimate_with_groups(&d, &[frozen, active]).unwrap();
    assert_eq!(report.trainable, Metric::Computed(5));
    assert!(!report.open.contains(&Gap::Partition));
    for roles in [
        vec![active],
        vec![active, active],
        vec![active, frozen, frozen],
        vec![active, ((7, 1), Group::Gradient)],
    ] {
        assert_eq!(
            estimate_with_groups(&d, &roles).unwrap().trainable,
            Metric::Unknown(Gap::Partition)
        );
    }
}

#[test]
fn unknowns_are_local_and_an_empty_tensor_is_not_unknown() {
    let mut d = model(Dim::Length(0));
    d.regions[0].scope.lengths.push(Length::Open(None));
    let report = estimate_static(&d).unwrap();
    assert_eq!(report.parameters, Metric::Unknown(Gap::Dimension));
    assert_eq!(report.materialized_bytes, Metric::Unknown(Gap::Dimension));
    assert_eq!(report.state_bytes, Metric::Computed(24));
    assert!(report.open.contains(&Gap::Dimension));
    let empty = model(Dim::Literal(0));
    let report = estimate_static(&empty).unwrap();
    assert_eq!(report.parameters, Metric::Computed(0));
    assert_eq!(report.materialized_bytes, Metric::Estimated(32));
}

#[test]
fn invalid_submissions_are_rechecked() {
    let mut d = model(Dim::Literal(1));
    assert!(estimate_static(&d).is_ok());
    d.regions[0].rows[0].inputs[0] = Input::Parameter(99);
    assert!(estimate_static(&d).is_err());
}
