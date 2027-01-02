use super::{Block, IdentityRule, RewriteScope, RuleError, Target, W2Class, apply, source};
use mf_air::{
    se3::{Input, Node, Region},
    v3_types::{
        Attributes, DType, Element, Interface, Observation, Port, Precision, Role, Setting, Type,
    },
};

fn add() -> mf_air::se3::Program {
    let p = Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F16),
                floor: None,
                unit: None,
            },
            vec![],
        ),
        role: Role::Value,
        name: None,
    };
    let seed = Node {
        operation: "core.tensor/const@1".into(),
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(vec![0, 0]))],
            instance: None,
        },
        results: vec![p.clone()],
        ..Default::default()
    };
    let op = Node {
        operation: "core.tensor/add@1".into(),
        inputs: vec![Input::Parameter(0), Input::Result(0, 0)],
        results: vec![p.clone()],
        ..Default::default()
    };
    mf_air::se3::Program {
        regions: vec![Region {
            parameters: vec![p.clone()],
            rows: vec![seed, op],
            yields: vec![(p, Input::Result(1, 0))],
            interface: Interface {
                observations: vec![Observation::Completion],
                entry: vec![],
            },
            ..Default::default()
        }],
    }
}
#[test]
fn obligation_resolution_cannot_select_the_candidate() {
    let d = add();
    let scope = RewriteScope {
        domain: [1; 32],
        observations: [2; 32],
    };
    let original = crate::compiler::analyse::<crate::compiler::Facts>(&d)
        .unwrap()
        .root;
    let (root, _, class, obs) = apply(&d, IdentityRule::AddPositiveZero, 1, scope, |proposal| {
        assert_ne!(proposal.candidate, original);
        assert_eq!(proposal.scope, scope);
        Ok(Vec::new())
    })
    .unwrap();
    assert_eq!(root, original);
    assert_eq!(class, W2Class::Three);
    assert!(obs.is_empty());
    assert!(
        apply(&d, IdentityRule::AddPositiveZero, 1, scope, |_| Err(
            RuleError::Effect
        ))
        .is_err()
    );
}

#[test]
fn an_uncovered_operation_survives_the_handler() {
    let d = add();
    let root = crate::compiler::analyse::<crate::compiler::Facts>(&d)
        .unwrap()
        .root;
    assert!(
        matches!(source(&d,root,Target::Rust,100_000),Err(Block::Unsupported(name)) if name=="core.tensor/add@1")
    );
}
