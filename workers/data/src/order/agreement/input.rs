//! Read the independent author's input fields and immutable blob preimages.
use crate::order::*;
use mf_types::{
    ObjectId, ObjectType,
    records::{ComponentPopulation, DataManifest, ManifestSpec, OrderedSchema, SuppliedOrder},
};
use serde_json::Value;

pub(super) const LIMIT: usize = 1 << 20;
pub(super) const DEPTH: usize = 32;
pub(super) fn cases() -> impl Iterator<Item = Value> {
    include_str!("../../../tests/independent/reader.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}
pub(super) fn bytes(value: &Value) -> Vec<u8> {
    let hex = value.as_str().unwrap().trim_start_matches("0x");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
pub(super) fn id(value: &Value) -> ObjectId {
    ObjectId::from_bytes(bytes(value).try_into().unwrap())
}
pub(super) fn num(x: &Value) -> u64 {
    x.as_u64().unwrap()
}
pub(super) fn list<T>(x: &Value, f: impl Fn(&Value) -> T) -> Vec<T> {
    x.as_array().unwrap().iter().map(f).collect()
}
fn optional(x: &Value) -> Option<ObjectId> {
    (!x.is_null()).then(|| id(x))
}
pub(super) fn blob(x: &Value, object: ObjectId) -> Vec<u8> {
    let key = object.to_hex();
    let data = bytes(&x["blobs"][&key]);
    assert_eq!(ObjectType::BLOB.id_of(&data), object);
    data
}
pub(super) fn program(p: &Value) -> OrderRecord {
    let w = &p["window"];
    let unit = if w.is_null() {
        Unit::WholeRecord
    } else {
        Unit::Window(Window {
            length: num(&w["length"]),
            stride: num(&w["stride"]),
            context: num(&w["context"]),
            horizon: num(&w["horizon"]),
            alignment: num(&w["alignment"]),
            scored: list(&w["scored"], num),
            tail: w["pad"].as_u64().map_or(Tail::Drop, Tail::Pad),
        })
    };
    assert_eq!(p["reset"], "per_unit");
    OrderRecord::Program(OrderProgram {
        manifests: list(&p["manifests"], id),
        unit,
        reset: Reset::PerUnit,
        permutation: match p["permutation"].as_str().unwrap() {
            "shuffled" => Permutation::Shuffled,
            "sequential" => Permutation::Sequential,
            _ => panic!(),
        },
        bounds: Bounds {
            max_weight: num(&p["max_weight"]),
            max_units: num(&p["max_units"]),
            max_sort_bytes: num(&p["max_sort_bytes"]),
        },
        planned_updates: num(&p["planned_updates"]),
    })
}
pub(super) fn cursor(c: &Value) -> OrderRecord {
    let at = OrderRecord::Cursor(OrderCursor {
        program: id(&c["program"]),
        chain: list(&c["chain"], id),
        seed: num(&c["seed"]),
        boundary: if c["boundary"] == "zero" {
            Boundary::Zero
        } else {
            Boundary::CommittedCut(id(&c["boundary"]))
        },
        k: num(&c["k"]),
        i: num(&c["i"]),
        counters: list(&c["counters"], |t| (num(&t[0]), num(&t[1]), num(&t[2]))),
        world: num(&c["world"]),
        carry: optional(&c["carry"]),
    });
    assert_eq!(at.id(LIMIT).unwrap(), id(&c["id"]));
    at
}
pub(super) fn curriculum(c: &Value) -> OrderRecord {
    let record = OrderRecord::Curriculum(Curriculum {
        order: id(&c["order"]),
        segments: list(&c["segments"], id),
        rules: list(&c["rules"], id),
    });
    assert_eq!(record.id(LIMIT).unwrap(), id(&c["id"]));
    record
}
pub(super) fn component(c: &Value) -> Component {
    Component {
        identity: id(&c["identity"]),
        index_table: id(&c["index_table"]),
        units: num(&c["units"]),
    }
}
pub(super) fn stage(s: &Value) -> Stage {
    Stage {
        start: num(&s["start"]),
        end: num(&s["end"]),
        batch: num(&s["batch"]),
        weights: list(&s["weights"], num),
    }
}
pub(super) fn segment(s: &Value) -> OrderRecord {
    let record = OrderRecord::Segment(Segment {
        program: id(&s["program"]),
        index: num(&s["index"]),
        predecessor: optional(&s["predecessor"]),
        plan_revision: num(&s["plan_revision"]),
        decision: optional(&s["decision"]),
        branch: num(&s["branch"]),
        predecessor_cut: optional(&s["predecessor_cut"]),
        boundary: num(&s["boundary"]),
        components: list(&s["components"], component),
        stages: list(&s["stages"], stage),
        counters: list(&s["counters"], |t| (num(&t[0]), num(&t[1]))),
    });
    assert_eq!(record.id(LIMIT).unwrap(), id(&s["id"]));
    record
}
pub(super) fn pools(x: &Value, segments: &[OrderRecord]) -> Vec<ComponentPopulation> {
    let mut inputs = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let population = blob(x, id(&x["population_id"]));
    for s in segments {
        let OrderRecord::Segment(s) = s else { panic!() };
        for c in &s.components {
            if seen.insert(c.identity) {
                let p =
                    ComponentPopulation::decode(&population, &blob(x, c.index_table), LIMIT, DEPTH)
                        .unwrap();
                assert_eq!(
                    p.encode(LIMIT, DEPTH).unwrap().component,
                    blob(x, c.identity)
                );
                inputs.push(p);
            }
        }
    }
    inputs
}
pub(super) struct Evidence {
    pub id: ObjectId,
    pub manifest: DataManifest,
    pub spec: ManifestSpec,
    pub schema: OrderedSchema,
    pub order: SuppliedOrder,
}
pub(super) fn evidence(x: &Value) -> std::result::Result<Vec<Evidence>, mf_types::Reason> {
    list(&x["manifest_ids"], id)
        .into_iter()
        .enumerate()
        .map(|(i, key)| {
            let manifest = DataManifest::decode(&blob(x, key), LIMIT, DEPTH)?;
            let spec = ManifestSpec::decode(&blob(x, id(&x["manifest_specs"][i])), LIMIT, DEPTH)?;
            let schema = OrderedSchema::decode(
                &blob(x, ObjectId::from_bytes(spec.ordered_schema)),
                LIMIT,
                DEPTH,
            )?;
            let order = SuppliedOrder::decode(
                &blob(x, ObjectId::from_bytes(spec.supplied_order)),
                LIMIT,
                DEPTH,
            )?;
            Ok(Evidence {
                id: key,
                manifest,
                spec,
                schema,
                order,
            })
        })
        .collect()
}
