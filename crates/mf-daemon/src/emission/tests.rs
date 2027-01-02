use mf_air::se3::{
    self,
    Input::{Parameter, Result},
    Node, Region,
};
use mf_air::v3_types::{
    Attributes, Axis, AxisRole, DType, Dim, Element, Interface, Observation, Port, Precision, Role,
    Setting, Type,
};

fn tensor(dims: &[i64]) -> Port {
    Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: None,
                unit: None,
            },
            dims.iter()
                .map(|&n| Axis {
                    dim: Dim::Literal(n),
                    role: AxisRole::None,
                })
                .collect(),
        ),
        role: Role::Value,
        name: None,
    }
}

// The library scan has one zero-initialized carry. Its body yields x first,
// then the result of three separate arithmetic operations on x and old lag.
fn two_tap(len: i64, width: usize) -> se3::Program {
    let vector = tensor(&[width as i64]);
    let series = tensor(&[len, width as i64]);
    let constant = |word: f32| Node {
        operation: "core.tensor/const@1".into(),
        attributes: Attributes {
            settings: vec![Some(Setting::Literal(word.to_le_bytes().repeat(width)))],
            instance: None,
        },
        results: vec![vector.clone()],
        ..Default::default()
    };
    let binary = |name: &str, a, b| Node {
        operation: name.into(),
        inputs: vec![a, b],
        results: vec![vector.clone()],
        ..Default::default()
    };
    let interface = Interface {
        observations: vec![Observation::Completion; 2],
        entry: vec![],
    };
    let body = Region {
        parameters: vec![vector.clone(), vector.clone()],
        rows: vec![
            constant(3.0),
            binary("core.tensor/mul@1", Result(0, 0), Parameter(1)),
            binary("core.tensor/add@1", Result(1, 0), Parameter(0)),
            constant(4.0),
            binary("core.tensor/div@1", Result(2, 0), Result(3, 0)),
        ],
        yields: vec![
            (vector.clone(), Parameter(1)),
            (vector.clone(), Result(4, 0)),
        ],
        interface: interface.clone(),
        ..Default::default()
    };
    let one = Some(Setting::Number(DType::U64, 1u64.to_le_bytes().to_vec()));
    let scan = Node {
        operation: "core.ctrl/scan@1".into(),
        inputs: vec![Result(0, 0), Parameter(0)],
        children: vec![0],
        attributes: Attributes {
            settings: vec![
                one.clone(),
                one,
                Some(Setting::Number(DType::U8, vec![0])),
                Some(Setting::Number(DType::Bool, vec![0])),
            ],
            instance: None,
        },
        results: vec![vector.clone(), series.clone()],
    };
    let root = Region {
        parameters: vec![series.clone()],
        rows: vec![constant(0.0), scan],
        yields: vec![(vector, Result(1, 0)), (series, Result(1, 1))],
        interface,
        ..Default::default()
    };
    se3::Program {
        regions: vec![body, root],
    }
}

#[test]
fn checked_scan_and_wrong_carry() {
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    for len in [0, 3] {
        let mut design = two_tap(len, 4);
        let pins = std::slice::from_ref(&pin);
        let bytes = design.encode(pins, &Default::default()).unwrap();
        se3::read_program(&bytes, pins).unwrap();
        design.regions[0].parameters[0] = tensor(&[5]);
        assert!(design.encode(pins, &Default::default()).is_err());
    }
}

#[test]
fn serial_scalar_scan() {
    for (len, width) in [(3, 4), (0, 4), (7, 5)] {
        let design = two_tap(len, width);
        let plan = super::plan(&design).unwrap();
        assert_eq!(plan.rounds(), len as usize);
        assert_eq!(plan.width(), width);
        assert_eq!(plan.arithmetic(), ["mul", "add", "div"]);
        assert_eq!(plan.carry(), 1);
        let mut bad = design.clone();
        bad.regions[0].parameters[0] = tensor(&[6]);
        assert!(super::plan(&bad).is_err());
    }
}

