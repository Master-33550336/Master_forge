use mf_air::inspection::v3_types::{
    Axis, AxisRole, Checks, DType, Dim, Element as E, Precision, Type as Port, VisitLengths,
};
use mf_reference::{
    Element, Error, Number, ReferenceBudget, Tensor, Type,
    v3::{StatePart, StateValue, cast},
};
use std::time::{Duration, Instant};

fn scalar(e: Element, n: Number) -> Tensor {
    Tensor {
        ty: Type::Array(e, vec![]),
        data: [n].into(),
    }
}

#[test]
fn rounded_cast_is_qualified_and_checks_the_rounded_range() {
    let rounded = |x| {
        cast(
            "core.scalar/cast@2",
            Element::U64,
            &Tensor::floats(vec![], [x]),
        )
    };
    let top = 2f64.powi(64);
    for (x, n) in [
        (-0.5, 0),
        (-0.0, 0),
        (0., 0),
        (0.5, 0),
        (1.5, 2),
        (2.5, 2),
        (126.5, 126),
        (126.50002662420047, 127),
        (top.next_down(), (1i128 << 64) - 2048),
    ] {
        let y = rounded(x).unwrap();
        assert_eq!(y.ty, Type::Array(Element::U64, vec![]));
        assert_eq!(&*y.data, &[Number::Int(n)]);
    }
    for x in [
        (-0.5f64).next_down(),
        -0.6,
        top,
        top.next_up(),
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        assert_eq!(rounded(x).unwrap_err(), Error::NotExact);
    }
    let x = Tensor::floats(vec![], [1.5]);
    assert_eq!(
        cast("core.scalar/cast@1", Element::U64, &x).unwrap_err(),
        Error::NotExact
    );
    for name in ["cast", "cast@2", "core.scalar/cast@3", "other/cast@2"] {
        assert_eq!(
            cast(name, Element::U64, &x).unwrap_err(),
            Error::Unsupported(name.into())
        );
    }
    for e in [Element::F16, Element::Bf16, Element::F32, Element::F64] {
        let x = scalar(e, Number::Float(1.5));
        assert_eq!(
            cast("core.scalar/cast@2", Element::U64, &x).unwrap().data[0],
            Number::Int(2)
        );
    }
}

#[test]
fn casts_use_source_words_and_require_scalar_ports() {
    let x = scalar(Element::F16, Number::Float(1.5001));
    let y = cast("core.scalar/cast@1", Element::F16, &x).unwrap();
    assert_eq!(y.data[0], Number::Float(1.5));
    let x = scalar(Element::F16, Number::Float(2.5001));
    let y = cast("core.scalar/cast@2", Element::U64, &x).unwrap();
    assert_eq!(y.data[0], Number::Int(3));
    for (e, bad) in [
        (Element::I64, x),
        (Element::U64, scalar(Element::I64, Number::Int(1))),
        (Element::U64, Tensor::floats(vec![1], [1.])),
        (Element::U64, Tensor::floats(vec![], [])),
    ] {
        assert_eq!(
            cast("core.scalar/cast@2", e, &bad).unwrap_err(),
            Error::ShapeMismatch
        );
    }
}

fn budget() -> ReferenceBudget {
    ReferenceBudget {
        memory_bytes: 4096,
        deadline: Instant::now() + Duration::from_secs(30),
    }
}
fn tensor(e: DType, dims: &[Dim]) -> Port {
    Port::Tensor(
        Precision {
            element: E::Concrete(e),
            floor: e.floating().then_some(e),
            unit: None,
        },
        dims.iter()
            .map(|dim| Axis {
                dim: dim.clone(),
                role: AxisRole::None,
            })
            .collect(),
    )
}
fn lengths() -> VisitLengths {
    Checks::default().entry_values(&[]).unwrap()
}

