use mf_reference::{
    Element, Error, Node, Number, Program, ReferenceBudget, Region, Type, reference_with_budget,
};
use std::time::{Duration, Instant};

fn repeated_tensor(n: usize, uses: usize) -> Program {
    let mut main = Region::default();
    main.nodes.push(Node {
        op: "const".into(),
        word: 1f32.to_bits(),
        types: vec![Type::Array(Element::F32, vec![n])],
        results: vec!["x".into()],
        ..Node::default()
    });
    for i in 0..uses {
        main.nodes.push(Node {
            op: "stop_gradient".into(),
            args: vec!["x".into()],
            types: vec![Type::Array(Element::F32, vec![n])],
            results: vec![format!("copy{i}")],
            ..Node::default()
        });
    }
    main.returns.push("x".into());
    Program {
        regions: [("main".into(), main)].into(),
    }
}
#[test]
fn explicit_budget_replaces_the_legacy_cap() {
    let n = (1 << 20) + 1;
    let p = repeated_tensor(n, 0);
    let grant = ReferenceBudget {
        memory_bytes: 128 << 20,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    let report = reference_with_budget(&p, &[], grant).unwrap();
    assert_eq!(report.outputs[0].data.len(), n);
    assert_eq!(report.outputs[0].data[n - 1], Number::Float(1.));
    for short in [
        ReferenceBudget {
            memory_bytes: n * size_of::<Number>() - 1,
            ..grant
        },
        ReferenceBudget {
            deadline: Instant::now(),
            ..grant
        },
    ] {
        assert_eq!(
            reference_with_budget(&p, &[], short).unwrap_err(),
            Error::ReferenceTooLarge
        );
    }
    assert_eq!(
        reference_with_budget(&repeated_tensor(n, 5), &[], grant).unwrap_err(),
        Error::ReferenceTooLarge
    );
}

#[test]
fn repeated_calls_release_local_storage_and_outlive_the_old_fuel() {
    // Each call visits over a million elements and returns just the sum.
    let mut body = repeated_tensor(1 << 20, 0).regions.remove("main").unwrap();
    let scalar = Type::Array(Element::F32, vec![]);
    body.nodes.push(Node {
        op: "const".into(),
        types: vec![scalar.clone()],
        results: vec!["start".into()],
        ..Node::default()
    });
    body.nodes.push(Node {
        op: "reduce_sum".into(),
        word: 1,
        args: vec!["x".into(), "start".into()],
        types: vec![scalar.clone()],
        results: vec!["sum".into()],
        ..Node::default()
    });
    body.returns = vec!["sum".into()];
    let mut main = Region::default();
    for i in 0..17 {
        let result = format!("sum{i}");
        main.nodes.push(Node {
            op: "call".into(),
            regions: vec!["body".into()],
            types: vec![scalar.clone()],
            results: vec![result.clone()],
            ..Node::default()
        });
        main.returns.push(result);
    }
    let p = Program {
        regions: [("main".into(), main), ("body".into(), body)].into(),
    };
    let grant = ReferenceBudget {
        memory_bytes: 96 << 20,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    let result = reference_with_budget(&p, &[], grant).unwrap();
    assert_eq!(result.outputs.len(), 17);
    assert!(
        result
            .outputs
            .iter()
            .all(|t| t.data[..] == [Number::Float(1048576.)])
    );
}
