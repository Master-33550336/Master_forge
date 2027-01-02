//! Reference execution for the checked four-row fixture. The driver supplies
//! the order and operand links recovered from the cold record. Log and strict
//! positions are external to the tensor callback.
use mf_air::inspection::v3_types::{
    Axis, AxisRole, Boundary, Control, DType, Dim, Element as E, Precision, Type as Port,
};
use mf_reference::{Element, Error, Number, Tensor, Type, v3};
use std::io;

fn bits(value: &Tensor) -> String {
    let mut result = String::new();
    for x in value.data.iter() {
        let Number::Float(v) = x else {
            panic!("expected f32")
        };
        for byte in (*v as f32).to_le_bytes() {
            result.push_str(&format!("{byte:02x}"));
        }
    }
    result
}

fn run(rows: &[&str], n: usize, yes: bool) {
    let x = Tensor {
        ty: Type::Array(Element::F32, vec![n]),
        data: [-0.0, 1.5, -2.0][..n]
            .iter()
            .copied()
            .map(Number::Float)
            .collect(),
    };
    let selector = Tensor {
        ty: Type::Array(Element::Bool, vec![]),
        data: [Number::Int(yes.into())].into(),
    };
    let vector = Port::Tensor(
        Precision {
            element: E::Concrete(DType::F32),
            floor: None,
            unit: None,
        },
        vec![Axis {
            dim: Dim::Literal(n as i64),
            role: AxisRole::None,
        }],
    );
    let boundary = |count| Boundary {
        parameters: vec![vector.clone(); count],
        yields: vec![vector.clone()],
        ..Default::default()
    };
    let mut calls = Vec::new();
    let mut log = 0;
    let mut strict = 0;
    let mut entry = "-".to_string();
    let mut answer = None;
    let mut visits = vec![];
    for (i, &instruction) in rows.iter().enumerate() {
        visits.push(i.to_string());
        match instruction {
            "same" => {
                let values = v3::run_control(
                    Control::Call,
                    std::slice::from_ref(&x),
                    std::slice::from_ref(&x.ty),
                    &[boundary(1)],
                    |_, _, frame| Ok(frame.to_vec()),
                )
                .unwrap();
                calls.push(values[0].clone());
            }
            "emit" => {
                // Type 01, rank one, then the sole extent and the exact bits.
                entry = format!("{i}:0101{n:02x}{}", bits(&calls[0]));
                log += 1;
                strict += 1;
            }
            "cond" => {
                let result = v3::run_control(
                    Control::Cond,
                    &[selector.clone(), calls[0].clone(), calls[1].clone()],
                    std::slice::from_ref(&x.ty),
                    &[boundary(2), boundary(2)],
                    |arm, _, frame| {
                        if arm == 0 {
                            visits.push(format!("{i}.0.0"));
                            v3::roll(&frame[0], 0, 1)?;
                            strict += 1;
                        }
                        Ok(vec![frame[arm].clone()])
                    },
                );
                match result {
                    Ok(ys) => answer = Some(format!("value:{}", bits(&ys[0]))),
                    Err(e) => {
                        answer = Some(e.kind().to_string());
                        break;
                    }
                }
            }
            _ => panic!("unexpected instruction"),
        }
    }
    println!(
        "{n} {} {} {log} {strict} {entry} {}",
        yes as u8,
        answer.unwrap(),
        visits.join(",")
    );
}

fn competing_faults() {
    let x = Tensor {
        ty: Type::Array(Element::I32, vec![]),
        data: [Number::Int(i32::MAX.into())].into(),
    };
    for (ops, expected) in [
        (["add", "convert"], Error::IntegerOverflow),
        (["convert", "add"], Error::NotExact),
    ] {
        let result = ops.iter().try_for_each(|op| {
            if *op == "add" {
                v3::arithmetic(op, Element::I32, &[x.clone(), x.clone()])?;
            } else {
                v3::arithmetic(op, Element::F32, std::slice::from_ref(&x))?;
            }
            Ok(())
        });
        assert_eq!(result, Err(expected));
    }
}

fn main() {
    mf_reference::arithmetic().unwrap();
    competing_faults();
    let line = io::stdin().lines().next().unwrap().unwrap();
    let rows = line.split_ascii_whitespace().collect::<Vec<_>>();
    assert!(matches!(
        &*rows,
        ["same", "same", "emit", "cond"] | ["same", "same", "cond", "emit"]
    ));
    for yes in [false, true] {
        for n in [0, 1, 3] {
            run(&rows, n, yes);
        }
    }
}