#[test]
fn ordered_operands_and_successor() {
    use super::scan::Step::{Binary, Literal};
    let design = two_tap(3, 4);
    let scan = super::plan(&design).unwrap();
    assert_eq!(scan.initial, [0; 16]);
    assert!(!scan.reverse);
    assert_eq!(scan.output, 6);
    let [
        Literal(a),
        Binary("mul", 2, 1),
        Binary("add", 3, 0),
        Literal(b),
        Binary("div", 4, 5),
    ] = scan.steps.as_slice()
    else {
        panic!("incorrect operation or operand order")
    };
    assert_eq!(*a, 3_f32.to_le_bytes().repeat(4));
    assert_eq!(*b, 4_f32.to_le_bytes().repeat(4));

    let mut revised = design.clone();
    revised.regions[0].rows[1].inputs.reverse();
    revised.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![1]));
    let other = super::plan(&revised).unwrap();
    assert!(other.reverse);
    assert_ne!(other.root, scan.root);
    assert!(matches!(other.steps[1], Binary("mul", 1, 2)));
}

#[test]
fn unsupported_body_names_its_first_operation() {
    let mut design = two_tap(3, 4);
    let row = &mut design.regions[0].rows[1];
    row.operation = "core.tensor/square@1".into();
    row.inputs.truncate(1);
    assert!(matches!(super::plan(&design),
        Err(super::ScanError::Unsupported(name)) if name == "core.tensor/square@1"));
}

#[test]
fn scan_cost_counts_only_executed_rounds() {
    use crate::compiler::{Facts, analyse};
    for len in [0, 3, 7] {
        let design = two_tap(len, 4);
        let report = analyse::<Facts>(&design).unwrap();
        assert_eq!(report.regions()[0].flops, Some(12));
        assert_eq!(report.entry().flops, Some(12 * len as u64));
    }
}

#[test]
fn scan_preallocates_a_single_body_frame() {
    use crate::compiler::{OrderMode, PoolLimits, plan_order, plan_state};
    for n in [0, 1, 100] {
        let d = two_tap(n, 4);
        let order = plan_order(&d, OrderMode::Serial).unwrap();
        let limits = PoolLimits {
            alignment: 16,
            capacity: 4096,
            reserved: 0,
        };
        let memory = plan_state(order.root(), &order, 4096, limits).unwrap();
        let frame = memory.entry().children[1].as_ref().unwrap();
        assert_eq!(frame.end - frame.start, 64);
        assert_eq!(memory.required(), 32 * n as u64 + 32 + 64);
    }
}

#[test]
fn replanning_compares_every_ordered_step_and_word() {
    let design = two_tap(3, 4);
    let mut again = design.clone();
    let first = super::plan(&design).unwrap();
    assert_eq!(first, super::plan(&again).unwrap());
    again.regions[0].rows[1].inputs.reverse();
    assert_ne!(first, super::plan(&again).unwrap());
    again.regions[0].rows[1].inputs.reverse();
    again.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![1]));
    assert_ne!(first, super::plan(&again).unwrap());
    again.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![0]));
    again.regions[0].rows[0].attributes.settings[0] =
        Some(Setting::Literal(2f32.to_le_bytes().repeat(4)));
    assert_ne!(first, super::plan(&again).unwrap());
}

#[test]
fn scalar_source_is_repeatable_and_checked_before_reads() {
    for (len, width) in [(3, 1), (0, 3), (7, 5), (4, 0)] {
        let d = two_tap(len, width);
        let p = super::plan(&d).unwrap();
        let package = super::rust(&p, 100_000).unwrap();
        assert_eq!(super::rust(&p, 100_000).unwrap(), package);
        let src = &package.source;
        assert!(src.starts_with("pub mod support;\npub fn entry<W: support::Words>("));
        assert!(src.ends_with("Ok(())\n}\n"));
        assert_eq!(src.matches("support::need(").count(), 3);
        assert_eq!(src.matches("support::write(").count(), width * 2);
        if width > 0 {
            assert!(src.rfind("support::need(").unwrap() < src.find("support::read(").unwrap());
            assert!(src.find("W::mul32").unwrap() < src.find("W::add32").unwrap());
            assert!(src.find("W::add32").unwrap() < src.find("W::div32").unwrap());
            assert!(src.contains("W::bits32(0x40400000)"));
        }
        assert!(super::rust(&p, src.len() + package.support.len() - 1).is_err());
        assert!(super::rust(&p, src.len() + package.support.len()).is_ok());
        for text in [src.as_str(), package.support] {
            assert!(
                !["unsafe", "mf_", "master_forge", "extern crate"]
                    .iter()
                    .any(|bad| text.contains(bad))
            );
        }
        if width == 1 {
            println!("{src}");
        }
    }
}

