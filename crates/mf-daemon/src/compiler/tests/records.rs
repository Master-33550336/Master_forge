use super::{
    super::{
        CompileChecks, Facts, OrderMode, PoolLimits, RecordLimits, analyse, compile,
        compile_schedule, current_support, plan_order, plan_state, search,
    },
    chain, se3,
};
use mf_air::v3_types::{DType, Dim};
use mf_types::records as r;

const D: [u8; 32] = [1; 32];
const LIMIT: RecordLimits = RecordLimits {
    bytes: 100_000,
    depth: 64,
};
fn resolved() -> (r::Arithmetic, r::Placement, r::ProgramMaps) {
    let ar = r::Arithmetic {
        domain: D,
        inputs: vec![],
        results: vec![],
        instructions: vec![],
        selection_rule: D,
        fault_order: D,
        effect_order: D,
        commit_order: D,
        stop_order: D,
        implementation_modes: vec![],
        options: D,
    };
    let place = r::Placement {
        buffers: vec![],
        transfers: vec![],
        fences: vec![],
        tasks: vec![],
        target: D,
        support: vec![],
        providers: vec![],
    };
    let maps = r::ProgramMaps {
        source_closure: r::NonEmpty(vec![D]),
        entry: D,
        variant: D,
        observer: D,
        sites: vec![],
        cuts: vec![],
        live_maps: vec![],
        transfer_maps: vec![],
        invariants: vec![],
        premises: vec![],
        measures: vec![],
        construction_rules: vec![],
    };
    (ar, place, maps)
}
#[test]
fn schedule_and_program_use_different_preimages() {
    let mut parts = resolved();
    let a = compile_schedule(parts.clone(), LIMIT).unwrap();
    let a_id = a.program_id(LIMIT.bytes, LIMIT.depth).unwrap();
    parts.1.providers.push(D);
    let b = compile_schedule(parts.clone(), LIMIT).unwrap();
    assert_eq!(a.schedule_id, b.schedule_id);
    assert_ne!(a_id, b.program_id(LIMIT.bytes, LIMIT.depth).unwrap());
    parts.0.fault_order = [2; 32];
    let c = compile_schedule(parts.clone(), LIMIT).unwrap();
    assert_ne!(a.schedule_id, c.schedule_id);
    assert!(compile_schedule(parts, RecordLimits { bytes: 1, ..LIMIT }).is_err());
}
#[test]
fn single_pool_binding_uses_planned_offsets_and_rejects_an_old_grant() {
    let d = chain(DType::F32, Dim::Literal(3));
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    let p = plan_state(
        order.root(),
        &order,
        40,
        PoolLimits {
            alignment: 16,
            capacity: 40,
            reserved: 4,
        },
    )
    .unwrap();
    let mut buffers = vec![
        r::PhysicalBuffer {
            id: 0,
            format: "f32".into(),
            offset: 0,
            strides: vec![4],
            lifetime: D,
            capacity: 12,
            alignment: 16,
            readers: vec![],
            alias_rights: D,
            ownership: D
        };
        3
    ];
    for (i, b) in buffers.iter_mut().enumerate() {
        b.id = i as u64;
    }
    let mut cap = r::Capacity {
        device: D,
        pool: "host".into(),
        required_bytes: 0,
        available_bytes: 32,
    };
    p.bind_pool(&mut buffers, &mut cap).unwrap();
    assert_eq!(cap.required_bytes, 32);
    assert_eq!(
        buffers.iter().map(|b| b.offset).collect::<Vec<_>>(),
        [0, 16, 0]
    );
    cap.available_bytes = 31;
    assert!(p.bind_pool(&mut buffers, &mut cap).is_err());
    cap.available_bytes = 32;
    buffers[2].id = 0;
    assert!(p.bind_pool(&mut buffers, &mut cap).is_err());
    buffers[2].id = 2;
    buffers[1].alignment = 32;
    assert!(p.bind_pool(&mut buffers, &mut cap).is_err());
}
#[test]
fn support_is_current_for_one_query_device_and_driver() {
    let mut reply = r::RegionSupport {
        query: D,
        inventory_epoch: 8,
        device: D,
        driver: D,
        answer: r::Support::Yes(D),
    };
    assert!(current_support(&reply, D, 8, D, D));
    assert!(!current_support(&reply, D, 9, D, D));
    assert!(!current_support(&reply, [2; 32], 8, D, D));
    assert!(!current_support(&reply, D, 8, [2; 32], D));
    assert!(!current_support(&reply, D, 8, D, [2; 32]));
    for answer in [
        r::Support::No("type".into()),
        r::Support::Unknown("inventory".into()),
    ] {
        reply.answer = answer;
        assert!(!current_support(&reply, D, 8, D, D));
    }
}

use search::{Block, Family, Gate, Limits, Pathway, Space, Variant};

