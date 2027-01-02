use super::{
    super::{MemoryError, OrderMode, PoolLimits, plan_order, plan_state},
    Input, Node, Region, chain, order, se3, vector,
};
use mf_air::v3_types::{
    Attributes, DType, Dim, Interface, Length, Observation, Port, Reset, Role, Setting, Start,
    StateLaw, StateLink, Type,
};

fn limits(alignment: u64, capacity: u64) -> PoolLimits {
    PoolLimits {
        alignment,
        capacity,
        reserved: 0,
    }
}

#[test]
fn last_reader_and_capture_control_the_first_aligned_hole() {
    let mut d = chain(DType::F32, Dim::Literal(3));
    for (held, expected, live, peak) in [(false, 0, 24, 28), (true, 32, 36, 44)] {
        if held {
            let r = &mut d.regions[0];
            r.yields
                .push((r.parameters[0].clone(), Input::Parameter(0)));
            r.interface.observations.push(Observation::Checkpoint);
        }
        let order = plan_order(&d, OrderMode::Serial).unwrap();
        let memory = plan_state(order.root(), &order, peak, limits(16, peak)).unwrap();
        let frame = memory.entry();
        assert_eq!(frame.parameters.as_slice(), std::slice::from_ref(&(0..12)));
        assert_eq!(frame.results[0].as_slice(), std::slice::from_ref(&(16..28)));
        assert_eq!(
            frame.results[1].as_slice(),
            std::slice::from_ref(&(expected..expected + 12))
        );
        assert_eq!(frame.live_peak, live);
        assert_eq!(frame.bytes, peak);
    }
}

#[test]
fn both_capacity_and_grant_include_outstanding_charges() {
    let d = chain(DType::F32, Dim::Literal(3));
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    let plan = |grant, capacity, reserved| {
        plan_state(
            order.root(),
            &order,
            grant,
            PoolLimits {
                reserved,
                ..limits(16, capacity)
            },
        )
    };
    assert_eq!(plan(37, 37, 9).unwrap().required(), 37);
    assert!(matches!(
        plan(36, 37, 9),
        Err(MemoryError::Grant { required: 37, .. })
    ));
    assert!(matches!(
        plan(37, 36, 9),
        Err(MemoryError::Capacity { required: 37, .. })
    ));
    assert!(matches!(
        plan(u64::MAX, u64::MAX, u64::MAX),
        Err(MemoryError::Overflow)
    ));
    assert!(matches!(
        plan_state(order.root(), &order, 37, limits(0, 37)),
        Err(MemoryError::Alignment)
    ));
    assert!(matches!(
        plan_state(order.root(), &order, u64::MAX, limits(u64::MAX, u64::MAX)),
        Err(MemoryError::Overflow)
    ));
    let mut other = order.root();
    other[0] ^= 1;
    assert!(matches!(
        plan_state(other, &order, 37, limits(16, 37)),
        Err(MemoryError::Root)
    ));
}

#[test]
fn no_storage_for_empty_values_and_no_guess_for_open_shapes() {
    let d = chain(DType::F32, Dim::Literal(0));
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    assert_eq!(
        plan_state(order.root(), &order, 0, limits(16, 0))
            .unwrap()
            .required(),
        0
    );
    let mut d = chain(DType::F32, Dim::Length(0));
    d.regions[0].scope.lengths.push(Length::Open(None));
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    assert!(matches!(
        plan_state(order.root(), &order, 0, limits(16, 0)),
        Err(MemoryError::Unbounded)
    ));
}

#[test]
fn both_old_states_survive_until_the_complete_draft() {
    let d = order::branching();
    let order = plan_order(&d, OrderMode::Retry).unwrap();
    let memory = plan_state(order.root(), &order, 100, limits(4, 100)).unwrap();
    let root = memory.entry();
    assert_eq!(root.parameters, [0..1, 4..8, 8..12, 12..16]);
    assert_eq!(root.results[0].as_slice(), std::slice::from_ref(&(16..20)));
    // The true child needs old state, input and one more scalar. The
    // passthrough child fits in this same space at the exclusive call.
    assert_eq!(root.children[0], Some(20..32));
    assert_eq!(root.bytes, 32);
    assert_eq!(root.drafts, [0..4, 8..12]);
}

#[test]
fn two_dead_results_in_the_same_round_still_interfere() {
    let mut d = chain(DType::F32, Dim::Literal(3));
    let region = &mut d.regions[0];
    let constant = Node {
        operation: "core.tensor/const@1".into(),
        results: region.parameters.clone(),
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(2f32.to_le_bytes().repeat(3)))],
            instance: None,
        },
        ..Default::default()
    };
    region.rows = vec![constant.clone(), constant];
    region.yields[0].1 = Input::Parameter(0);
    for (mode, peak) in [(OrderMode::Serial, 24), (OrderMode::Parallel, 36)] {
        let order = plan_order(&d, mode).unwrap();
        let memory = plan_state(order.root(), &order, peak, limits(4, peak)).unwrap();
        assert_eq!(memory.required(), peak);
        assert_eq!(memory.entry().live_peak, peak);
    }
}

fn one_state(law: StateLaw, delay: u64) -> se3::Program {
    let mut value = vector(DType::F32, Dim::Literal(1));
    let Type::Tensor(precision, _) = &mut value.ty else {
        unreachable!()
    };
    precision.floor = Some(DType::F32);
    let p = Port {
        ty: Type::State(Box::new(value.ty)),
        role: Role::State { law, delay },
        name: None,
    };
    se3::Program {
        regions: vec![Region {
            parameters: vec![p.clone()],
            yields: vec![(p, Input::Parameter(0))],
            states: vec![StateLink {
                parameter: 0,
                yield_index: 0,
            }],
            starts: vec![Start::Given],
            resets: vec![Reset::Never],
            interface: Interface {
                observations: vec![Observation::Checkpoint],
                entry: vec![],
            },
            ..Default::default()
        }],
    }
}

#[test]
fn each_delayed_version_starts_aligned() {
    let d = one_state(StateLaw::Recurrent, 3);
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    let memory = plan_state(order.root(), &order, 52, limits(16, 52)).unwrap();
    assert_eq!(memory.entry().parameters[0], 0..36);
    assert_eq!(memory.entry().drafts[0], 48..52);
    assert_eq!(memory.required(), 52);
}

#[test]
fn growing_state_requires_a_bound_and_history_must_fit() {
    for (law, delay, expected) in [
        (StateLaw::Append(0), 1, MemoryError::Unbounded),
        (StateLaw::Recurrent, u64::MAX, MemoryError::Overflow),
    ] {
        let d = one_state(law, delay);
        let order = plan_order(&d, OrderMode::Serial).unwrap();
        assert_eq!(
            plan_state(order.root(), &order, u64::MAX, limits(16, u64::MAX)).unwrap_err(),
            expected
        );
    }
}
