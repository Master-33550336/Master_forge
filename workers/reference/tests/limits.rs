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

fn check_output_storage(p: &Program, bytes: usize) {
    let grant = ReferenceBudget {
        memory_bytes: 1 << 20,
        deadline: Instant::now() + Duration::from_secs(60),
    };
    let report = reference_with_budget(p, &[], grant).unwrap();
    assert_eq!(report.outputs.len(), 1024);
    assert!(
        report
            .outputs
            .iter()
            .all(|x| x.data[..] == [Number::Float(1.)])
    );
    assert!(matches!(
        reference_with_budget(
            p,
            &[],
            ReferenceBudget {
                memory_bytes: bytes,
                ..grant
            }
        ),
        Err(Error::ReferenceTooLarge)
    ));
}

#[test]
fn repeated_scalar_returns_need_their_own_descriptors() {
    let mut p = repeated_tensor(1, 0);
    let main = p.regions.get_mut("main").unwrap();
    main.nodes[0].types = vec![Type::Array(Element::F32, vec![])];
    main.returns = vec!["x".into(); 1024];
    check_output_storage(&p, 1024);
}

#[test]
fn flatten_shared_tuples_charges_each_output() {
    let mut p = repeated_tensor(1, 0);
    let main = p.regions.get_mut("main").unwrap();
    let mut name = String::from("x");
    for i in 0..10 {
        let result = format!("tuple{i}");
        main.nodes.push(Node {
            op: "tuple".into(),
            args: vec![name.clone(), name],
            types: vec![Type::Tuple],
            results: vec![result.clone()],
            ..Node::default()
        });
        name = result;
    }
    main.returns = vec![name];
    check_output_storage(&p, 1024 * size_of::<mf_reference::Tensor>() - 1);
}

#[test]
fn return_and_output_vectors_overlap_in_memory() {
    let mut p = repeated_tensor(1, 0);
    p.regions.get_mut("main").unwrap().returns = vec!["x".into(); 1024];
    check_output_storage(&p, 1024 * size_of::<mf_reference::Tensor>() * 2 - 1);
}

// One rank-eight, single-element tensor. Its data is shared on clone, its
// shape is not. Count the descriptors, dimensions and data separately.
const RANK: usize = 8;
const SHAPE_BYTES: usize = RANK * size_of::<usize>();
const DESCRIPTOR: usize = size_of::<mf_reference::Tensor>();
const COPY_BYTES: usize = DESCRIPTOR + SHAPE_BYTES;
const ENV_ENTRY: usize = size_of::<(&str, mf_reference::Tensor)>();
const ARRAY_ENTRY: usize = ENV_ENTRY + SHAPE_BYTES + size_of::<Number>();

fn ranked_node(op: &str, name: &str, args: &[&str]) -> Node {
    Node {
        op: op.into(),
        args: args.iter().map(|s| s.to_string()).collect(),
        results: vec![name.into()],
        types: vec![Type::Array(Element::F32, vec![1; RANK])],
        ..Node::default()
    }
}

fn boundary(nodes: Vec<Node>, inputs: &[mf_reference::Tensor], bytes: usize, outputs: usize) {
    let returns = nodes.last().unwrap().results.clone();
    let program = Program {
        regions: [("main".into(), Region { nodes, returns })].into(),
    };
    let run = |memory_bytes| {
        reference_with_budget(
            &program,
            inputs,
            ReferenceBudget {
                memory_bytes,
                deadline: Instant::now() + Duration::from_secs(60),
            },
        )
    };
    let report = run(bytes).unwrap();
    assert_eq!(report.outputs.len(), outputs);
    assert_eq!(report.state.len(), inputs.len());
    assert!(matches!(run(bytes - 1), Err(Error::ReferenceTooLarge)));
    if outputs == 512 {
        assert!(matches!(run(86_016), Err(Error::ReferenceTooLarge)));
    }
}

#[test]
fn return_shape_boundary() {
    // The region return and report each own one shape.
    boundary(
        vec![ranked_node("const", "x", &[])],
        &[],
        ARRAY_ENTRY + 2 * COPY_BYTES,
        1,
    );
}

fn ranked_tuple(n: usize) -> Vec<Node> {
    vec![
        ranked_node("const", "x", &[]),
        Node {
            op: "tuple".into(),
            args: vec!["x".into(); n],
            results: vec!["tuple".into()],
            types: vec![Type::Tuple],
            ..Node::default()
        },
    ]
}

#[test]
fn output_shape_boundary() {
    // The returned tuple shares its members. Only the flattened output
    // adds another shape here.
    boundary(
        ranked_tuple(1),
        &[],
        ARRAY_ENTRY + ENV_ENTRY + DESCRIPTOR + 2 * COPY_BYTES,
        1,
    );
}

#[test]
fn state_shape_boundary() {
    let input = mf_reference::Tensor {
        ty: Type::Array(Element::F32, vec![1; RANK]),
        data: vec![Number::Float(1.)].into(),
    };
    boundary(
        vec![
            ranked_node("state_in", "old", &[]),
            ranked_node("const", "x", &[]),
            ranked_node("state_out", "s", &["old", "x"]),
        ],
        &[input],
        3 * ARRAY_ENTRY + 3 * COPY_BYTES,
        1,
    );
}

#[test]
fn tuple_member_shapes_boundary() {
    boundary(
        ranked_tuple(512),
        &[],
        ARRAY_ENTRY + ENV_ENTRY + DESCRIPTOR + 1024 * COPY_BYTES,
        512,
    );
}

#[test]
fn argument_shapes_boundary() {
    // Both arguments coexist with the scratch buffer during the addition.
    boundary(
        vec![
            ranked_node("const", "x", &[]),
            ranked_node("add", "sum", &["x", "x"]),
        ],
        &[],
        2 * ARRAY_ENTRY + 2 * COPY_BYTES + size_of::<Number>(),
        1,
    );
}