fn blob(bytes: &[u8]) -> [u8; 32] {
    *mf_types::ObjectType::BLOB.id_of(bytes).as_bytes()
}

struct Trial {
    observed: Option<r::Program>,
    plan: r::CompilePlan,
    program: r::Program,
    support: Vec<r::RegionSupport>,
    check: Result<(), Block>,
}

impl CompileChecks for Trial {
    fn gate(&mut self, _: Gate, _: &[Option<usize>]) -> Result<(), Block> {
        Ok(())
    }
    fn region(&self, _: usize, _: usize) -> &r::RegionChoice {
        &self.plan.regions.0[0]
    }
    fn lower(
        &mut self,
        _: &r::CompileRequest,
        _: &[Option<usize>],
    ) -> Result<(r::CompilePlan, r::Program), Block> {
        Ok((self.plan.clone(), self.program.clone()))
    }
    fn support(
        &self,
        id: se3::Digest,
        _: se3::Digest,
    ) -> Result<(&r::RegionSupport, u64, se3::Digest), Block> {
        self.support
            .iter()
            .find(|s| blob(&s.encode(LIMIT.bytes, LIMIT.depth).unwrap()) == id)
            .map(|s| (s, 1, D))
            .ok_or(Block::Excluded("Cannot reopen support."))
    }
    fn readback(
        &mut self,
        _: &r::CompileRequest,
        p: &r::CompilePlan,
        program: &r::Program,
    ) -> Result<r::CompiledArtifact, Block> {
        self.observed = Some(program.clone());
        self.check.clone()?;
        Ok(r::CompiledArtifact {
            pathway: "cpu".into(),
            backend: "native".into(),
            device: D,
            artifact_hash: D,
            schedule_id: p.program.schedule_id,
            program_id: p.program.program_id,
            structural_answer: D,
            assumptions: r::Set(vec![]),
            precision_promotions: vec![],
            memory_estimate: 0,
            obligations: vec![],
            applied_rules: vec![],
            status: r::ArtifactStatus::Experimental,
        })
    }
    fn fallback(&mut self, _: &r::CompilePlan, _: &r::Fallback) -> Result<(), Block> {
        Err(Block::Excluded("No fallback admission."))
    }
}

fn fixture(d: &se3::Program) -> (r::CompileRequest, Trial) {
    let root = analyse::<Facts>(d).unwrap().root;
    let request = r::CompileRequest {
        root: r::OrderedRoot {
            profile: se3::PROFILE.into(),
            schema: *se3::schema(),
            root,
        },
        pathway_preference: vec!["cpu".into()],
        target: D,
        precision: D,
        probes: vec![],
        transformations: vec![],
        policy: D,
        budget: D,
    };
    let mut parts = resolved();
    parts.2.source_closure = r::NonEmpty(vec![root]);
    parts.2.entry = root;
    let program = compile_schedule(parts, LIMIT).unwrap();
    let query = r::QueryRegion {
        scope: r::QueryScope::Region(D),
        shapes: vec![],
        layouts: vec![],
        aliasing: D,
        types: vec![],
        minima: vec![],
        effects: D,
        observations: D,
        control_bounds: D,
        allowed_fallbacks: r::Set(vec![]),
        placement: D,
        memory: vec![],
    };
    let whole_plan = r::QueryRegion {
        scope: r::QueryScope::WholePlan(Box::new(r::AssembledPlan {
            lowered: D,
            regions: r::NonEmpty(vec![D]),
            boundaries: vec![],
        })),
        ..query.clone()
    };
    let support: Vec<_> = [&query, &whole_plan]
        .into_iter()
        .map(|q| r::RegionSupport {
            query: blob(&q.encode(LIMIT.bytes, LIMIT.depth).unwrap()),
            inventory_epoch: 1,
            device: D,
            driver: D,
            answer: r::Support::Yes(D),
        })
        .collect();
    let id = |i: usize| blob(&support[i].encode(LIMIT.bytes, LIMIT.depth).unwrap());
    let plan = r::CompilePlan {
        request: blob(&request.encode(LIMIT.bytes, LIMIT.depth).unwrap()),
        variant: D,
        regions: r::NonEmpty(vec![r::RegionChoice {
            region: D,
            pathway: "cpu".into(),
            backend: "native".into(),
            device: D,
            query,
            support: id(0),
        }]),
        whole_plan,
        support: id(1),
        fallbacks: r::Set(vec![]),
        edge_costs: vec![],
        capacity: vec![],
        transfers: vec![],
        fences: vec![],
        memory_plan: D,
        selection_rule: D,
        program: r::ProgramRef {
            schedule_id: program.schedule_id,
            program_id: program.program_id(LIMIT.bytes, LIMIT.depth).unwrap(),
        },
        certificate: None,
        refused: vec![],
    };
    (
        request,
        Trial {
            observed: None,
            plan,
            program,
            support,
            check: Ok(()),
        },
    )
}

