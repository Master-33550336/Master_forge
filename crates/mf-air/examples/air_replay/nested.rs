use Input::{Parameter as P, Result as Y};
use mf_air::se3::{Input, Node, Program, Region};
use mf_air::v3_types::*;

fn tensor(d: DType, dims: &[Dim]) -> Port {
    Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(d),
                floor: None,
                unit: None,
            },
            dims.iter()
                .cloned()
                .map(|dim| Axis {
                    dim,
                    role: AxisRole::None,
                })
                .collect(),
        ),
        role: Role::Value,
        name: None,
    }
}
fn complete(n: usize) -> Interface {
    Interface {
        observations: vec![Observation::Completion; n],
        entry: vec![],
    }
}

pub fn program(k: u64, order: u8, edit: u8) -> Program {
    let f = tensor(DType::F32, &[]);
    let i = tensor(DType::I32, &[]);
    let boolean = tensor(DType::Bool, &[]);
    let literal = |bits: u32| Node {
        operation: "core.tensor/const@1".into(),
        results: vec![f.clone()],
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(bits.to_le_bytes().to_vec()))],
            instance: None,
        },
        ..Default::default()
    };
    let binary = |op: &str, left, right, result: &Port| Node {
        operation: format!("core.scalar/{op}@1"),
        inputs: vec![left, right],
        results: vec![result.clone()],
        ..Default::default()
    };
    let yes = Region {
        parameters: vec![f.clone(), f.clone()],
        rows: vec![binary("sub", P(0), P(1), &f)],
        yields: vec![(f.clone(), Y(0, 0))],
        interface: complete(1),
        ..Default::default()
    };
    let no = Region {
        parameters: yes.parameters.clone(),
        yields: vec![(f.clone(), P(if edit == 4 { 0 } else { 1 }))],
        interface: complete(1),
        ..Default::default()
    };
    let mut state = f.clone();
    let Type::Tensor(precision, _) = &mut state.ty else {
        unreachable!()
    };
    precision.floor = Some(if edit == 5 { DType::F64 } else { DType::F32 });
    state.ty = Type::State(Box::new(state.ty));
    state.role = Role::State {
        law: StateLaw::Recurrent,
        delay: 2,
    };
    let mut vector = tensor(DType::F32, &[Dim::Length(0)]);
    vector.role = Role::Input;
    let mut x = f.clone();
    x.role = Role::Input;
    let mut w = f.clone();
    w.role = Role::Parameter {
        slot: k + u64::from(edit == 7),
        instance: 0,
    };
    let mut r = Region {
        parameters: vec![x, w, i.clone(), i.clone(), vector, state.clone()],
        starts: vec![Start::Given],
        resets: vec![if edit == 6 {
            Reset::Start
        } else {
            Reset::Zeros
        }],
        states: vec![StateLink {
            parameter: 5,
            yield_index: 2,
        }],
        scope: Scope {
            lengths: vec![Length::Open(Some(Range {
                low: Dim::Literal(0),
                high: Some(Dim::Literal(k as i64 + i64::from(edit == 10))),
            }))],
            constraints: vec![],
        },
        interface: complete(3),
        ..Default::default()
    };
    let reverse = order == 1;
    let children = if reverse { [1, 0] } else { [0, 1] };
    let mut regs = if reverse {
        vec![no, yes]
    } else {
        vec![yes, no]
    };
    let mut leaf = [P(0); 4];
    let sequence = match order {
        0 => [0, 1, 2, 3],
        1 => [3, 2, 1, 0],
        _ => [1, 3, 0, 2],
    };
    for j in sequence {
        if order == 2 || edit == 14 {
            r.rows.push(literal(7));
        }
        leaf[j] = Y(r.rows.len(), 0);
        r.rows.push(match j {
            0 => literal(if edit == 1 { 0x80000000 } else { 0 }),
            1 => literal(if edit == 2 { 0x7fc00002 } else { 0x7fc00001 }),
            _ => Node {
                operation: "core.ctrl/call@1".into(),
                inputs: if j == 2 {
                    vec![P(0), P(1)]
                } else {
                    vec![P(1), P(usize::from(edit == 3))]
                },
                results: vec![f.clone()],
                children: vec![children[0]],
                attributes: Attributes {
                    instance: Some((j - 2) as u64),
                    ..Default::default()
                },
                ..Default::default()
            },
        });
    }
    let selector = Y(r.rows.len(), 0);
    let mut test = binary("lt", P(0), leaf[0], &boolean);
    if edit == 11 {
        test.inputs.reverse();
        test.operation = "core.scalar/ge@1".into();
    }
    r.rows.push(test);
    let mut value = Y(r.rows.len(), 0);
    r.rows.push(Node {
        operation: "core.ctrl/cond@1".into(),
        inputs: vec![selector, leaf[2], leaf[3]],
        results: vec![f.clone()],
        children: children.to_vec(),
        ..Default::default()
    });
    for op in if edit == 8 {
        ["add", "sub"]
    } else {
        ["sub", "add"]
    } {
        if edit != 9 || op != "add" {
            r.rows.push(binary(op, P(2), P(3), &i));
        }
    }
    for j in 0..(16 + k % 113 - 9) {
        let mut row = binary(
            ["add", "sub", "mul"][((k + j) % 3) as usize],
            value,
            P((j % 2) as usize),
            &f,
        );
        if j == 0 && edit == 0 {
            row.inputs.reverse();
        }
        value = Y(r.rows.len(), 0);
        r.rows.push(row);
    }
    r.yields = vec![(f.clone(), value), (f, leaf[1]), (state, P(5))];
    regs.push(r);
    Program { regions: regs }
}
