//! Map production diagnostics to the independent fixture vocabulary.
use super::input::*;
use crate::order::*;
use mf_types::{ObjectId, ObjectType, Reason, records::ComponentPopulation};
use serde_json::Value;

pub(super) fn refusal(error: Error) -> &'static str {
    match error {
        Error::Duplicate(_, _) => "repeated_component",
        Error::Limit => "position_overflow",
        Error::Invalid(field) => match field {
            "the weights of empty components (use zero)" => "empty_component",
            "nonzero stage weights" => "zero_weights",
            "the weight bound" => "weight_bound",
            "global batch size" | "adjacent stage ranges" => "empty_stage",
            "the component unit bound" => "sort_budget",
            "trajectory order program" => "trajectory_order",
            "trajectory initial chain" => "trajectory_chain",
            "step plan order program" => "step_order",
            "segment order program" => "segment_order",
            "cursor order program" => "cursor_order",
            "segment index" => "segment_index",
            "segment predecessor" => "predecessor",
            "the initial and current chains" => "cursor_chain",
            "trajectory seed and completed updates" => "cursor_seed",
            "the global position" => "cursor_position",
            "cursor component numbers, passes and slots" => "cursor_counter",
            "the cut predecessor" => "cut_reference",
            "all counters at the branch boundary" => "segment_counts",
            _ => panic!("unexpected error: {field}"),
        },
    }
}

// The independent author stops at the first invalid stage. Resolve only
// the initial segment, with its implicit zero boundary and empty counters.
pub(super) fn partial(x: &Value) -> &'static str {
    let p = program(&x["program"]);
    let order = p.id(LIMIT).unwrap();
    let s = &x["chain"][0];
    let components = if let Some(declared) = s["components"].as_array() {
        declared.iter().map(component).collect()
    } else {
        let data = blob(x, id(&x["population_id"]));
        list(&s["names"], |name| {
            let table = list(&x["tables"][name.as_str().unwrap()], num);
            let mut pool =
                ComponentPopulation::decode(&data, &0u64.to_le_bytes(), LIMIT, DEPTH).unwrap();
            pool.index_table = table;
            let encoded = pool.encode(LIMIT, DEPTH).unwrap();
            Component {
                identity: encoded.identity(),
                index_table: ObjectType::BLOB.id_of(&encoded.index_table),
                units: pool.index_table.len() as u64,
            }
        })
    };
    for stage in s["stages"].as_array().unwrap() {
        for weight in stage["weights"].as_array().unwrap() {
            if serde_json::from_value::<u64>(weight.clone()).is_err() {
                assert!(weight.as_i64().unwrap() < 0);
                return "negative_weight";
            }
        }
    }
    let chain = [OrderRecord::Segment(Segment {
        program: order,
        index: 0,
        predecessor: None,
        plan_revision: 1,
        decision: None,
        branch: 0,
        predecessor_cut: None,
        boundary: 0,
        components,
        stages: list(&s["stages"], stage),
        counters: vec![],
    })];
    let segment = match chain[0].id(LIMIT) {
        Ok(id) => id,
        Err(e) => return refusal(e),
    };
    let OrderRecord::Segment(first) = &chain[0] else {
        panic!()
    };
    let c = OrderRecord::Curriculum(Curriculum {
        order,
        segments: vec![segment],
        rules: vec![],
    });
    let seed = num(&x["seed"]);
    let at = OrderRecord::Cursor(OrderCursor {
        program: order,
        chain: vec![segment],
        seed,
        boundary: Boundary::Zero,
        k: 0,
        i: 0,
        counters: (0..first.components.len() as u64)
            .map(|n| (n, 0, 0))
            .collect(),
        world: num(&x["world"]),
        carry: None,
    });
    let links = OrderLinks {
        order,
        initial: &[segment],
        approvals: Default::default(),
        alternatives: &[],
        seed,
        step_order: order,
        predecessor: Boundary::Zero,
        current_cut: ObjectId::from_bytes([0; 32]),
    };
    refusal(links.check(&p, &c, &chain, &at, LIMIT).unwrap_err())
}

pub(super) fn span_error(reason: Reason) -> &'static str {
    match reason {
        Reason::RecordOffsetMismatch => "span_gap",
        Reason::WrongShardCut => "span_length",
        other => panic!("unexpected manifest refusal: {other:?}"),
    }
}