#[test]
fn request_result_requires_full_scope_and_checked_program() {
    let d = chain(DType::F32, Dim::Literal(2));
    let (req, mut trial) = fixture(&d);
    let v = Variant {
        path: Pathway::Primary(0),
        family: Family::Stock,
        preference: 0,
        key: b"cpu",
    };
    let space = Space {
        domains: vec![vec![v, v]],
        edges: vec![],
        fork: false,
        reset: false,
    };
    let run = |t: &mut Trial, kernels| {
        compile(
            &d,
            &req,
            &space,
            Limits {
                steps: 100,
                kernels,
                record_slots: 50,
            },
            LIMIT,
            t,
        )
        .unwrap()
    };
    let (answer, plan) = run(&mut trial, 1);
    assert!(matches!(answer.result, r::Compilation::Compiled(_)));
    assert!(
        plan.unwrap()
            .refused
            .iter()
            .any(|f| f.reason.contains("unfinished"))
    );
    assert!(matches!(
        run(&mut trial, 0).0.result,
        r::Compilation::Inconclusive(_)
    ));
    trial.check = Err(Block::Budget);
    assert!(matches!(
        run(&mut trial, 2).0.result,
        r::Compilation::Inconclusive(_)
    ));
    trial.check = Err(Block::Excluded("No readback proof."));
    let (denied, none) = run(&mut trial, 2);
    assert!(none.is_none());
    let r::Compilation::NotLowerable(n) = denied.result else {
        panic!()
    };
    assert_eq!(n.reasons.0.len(), 2);
    assert!(n.reasons.0[0].reason.contains("readback"));
    for change in 0..7 {
        let (_, mut bad) = fixture(&d);
        match change {
            0 => bad.plan.program.program_id = [0; 32],
            1 => bad.plan.support = bad.plan.regions.0[0].support,
            2 => bad.plan.request = [0; 32],
            3 => bad.support[0].inventory_epoch = 2,
            4 => bad.program.placement.target = [0; 32],
            5 => bad.plan.whole_plan.memory.push(r::Capacity {
                device: D,
                pool: "host".into(),
                required_bytes: 2,
                available_bytes: 1,
            }),
            _ => bad.plan.regions.0[0].pathway = "other".into(),
        }
        assert!(matches!(
            run(&mut bad, 2).0.result,
            r::Compilation::NotLowerable(_)
        ));
    }
}

#[test]
fn r2_binding_checks_pool_base_even_at_offset_zero() {
    let d = chain(DType::F32, Dim::Literal(4));
    let order = plan_order(&d, OrderMode::Serial).unwrap();
    let p = plan_state(
        order.root(),
        &order,
        32,
        PoolLimits {
            alignment: 4,
            capacity: 32,
            reserved: 0,
        },
    )
    .unwrap();
    let mut buffers: Vec<_> = (0..3)
        .map(|id| r::PhysicalBuffer {
            id,
            format: "f32".into(),
            offset: 99,
            strides: vec![4],
            lifetime: D,
            capacity: 16,
            alignment: 16,
            readers: vec![],
            alias_rights: D,
            ownership: D,
        })
        .collect();
    let mut cap = r::Capacity {
        device: D,
        pool: "host".into(),
        required_bytes: 0,
        available_bytes: 32,
    };
    assert!(p.bind_pool(&mut buffers, &mut cap).is_err());
    assert_eq!(buffers[0].offset, 99);
    for b in &mut buffers {
        b.alignment = 4;
    }
    cap.available_bytes = 0;
    assert!(p.bind_pool(&mut buffers, &mut cap).is_err());
    cap.available_bytes = 32;
    p.bind_pool(&mut buffers, &mut cap).unwrap();
    assert_eq!(cap.required_bytes, 32);
}

fn candidates(n: usize) -> Space<'static> {
    let v = Variant {
        path: Pathway::Primary(0),
        family: Family::Stock,
        preference: 0,
        key: b"cpu",
    };
    Space {
        domains: vec![vec![v; n]],
        edges: vec![],
        fork: false,
        reset: false,
    }
}

#[test]
fn r2_refusals_stop_before_record_overflow() {
    let d = chain(DType::F32, Dim::Literal(2));
    let (req, mut trial) = fixture(&d);
    trial.support.clear();
    let (answer, plan) = compile(
        &d,
        &req,
        &candidates(64),
        Limits {
            steps: 4096,
            kernels: 64,
            record_slots: 64,
        },
        RecordLimits {
            bytes: 4096,
            ..LIMIT
        },
        &mut trial,
    )
    .unwrap();
    assert!(plan.is_none());
    answer.encode(4096, 64).unwrap();
    let r::Compilation::Inconclusive(stop) = answer.result else {
        panic!()
    };
    let r::SearchStop::Budget(why) = *stop;
    assert!(!why.is_empty() && why.len() < 64);
    assert!(why.iter().all(|f| f.reason.contains("support")));
}