#[test]
fn named_state_graphs_keep_prefill_and_operand_order() {
    use super::{Lowering, Source, Target};
    let d = two_tap(7, 5);
    let plan = super::plan(&d).unwrap();
    for target in [Target::Onnx, Target::StableHlo, Target::Rust] {
        assert!(target.supports(&d).is_ok());
        let package = target.emit(&plan, 100_000).unwrap();
        assert_eq!(target.emit(&plan, 100_000).unwrap(), package);
        assert!(target.emit(&plan, 0).is_err());
        match package {
            Source::Onnx(graph) => {
                assert_eq!(graph.opset, 18);
                assert_eq!(graph.prefill.words, &[0; 20]);
                assert_eq!(graph.prefill.name, "state_out");
                assert_eq!(graph.inputs[0].name, "state_in");
                assert_eq!(graph.outputs[0].name, "state_out");
                assert_eq!(graph.outputs[1].name, "output");
                assert_eq!(graph.inputs[1].width, 5);
                assert_eq!(
                    graph.nodes.iter().map(|n| n.op).collect::<Vec<_>>(),
                    ["Mul", "Add", "Div", "Identity", "Identity"]
                );
                assert_eq!(graph.nodes[1].args, ["v3", "state_in"]);
                assert_eq!(graph.nodes[3].args, ["frame"]);
                assert_eq!(graph.nodes[4].args, ["v6"]);
                assert_eq!(graph.rounds, 7);
                assert!(!graph.reverse);
            }
            Source::StableHlo(graph) => {
                assert!(graph.module.contains("func.func @prefill("));
                assert!(
                    graph.module.contains(
                        "func.func @step(%state_in: tensor<5xf32>, %frame: tensor<5xf32>"
                    )
                );
                assert!(graph.module.contains("stablehlo.add %v3, %state_in"));
                assert!(graph.module.contains("return %state_out, %output"));
                assert_eq!(graph.rounds, 7);
            }
            Source::Rust(package) => assert_eq!(package, super::rust(&plan, 100_000).unwrap()),
        }
    }
}

#[test]
fn graph_words_and_direction_are_preserved() {
    use super::{Lowering, Source, Target};
    let mut d = two_tap(0, 1);
    d.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![1]));
    d.regions[0].rows[0].attributes.settings[0] =
        Some(Setting::Literal((-0f32).to_le_bytes().into()));
    let p = super::plan(&d).unwrap();
    let Source::StableHlo(h) = Target::StableHlo.emit(&p, 5000).unwrap() else {
        panic!()
    };
    assert!(h.reverse && h.rounds == 0);
    assert!(h.module.contains("0x00000080"));
    assert!(Target::StableHlo.emit(&p, h.module.len() - 1).is_err());
    let Source::Onnx(g) = Target::Onnx.emit(&p, 5000).unwrap() else {
        panic!()
    };
    assert!(g.reverse && g.rounds == 0);
    assert_eq!(g.initializers[0].words, (-0f32).to_le_bytes());
}

#[test]
fn r2_extra_operation_has_a_name() {
    let mut d = two_tap(3, 1);
    let outer = &mut d.regions[1];
    outer.rows.push(Node {
        operation: "core.tensor/square@1".into(),
        inputs: vec![Result(1, 1)],
        results: vec![outer.yields[1].0.clone()],
        ..Default::default()
    });
    outer.yields[1].1 = Result(2, 0);
    assert!(
        matches!(super::plan(&d),Err(super::ScanError::Unsupported(name)) if name=="core.tensor/square@1")
    );
}

#[test]
fn r2_onnx_retained_storage_fits_the_budget() {
    use super::{Initializer, Lowering, Source, Target};
    let d = two_tap(3, 1);
    let p = super::plan(&d).unwrap();
    let Source::Onnx(g) = Target::Onnx.emit(&p, 5000).unwrap() else {
        panic!()
    };
    let retained = size_of_val(&*g)
        + g.nodes.capacity() * size_of::<super::Node>()
        + g.initializers.capacity() * size_of::<Initializer>()
        + g.nodes
            .iter()
            .map(|n| {
                n.output.capacity()
                    + n.args.capacity() * size_of::<String>()
                    + n.args.iter().map(String::capacity).sum::<usize>()
            })
            .sum::<usize>()
        + g.initializers
            .iter()
            .chain([&g.prefill])
            .map(|a| a.words.capacity() + a.name.capacity())
            .sum::<usize>();
    assert!(Target::Onnx.emit(&p, retained - 1).is_err());
    assert!(Target::Onnx.emit(&p, retained).is_ok());
}

