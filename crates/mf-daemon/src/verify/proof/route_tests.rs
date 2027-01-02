use super::super::{
    obligations::{Class, Evidence},
    policy::{Action, Preset},
};
use super::*;
use Method::{Direct, Enumeration, Lemma, Proof, SolverSearch};

fn offer(method: Method, result: Evidence, cost: Option<u64>) -> Offer {
    Offer {
        method,
        result,
        cost,
        version: 1,
    }
}

#[test]
fn price_only_orders_methods_that_can_discharge_the_current_duty() {
    let proof = Evidence::Kernel {
        g1_to_g4: true,
        six_kernels: true,
        workload: false,
        numerical: false,
    };
    let partial = Evidence::Kernel {
        g1_to_g4: true,
        six_kernels: false,
        workload: false,
        numerical: false,
    };
    let mut choices = [
        offer(SolverSearch, Evidence::Solver, Some(0)),
        offer(Enumeration, Evidence::Enumeration, Some(7)),
        offer(Proof, proof, Some(9)),
        offer(Lemma, partial, Some(8)),
        offer(Direct, Evidence::Replay, None),
    ];
    let select = |p, choices: &[Offer], budget| {
        route(p, Action::Compile, Class::Structural, choices, budget).map(|o| o.method)
    };
    assert_eq!(select(Preset::Balanced, &choices, 9), Some(Enumeration));
    assert_eq!(select(Preset::Strict, &choices, 9), Some(Proof));
    assert_eq!(select(Preset::Strict, &choices, 8), None);
    choices[2].cost = Some(1);
    assert_eq!(select(Preset::Balanced, &choices, 9), Some(Proof));
    choices[1].cost = Some(1);
    assert_eq!(select(Preset::Balanced, &choices, 9), Some(Enumeration));
    for o in &mut choices {
        o.cost = None;
    }
    assert_eq!(select(Preset::Balanced, &choices, 9), Some(Direct));
    assert_eq!(
        route(
            Preset::Balanced,
            Action::Train,
            Class::Causality,
            &choices,
            9
        )
        .unwrap()
        .method,
        Lemma
    );
    assert!(
        route(
            Preset::Balanced,
            Action::Train,
            Class::Causality,
            &choices[..2],
            9
        )
        .is_none()
    );
}

#[test]
fn numerical_routes_need_the_workload_and_its_number_check() {
    let select = |choices: &[Offer], budget| {
        route(
            Preset::Strict,
            Action::Train,
            Class::Numerical,
            choices,
            budget,
        )
        .map(|o| o.version)
    };
    let direct = |workload, numerical| {
        offer(
            Direct,
            Evidence::Eve {
                workload,
                numerical,
            },
            Some(2),
        )
    };
    let mut choices = [
        direct(true, false),
        direct(false, true),
        direct(true, true),
        direct(true, true),
    ];
    choices[2].version = 3;
    choices[3].version = 2;
    assert_eq!(select(&choices, 2), Some(2));
    assert_eq!(select(&choices[..2], 3), None);
    assert_eq!(select(&choices, 0), None);
    assert_eq!(select(&[], 3), None);
    assert!(
        route(
            Preset::Strict,
            Action::Compile,
            Class::Numerical,
            &choices,
            3
        )
        .is_none()
    );
}
