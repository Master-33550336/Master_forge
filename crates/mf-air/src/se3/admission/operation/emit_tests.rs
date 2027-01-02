use super::*;
use boundary::{sum, unit};

fn scalar(element: Element) -> Type {
    Type::Tensor(
        Precision {
            element,
            floor: None,
            unit: None,
        },
        vec![],
    )
}
fn port(element: Element) -> Port {
    Port {
        ty: scalar(element),
        role: Role::Value,
        name: None,
    }
}
fn view(index: u64) -> Vec<u8> {
    let groups = sum(5, &[&sum(3, &[&unit(2)]), &tuple(&[])]);
    sum(0, &[&index.to_le_bytes(), &groups])
}
fn table(arguments: &[Vec<u8>]) -> Vec<u8> {
    let gives = sum(2, &[&unit(3)]);
    let emit = sum(4, &[&unit(0), &boundary::list(arguments)]);
    let rule = sum(
        3,
        &[&tuple(&[&2u64.to_le_bytes(), &tuple(&[&gives, &emit])])],
    );
    let mut fields = items(meaning("core.tensor/reshape@1").unwrap().bytes()).collect::<Vec<_>>();
    fields[6] = &rule;
    tuple(&fields)
}
#[test]
fn table_body_arithmetic_uses_the_emitted_order() {
    use Element::{Concrete, Variable};
    let domain = ElementVariable {
        domain: vec![DType::F64, DType::I32],
        unit_class: None,
    };
    let sig = Signature {
        elements: vec![domain.clone(), domain],
        operands: vec![
            OperandRule::One(port(Variable(0))),
            OperandRule::One(port(Variable(1))),
        ],
        results: vec![ResultRule::One(port(Variable(0)))],
        lengths: vec![],
        constraints: vec![],
        settings: vec![],
        children: ChildRule::Exactly(0),
    };
    for position in [0, 1] {
        let m = table(&[view(position), view(1 - position)]);
        let mut body = Summary::default();
        body.boundary.parameters = vec![scalar(Variable(0)), scalar(Variable(1))];
        body.boundary.yields = vec![scalar(Variable(position))];
        body.stops
            .add("add", Variable(position), Variable(position));
        let row = Row {
            m: &m,
            sig: &sig,
            body: Some(&body),
            children: vec![],
            settings: &[],
        };
        let mut cases = vec![];
        for (a, b) in [
            (DType::F64, DType::I32),
            (DType::I32, DType::F64),
            (DType::I32, DType::I32),
            (DType::F64, DType::F64),
        ] {
            let args = [scalar(Concrete(a)), scalar(Concrete(b))];
            let (_, stops) = row
                .check(
                    &args,
                    &args[..1],
                    &Boundary::default(),
                    None,
                    &mut Choices::default(),
                )
                .unwrap();
            cases.push(stops.any());
        }
        assert_eq!(
            cases,
            [false, true, true, false],
            "body parameter {position}"
        );
    }
}

#[test]
fn emit_can_duplicate_or_omit_inputs_and_supply_new_types() {
    use Element::Concrete;
    let literal = sum(0, &[&0i64.to_le_bytes()]);
    let argument = sum(1, &[&unit(5), &literal]);
    let m = table(&[view(1), argument, view(1), view(2)]);
    let mut b = Boundary::default();
    for i in 0..4 {
        b.parameters.push(scalar(Element::Variable(i)));
    }
    let args = [scalar(Concrete(DType::F64)), scalar(Concrete(DType::I64))];
    assert_eq!(
        variables(&b, field(&m, 6), &args, &[]).unwrap(),
        [
            Concrete(DType::I64),
            Concrete(DType::I32),
            Concrete(DType::I64),
            Concrete(DType::U32)
        ]
    );
}