#[test]
fn scan_schedule_keeps_the_body_operand_order_and_yields() {
    use crate::compiler::{
        Binding, Bindings, OrderMode, RecordLimits, compile_schedule, plan_order, search::Block,
    };
    use mf_types::records::{CutKind, Instruction, OperationForm, Placement};
    struct Pins;
    impl Bindings for Pins {
        fn resolve(
            &self,
            _: se3::Digest,
            _: se3::Digest,
            part: Binding<'_>,
        ) -> std::result::Result<se3::Digest, Block> {
            match part {
                Binding::LoopBody(_, range, inputs, results) => {
                    assert_eq!(range, 1..6);
                    assert_eq!(inputs.len(), 2);
                    assert_eq!(results[0], inputs[1]);
                    assert_ne!(results[1], inputs[1]);
                }
                Binding::Settings(_, _, n) if n.operation == "core.ctrl/scan@1" => {
                    let Some(Setting::Number(_, direction)) = &n.attributes.settings[3] else {
                        panic!()
                    };
                    return Ok([direction[0]; 32]);
                }
                _ => (),
            }
            Ok([1; 32])
        }
    }
    let lower = |d: &se3::Program| {
        let order = plan_order(d, OrderMode::Serial).unwrap();
        let placement = Placement {
            buffers: vec![],
            transfers: vec![],
            fences: vec![],
            tasks: vec![],
            target: [2; 32],
            support: vec![],
            providers: vec![],
        };
        compile_schedule(
            &order,
            [3; 32],
            [4; 32],
            placement,
            &Pins,
            RecordLimits {
                bytes: 100_000,
                depth: 64,
            },
        )
        .unwrap()
    };
    let mut d = two_tap(3, 2);
    let p = lower(&d);
    assert_eq!(p, lower(&d));
    assert_eq!(p.maps.sites.len(), 7);
    let pins = [se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap()];
    let bytes = d.encode(&pins, &Default::default()).unwrap();
    let regions = se3::read_regions(&bytes, &pins, &Default::default()).unwrap();
    assert_eq!(regions.len(), 8);
    assert!(
        regions
            .keys()
            .all(|id| p.maps.source_closure.0.contains(id))
    );
    assert_eq!(p.maps.cuts.len(), p.maps.live_maps.len());
    assert!(p.maps.cuts.iter().any(|c| c.kind == CutKind::LoopHead));
    let Instruction::Interpreted(scan) = p.arithmetic.instructions.last().unwrap() else {
        panic!()
    };
    assert_eq!(scan.form, OperationForm::Scan);
    assert_eq!(scan.results, p.arithmetic.results);
    d.regions[0].rows[1].inputs.reverse();
    assert_ne!(p.schedule_id, lower(&d).schedule_id);
    d.regions[0].rows[1].inputs.reverse();
    d.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![1]));
    assert_ne!(p.schedule_id, lower(&d).schedule_id);
    d.regions[1].rows[1].attributes.settings[3] = Some(Setting::Number(DType::Bool, vec![0]));
    d.regions[0].rows[0].attributes.settings[0] =
        Some(Setting::Literal(2f32.to_le_bytes().repeat(2)));
    assert_ne!(p.schedule_id, lower(&d).schedule_id);
}

#[test]
fn r3_unsupported_comparison_precedes_its_boolean_result() {
    let mut d = two_tap(3, 1);
    let b = &mut d.regions[0];
    let mut flag = tensor(&[1]);
    let Type::Tensor(p, _) = &mut flag.ty else {
        panic!()
    };
    p.element = Element::Concrete(DType::Bool);
    b.rows = vec![
        Node {
            operation: "core.tensor/lt@1".into(),
            inputs: vec![Parameter(0), Parameter(1)],
            results: vec![flag],
            ..Default::default()
        },
        Node {
            operation: "core.tensor/where@1".into(),
            inputs: vec![Result(0, 0), Parameter(0), Parameter(1)],
            results: vec![tensor(&[1])],
            ..Default::default()
        },
    ];
    b.yields[1].1 = Result(1, 0);
    let super::ScanError::Unsupported(name) = super::plan(&d).unwrap_err() else {
        panic!("expected an unsupported operation")
    };
    assert_eq!(name, "core.tensor/lt@1");
}
