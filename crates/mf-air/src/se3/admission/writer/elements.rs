//! Test-built signatures and bodies exercise the same admission path as the registry.
use super::*;
use Element::{Concrete, Variable};
fn port(element: Element) -> Port {
    Port {
        ty: Type::Tensor(
            Precision {
                element,
                unit: None,
                floor: None,
            },
            vec![],
        ),
        role: Role::Value,
        name: None,
    }
}
fn region(parameters: Vec<Port>, source: Input) -> Region {
    Region {
        yields: vec![(parameters[0].clone(), source)],
        parameters,
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    }
}
fn definition(two: bool, fixed: bool, domain: Vec<DType>) -> Result<()> {
    let mut builder = Builder::default();
    let x = port(Variable(0));
    let mut sig = Signature {
        elements: vec![
            ElementVariable {
                domain,
                unit_class: None
            };
            if two { 2 } else { 1 }
        ],
        operands: vec![OperandRule::One(x.clone())],
        results: vec![ResultRule::One(x.clone())],
        settings: vec![],
        lengths: vec![],
        constraints: vec![],
        children: ChildRule::Exactly(0),
    };
    let mut body = region(vec![x.clone()], Input::Result(0, 0));
    let mut row = Node {
        results: vec![x.clone()],
        inputs: vec![Input::Parameter(0)],
        ..Default::default()
    };
    if fixed {
        let child = region(vec![port(Concrete(DType::F32))], Input::Parameter(0));
        builder.region(0, &child, false, true)?;
        row.operation = "core.ctrl/call@1".into();
        row.children.push(0);
        let b = &builder.submitted[&(0, builder.ids[&0])].boundary;
        assert_eq!(
            b.bind(std::slice::from_ref(&x.ty), std::slice::from_ref(&x.ty))
                .unwrap_err()
                .kind,
            "ShapeMismatch"
        );
    } else {
        body.parameters.push(port(Variable(1)));
        sig.operands
            .push(OperandRule::One(port(Variable(u64::from(two)))));
        row.operation = "core.scalar/add@1".into();
        row.inputs.push(Input::Parameter(1));
        let add = decode::signature(field(meaning(&row.operation).unwrap().bytes(), 4));
        assert_eq!(
            add.bind(
                &[x.ty.clone(), port(Variable(1)).ty],
                std::slice::from_ref(&x.ty),
                &[],
                &Scope::default()
            )
            .unwrap_err()
            .kind,
            "Unsupported"
        );
    }
    body.rows.push(row);
    let id = builder.region(1, &body, false, true)?;
    let records = builder.records.into_values().collect::<Vec<_>>();
    let checked = regions(&assemble(id, &records)?, false)?;
    let summary = &checked[&id];
    summary
        .choices
        .definition(&sig, &summary.boundary, &unit(1))?;
    claims::body_results(&sig, summary.boundary.yields.len(), None)
}
#[test]
fn one_definition_variable_supplies_both_add_operands() {
    definition(false, false, vec![DType::F32, DType::F16]).unwrap();
}
#[test]
fn independent_definition_variables_must_allow_off_diagonal_pairs() {
    assert_eq!(
        definition(true, false, vec![DType::F32, DType::F16]),
        Err(error("DefinitionInvalid", "binders"))
    );
}
#[test]
fn child_port_must_allow_every_definition_choice() {
    assert_eq!(
        definition(false, true, vec![DType::F32, DType::F16]),
        Err(error("DefinitionInvalid", "binders"))
    );
}
#[test]
fn child_port_allows_singleton_definition() {
    definition(false, true, vec![DType::F32]).unwrap();
}

#[test]
fn submitted_child_inherits_the_unpromised_matmul_cases() {
    let matrix = |element| {
        let mut x = port(element);
        let Type::Tensor(_, axes) = &mut x.ty else {
            unreachable!()
        };
        axes.resize(
            2,
            Axis {
                dim: Dim::Literal(1),
                role: AxisRole::None,
            },
        );
        x
    };
    let x = matrix(Variable(0));
    let mut child = region(vec![x.clone()], Input::Result(0, 0));
    child.rows.push(Node {
        operation: "core.tensor/matmul@1".into(),
        inputs: vec![Input::Parameter(0); 3],
        results: vec![x],
        ..Default::default()
    });
    let mut builder = Builder::default();
    let id = builder.region(0, &child, false, true).unwrap();
    assert!(builder.retained[&id].stops.any());
    for (i, (dtype, expected)) in [(DType::I64, true), (DType::F32, false)]
        .into_iter()
        .enumerate()
    {
        let p = matrix(Concrete(dtype));
        let mut caller = region(vec![p.clone()], Input::Result(0, 0));
        caller.rows.push(Node {
            operation: "core.ctrl/call@1".into(),
            inputs: vec![Input::Parameter(0)],
            children: vec![0],
            results: vec![p],
            ..Default::default()
        });
        let id = builder.region(i + 1, &caller, false, true).unwrap();
        let summary = &builder.retained[&id];
        // A child token forces the call even when its selected body is total.
        assert!(summary.strict);
        assert_eq!(summary.stops.any(), expected);
    }
}
