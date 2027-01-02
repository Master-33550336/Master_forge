use super::{
    super::{Facts, IdentityRule, RewriteScope, RuleClass, RuleError, W2Class, analyse, apply},
    Input, Node, Region, se3, vector,
};
use IdentityRule::{AddPositiveZero, MultiplyOne};
use mf_air::v3_types::{Attributes, DType, Dim, Interface, Observation, Setting};

fn identity_input(name: &str, words: &[u16]) -> se3::Program {
    let p = vector(DType::F16, Dim::Literal(words.len() as i64));
    let literal = Node {
        operation: "core.tensor/const@1".into(),
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(
                words.iter().flat_map(|w| w.to_le_bytes()).collect(),
            ))],
            instance: None,
        },
        results: vec![p.clone()],
        ..Default::default()
    };
    let op = Node {
        operation: name.into(),
        inputs: vec![Input::Parameter(0), Input::Result(0, 0)],
        results: vec![p.clone()],
        ..Default::default()
    };
    se3::Program {
        regions: vec![Region {
            parameters: vec![p.clone()],
            rows: vec![literal, op],
            yields: vec![(p, Input::Result(1, 0))],
            interface: Interface {
                observations: vec![Observation::Completion],
                entry: vec![],
            },
            ..Default::default()
        }],
    }
}

fn scope() -> RewriteScope {
    RewriteScope {
        domain: [1; 32],
        observations: [2; 32],
    }
}

#[test]
fn negative_zero_keeps_the_add_in_the_selected_design() {
    // Round to nearest: (-0) + (+0) produces +0. The identity keeps -0.
    assert_ne!((-0.0f32 + 0.0f32).to_bits(), (-0.0f32).to_bits());
    let design = identity_input("core.tensor/add@1", &[0]);
    let id = analyse::<Facts>(&design).unwrap().root;
    let proposal = apply(&design, AddPositiveZero, 1, scope()).unwrap();
    assert_eq!(proposal.rule_class, RuleClass::IdealEquivalent);
    assert_eq!(proposal.class, W2Class::Three);
    assert_eq!(proposal.selected_root(), id);
    assert_ne!(proposal.candidate, id);
    assert_eq!(analyse::<Facts>(&design).unwrap().root, id);
}

#[test]
fn an_unverified_domain_or_observer_never_authorizes_substitution() {
    for n in [1, 2, 7, 31] {
        let add = identity_input("core.tensor/add@1", &vec![0; n]);
        let mul = identity_input("core.tensor/mul@1", &vec![0x3c00; n]);
        let mut plain = add.clone();
        plain.regions[0].rows.clear();
        plain.regions[0].yields[0].1 = Input::Parameter(0);
        let expected = analyse::<Facts>(&plain).unwrap().root;
        for (rule, root) in [(AddPositiveZero, &add), (MultiplyOne, &mul)] {
            let base = analyse::<Facts>(root).unwrap().root;
            for request in [
                scope(),
                RewriteScope {
                    domain: [3; 32],
                    ..scope()
                },
                RewriteScope {
                    observations: [4; 32],
                    ..scope()
                },
            ] {
                let p = apply(root, rule, 1, request).unwrap();
                assert_eq!(p.candidate, expected);
                assert_eq!(p.scope, request);
                assert_eq!(p.class, W2Class::Three);
                assert_eq!(p.selected_root(), base);
            }
        }
    }
}

#[test]
fn reject_unmatched_rule_wrong_site_or_one_wrong_literal_word() {
    let add = identity_input("core.tensor/add@1", &[0, 0x8000]);
    assert!(matches!(
        apply(&add, AddPositiveZero, 1, scope()),
        Err(RuleError::Constant)
    ));
    assert!(matches!(
        apply(&add, MultiplyOne, 1, scope()),
        Err(RuleError::Pattern)
    ));
    assert!(matches!(
        apply(&add, AddPositiveZero, usize::MAX, scope()),
        Err(RuleError::Pattern)
    ));
    let mul = identity_input("core.tensor/mul@1", &[0x3c00, 0x3c01]);
    assert!(matches!(
        apply(&mul, MultiplyOne, 1, scope()),
        Err(RuleError::Constant)
    ));
    let mut swapped = identity_input("core.tensor/add@1", &[0]);
    swapped.regions[0].rows[1].inputs.reverse();
    assert!(matches!(
        apply(&swapped, AddPositiveZero, 1, scope()),
        Err(RuleError::Pattern)
    ));
}

#[test]
fn preserves_unrelated_results_and_redirects_every_use_in_the_proposal() {
    let mut design = identity_input("core.tensor/add@1", &[0, 0]);
    let region = &mut design.regions[0];
    region.rows.push(Node {
        operation: "core.tensor/mul@1".into(),
        inputs: vec![Input::Result(1, 0), Input::Result(1, 0)],
        results: region.parameters.clone(),
        ..Default::default()
    });
    region
        .yields
        .push((region.parameters[0].clone(), Input::Result(2, 0)));
    region
        .yields
        .push((region.parameters[0].clone(), Input::Result(0, 0)));
    region
        .interface
        .observations
        .resize(3, Observation::Completion);
    let p = apply(&design, AddPositiveZero, 1, scope()).unwrap();
    let mut expected = design.clone();
    let entry = &mut expected.regions[0];
    entry.rows.remove(1);
    entry.rows[1].inputs.fill(Input::Parameter(0));
    entry.yields[0].1 = Input::Parameter(0);
    entry.yields[1].1 = Input::Result(1, 0);
    assert_eq!(p.candidate, analyse::<Facts>(&expected).unwrap().root);
    assert_eq!(p.selected_root(), analyse::<Facts>(&design).unwrap().root);
}

#[test]
fn invalid_input_or_an_unobserved_site_cannot_create_a_proposal() {
    let mut design = identity_input("core.tensor/add@1", &[0]);
    design.regions[0].yields[0].1 = Input::Parameter(0);
    assert!(matches!(
        apply(&design, AddPositiveZero, 1, scope()),
        Err(RuleError::Pattern)
    ));
    design.regions[0].rows[1].inputs[0] = Input::Parameter(1);
    assert!(matches!(
        apply(&design, AddPositiveZero, 1, scope()),
        Err(RuleError::Invalid(_))
    ));
}

#[test]
fn refuses_a_potential_fault_even_if_its_result_is_discarded() {
    let mut design = identity_input("core.tensor/add@1", &[0]);
    let region = &mut design.regions[0];
    let integer = vector(DType::I32, Dim::Literal(1));
    region.parameters.push(integer.clone());
    region.rows.push(Node {
        operation: "core.tensor/add@1".into(),
        inputs: vec![Input::Parameter(1); 2],
        results: vec![integer],
        ..Default::default()
    });
    assert!(matches!(
        apply(&design, AddPositiveZero, 1, scope()),
        Err(RuleError::Effect)
    ));
}
