use super::*;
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