#[test]
fn read_state_in_part_order_and_replace_it_without_rounding() {
    let ty = Port::State(Box::new(Port::Tuple(vec![
        tensor(DType::F32, &[]),
        Port::Tuple(vec![tensor(DType::U64, &[]), tensor(DType::Bool, &[])]),
    ])));
    let parts = |x| {
        vec![
            StatePart::Tensor(scalar(Element::F32, Number::Float(x))),
            StatePart::Tensor(scalar(Element::U64, Number::Int(u64::MAX.into()))),
            StatePart::Tensor(scalar(Element::Bool, Number::Int(1))),
        ]
    };
    let lengths = lengths();
    let mut state = StateValue::new(&ty, parts(1.), &lengths, budget()).unwrap();
    for _ in 0..2 {
        let [StatePart::Tensor(t), ..] = state.state_read().unwrap() else {
            panic!()
        };
        assert_eq!(t.data[0], Number::Float(1.));
    }
    let x = 1. + 2f64.powi(-24);
    let mut state = state.state_out(parts(x), &lengths, budget()).unwrap();
    let start = state
        .step_start(4, budget(), |s| {
            let [
                StatePart::Tensor(t),
                StatePart::Tensor(i),
                StatePart::Tensor(b),
            ] = s
            else {
                panic!()
            };
            assert_eq!(t.data[0], Number::Float(1.));
            assert_eq!(i.data[0], Number::Int(u64::MAX.into()));
            assert_eq!(b.data[0], Number::Int(1));
            Ok(true)
        })
        .unwrap();
    assert_eq!(start.len(), 3);
    let [StatePart::Tensor(t), ..] = state.state_read().unwrap() else {
        panic!()
    };
    assert_eq!(t.data[0], Number::Float(x));
    assert_eq!(
        state.step_start(4, budget(), |_| Ok(false)).unwrap_err(),
        Error::StartNotLegal(4)
    );
    let tiny = ReferenceBudget {
        memory_bytes: 0,
        ..budget()
    };
    assert_eq!(
        state.step_start(4, tiny, |_| panic!()).unwrap_err(),
        Error::ReferenceTooLarge
    );
}

#[test]
fn state_keys_are_distinct_from_tensors_and_read_once_per_version() {
    let key = Port::Key("threefry2x32".into(), 1);
    let ty = Port::State(Box::new(Port::Tuple(vec![key.clone()])));
    let lengths = lengths();
    let parts = |x| vec![StatePart::Key([x, 0])];
    let mut state = StateValue::new(&ty, parts(1), &lengths, budget()).unwrap();
    assert!(matches!(
        state.state_read().unwrap(),
        [StatePart::Key([1, 0])]
    ));
    assert_eq!(state.state_read().unwrap_err(), Error::KeyReused);
    let mut state = state.state_out(parts(2), &lengths, budget()).unwrap();
    assert!(matches!(
        state.state_read().unwrap(),
        [StatePart::Key([2, 0])]
    ));
    assert!(StateValue::new(&ty, vec![], &lengths, budget()).is_err());
    assert!(StateValue::new(&key, parts(1), &lengths, budget()).is_err());
    let words = Tensor {
        ty: Type::Array(Element::U32, vec![2]),
        data: [Number::Int(1), Number::Int(0)].into(),
    };
    assert!(StateValue::new(&ty, vec![StatePart::Tensor(words)], &lengths, budget()).is_err());
    let vector = Port::State(Box::new(tensor(DType::F64, &[Dim::Literal(2)])));
    let wrong = StatePart::Tensor(Tensor::floats(vec![1], [0.]));
    assert!(StateValue::new(&vector, vec![wrong], &lengths, budget()).is_err());
}

#[test]
fn start_charges_shape_and_both_word_buffers_before_checking_legality() {
    let ty = Port::State(Box::new(tensor(DType::F16, &[Dim::Length(0)])));
    let lengths = Checks::default().entry_values(&[Some(2)]).unwrap();
    let t = Tensor {
        ty: Type::Array(Element::F16, vec![2]),
        data: [Number::Float(-0.0), Number::Float(1. + 2f64.powi(-11))].into(),
    };
    let state = StateValue::new(&ty, vec![StatePart::Tensor(t)], &lengths, budget()).unwrap();
    let total = size_of::<StatePart>() + size_of::<usize>() + 4 * size_of::<Number>();
    let grant = |memory_bytes| ReferenceBudget {
        memory_bytes,
        ..budget()
    };
    let expired = ReferenceBudget {
        deadline: Instant::now(),
        ..grant(total)
    };
    for denied in [grant(total - 1), expired] {
        assert_eq!(
            state.step_start(0, denied, |_| panic!()).unwrap_err(),
            Error::ReferenceTooLarge
        );
    }
    let start = state.step_start(0, grant(total), |_| Ok(true)).unwrap();
    let [StatePart::Tensor(out)] = start.as_slice() else {
        panic!()
    };
    let [Number::Float(z), Number::Float(y)] = *out.data else {
        panic!()
    };
    assert_eq!(z.to_bits(), (-0.0f64).to_bits());
    assert_eq!(y.to_bits(), 1f64.to_bits());
}
