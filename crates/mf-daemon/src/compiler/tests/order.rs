use super::{
    super::{CommitPlan, Facts, OrderError, OrderMode, Selector, analyse, plan_order},
    Input, Node, Region, chain, se3, vector,
};
use Input::{Parameter, Result as Output};
use OrderMode::{Parallel, Retry, Serial};
use mf_air::v3_types::{
    Attributes, DType, Dim, Fault, Interface, Observation, Port, Reset, Role, Setting, Start,
    StateLaw, StateLink, Type,
};

fn scalar(dtype: DType) -> Port {
    let mut p = vector(dtype, Dim::Literal(1));
    let Type::Tensor(_, axes) = &mut p.ty else {
        unreachable!()
    };
    axes.clear();
    p
}

// A branch produces one private draft. The true branch also has an unused
// checked addition before the draft. A second state passes through unchanged.
pub(super) fn branching() -> se3::Program {
    let x = scalar(DType::I32);
    let state = Port {
        ty: Type::State(Box::new(x.ty.clone())),
        role: Role::Value,
        name: None,
    };
    let write = Node {
        operation: "core.ctrl/state_out@1".into(),
        inputs: vec![Parameter(0), Parameter(1)],
        results: vec![state.clone()],
        ..Default::default()
    };
    let yes = Region {
        parameters: vec![state.clone(), x.clone()],
        rows: vec![
            Node {
                operation: "core.tensor/add@1".into(),
                inputs: vec![Parameter(1); 2],
                results: vec![x.clone()],
                ..Default::default()
            },
            write,
        ],
        yields: vec![(state.clone(), Output(1, 0))],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    };
    let mut no = yes.clone();
    no.rows.clear();
    no.yields[0].1 = Parameter(0);
    let held = Port {
        role: Role::State {
            law: StateLaw::Recurrent,
            delay: 1,
        },
        ..state.clone()
    };
    let root = Region {
        parameters: vec![scalar(DType::Bool), held.clone(), x, held.clone()],
        states: vec![
            StateLink {
                parameter: 1,
                yield_index: 0,
            },
            StateLink {
                parameter: 3,
                yield_index: 1,
            },
        ],
        starts: vec![Start::Given; 2],
        resets: vec![Reset::Never; 2],
        rows: vec![Node {
            operation: "core.ctrl/cond@1".into(),
            inputs: vec![Parameter(0), Parameter(1), Parameter(2)],
            results: vec![state],
            children: vec![0, 1],
            ..Default::default()
        }],
        yields: vec![(held.clone(), Output(0, 0)), (held, Parameter(3))],
        interface: Interface {
            observations: vec![Observation::Checkpoint; 2],
            entry: vec![],
        },
        ..Default::default()
    };
    se3::Program {
        regions: vec![yes, no, root],
    }
}

#[test]
fn an_unused_fault_precedes_the_write_in_every_order() {
    let d = branching();
    assert!(analyse::<Facts>(&d).unwrap().effects.can_stop);
    for mode in [Serial, Parallel, Retry] {
        let order = plan_order(&d, mode).unwrap();
        let body = order.arm(2, 0, Selector::Condition(true)).unwrap();
        assert_eq!(body.rounds(), &[0..1, 1..2]);
        assert_eq!(body.source().rows[0].operation, "core.tensor/add@1");
        assert_eq!(body.source().rows[1].operation, "core.ctrl/state_out@1");
    }
}

#[test]
fn only_the_selected_arm_can_stage_a_write() {
    let mut d = branching();
    for mode in [Serial, Parallel, Retry] {
        for reversed in [false, true] {
            let order = plan_order(&d, mode).unwrap();
            let chosen = order.arm(2, 0, Selector::Condition(!reversed)).unwrap();
            assert_eq!(
                chosen
                    .source()
                    .rows
                    .iter()
                    .filter(|n| n.operation == "core.ctrl/state_out@1")
                    .count(),
                1
            );
            assert!(
                order
                    .arm(2, 0, Selector::Condition(reversed))
                    .unwrap()
                    .rounds()
                    .is_empty()
            );
            assert!(order.arm(2, 0, Selector::Index(0)).is_err());
            d.regions[2].rows[0].children.reverse();
        }
    }
}

#[test]
fn a_retry_must_reconcile_instead_of_issuing_a_second_commit() {
    let d = branching();
    for mode in [Serial, Parallel, Retry] {
        let order = plan_order(&d, mode).unwrap();
        let action = order.commit_plan(&[Output(0, 0), Parameter(3)]).unwrap();
        assert_eq!(
            action,
            if mode == Retry {
                CommitPlan::Reconcile
            } else {
                CommitPlan::JoinThenCommit
            }
        );
    }
}

#[test]
fn no_partial_or_substituted_successor() {
    let d = branching();
    for mode in [Serial, Parallel, Retry] {
        let order = plan_order(&d, mode).unwrap();
        for draft in [
            vec![],
            vec![Output(0, 0)],
            vec![Parameter(3), Output(0, 0)],
            vec![Output(0, 0); 2],
            vec![Output(0, 0), Parameter(3), Parameter(3)],
        ] {
            assert!(matches!(
                order.commit_plan(&draft),
                Err(OrderError::Incomplete)
            ));
        }
    }
}

#[test]
fn no_default_for_an_invalid_switch() {
    let mut d = branching();
    d.regions[2].parameters[0] = scalar(DType::I64);
    d.regions[2].rows[0].operation = "core.ctrl/switch@1".into();
    for mode in [Serial, Parallel, Retry] {
        let order = plan_order(&d, mode).unwrap();
        for bad in [-1, 2, i128::MAX] {
            assert!(matches!(
                order.arm(2, 0, Selector::Index(bad)),
                Err(OrderError::Fault(Fault::SwitchIndexOutside))
            ));
        }
        assert!(
            order
                .arm(2, 0, Selector::Index(1))
                .unwrap()
                .rounds()
                .is_empty()
        );
    }
}

#[test]
fn parallel_rounds_join_before_a_dependent_row() {
    let mut d = chain(DType::F32, Dim::Literal(3));
    let r = &mut d.regions[0];
    let constant = |v: f32| Node {
        operation: "core.tensor/const@1".into(),
        results: r.parameters.clone(),
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(v.to_le_bytes().repeat(3)))],
            instance: None,
        },
        ..Default::default()
    };
    let mut add = r.rows[0].clone();
    add.inputs = vec![Output(0, 0), Output(1, 0)];
    r.rows = vec![constant(2.), constant(3.), add];
    r.yields[0].1 = Output(2, 0);
    let concurrent = plan_order(&d, Parallel).unwrap();
    assert_eq!(concurrent.entry().rounds(), &[0..2, 2..3]);
    for mode in [Serial, Retry] {
        assert_eq!(
            plan_order(&d, mode).unwrap().entry().rounds(),
            &[0..1, 1..2, 2..3]
        );
    }
}
