//! Cross-check independent bytes with independently specified field values.
use mf_data::order::{
    Boundary, Bounds, Component, Curriculum, OrderCursor, OrderProgram, OrderRecord, Permutation,
    Reset, Segment, Stage, Tail, Unit, Window,
};
use mf_types::{ObjectId, ObjectType};
use serde_json::Value;

fn bytes(hex: &Value) -> Vec<u8> {
    let s = hex.as_str().unwrap();
    assert!(s.len().is_multiple_of(2));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}
fn id(x: &Value) -> ObjectId {
    ObjectId::from_bytes(bytes(x).try_into().unwrap())
}
fn num(x: &Value) -> u64 {
    x.as_u64().unwrap()
}
fn list<T>(x: &Value, parse: impl Fn(&Value) -> T) -> Vec<T> {
    x.as_array().unwrap().iter().map(parse).collect()
}
fn optional(x: &Value) -> Option<ObjectId> {
    match num(&x[0]) {
        0 => None,
        1 => Some(id(&x[1])),
        _ => panic!(),
    }
}
fn fields(x: &Value) -> OrderRecord {
    match x[0].as_str().unwrap() {
        "OrderProgram@1" => {
            let w = &x[2][1];
            let unit = match num(&x[2][0]) {
                0 => Unit::Window(Window {
                    length: num(&w[0]),
                    stride: num(&w[1]),
                    context: num(&w[2]),
                    horizon: num(&w[3]),
                    alignment: num(&w[4]),
                    scored: list(&w[5], num),
                    tail: match num(&w[6][0]) {
                        0 => Tail::Drop,
                        1 => Tail::Pad(num(&w[6][1])),
                        _ => panic!(),
                    },
                }),
                1 => Unit::WholeRecord,
                2 => Unit::CarriedSequence(num(w)),
                _ => panic!(),
            };
            OrderRecord::Program(OrderProgram {
                manifests: list(&x[1], id),
                unit,
                reset: match num(&x[3][0]) {
                    0 => Reset::PerUnit,
                    1 => Reset::Carried,
                    _ => panic!(),
                },
                permutation: match num(&x[4][0]) {
                    0 => Permutation::Sequential,
                    1 => Permutation::Shuffled,
                    _ => panic!(),
                },
                bounds: Bounds {
                    max_weight: num(&x[5][0]),
                    max_units: num(&x[5][1]),
                    max_sort_bytes: num(&x[5][2]),
                },
                planned_updates: num(&x[6]),
            })
        }
        "Segment@1" => OrderRecord::Segment(Segment {
            program: id(&x[1]),
            index: num(&x[2]),
            predecessor: optional(&x[3]),
            plan_revision: num(&x[4]),
            decision: optional(&x[5]),
            branch: num(&x[6]),
            predecessor_cut: optional(&x[7]),
            boundary: num(&x[8]),
            components: list(&x[9], |c| Component {
                identity: id(&c[0]),
                index_table: id(&c[1]),
                units: num(&c[2]),
            }),
            stages: list(&x[10], |s| Stage {
                start: num(&s[0]),
                end: num(&s[1]),
                batch: num(&s[2]),
                weights: list(&s[3], num),
            }),
            counters: list(&x[11], |c| (num(&c[0]), num(&c[1]))),
        }),
        "OrderCursor@1" => OrderRecord::Cursor(OrderCursor {
            program: id(&x[1]),
            chain: list(&x[2], id),
            seed: num(&x[3]),
            boundary: match num(&x[4][0]) {
                0 => Boundary::Zero,
                1 => Boundary::InstalledInput(id(&x[4][1])),
                2 => Boundary::CommittedCut(id(&x[4][1])),
                _ => panic!(),
            },
            k: num(&x[5]),
            i: num(&x[6]),
            counters: list(&x[7], |c| (num(&c[0]), num(&c[1]), num(&c[2]))),
            world: num(&x[8]),
            carry: optional(&x[9]),
        }),
        "Curriculum@1" => OrderRecord::Curriculum(Curriculum {
            order: id(&x[1]),
            segments: list(&x[2], id),
            rules: list(&x[3], id),
        }),
        other => panic!("{other}"),
    }
}

fn vectors() -> impl Iterator<Item = Value> {
    include_str!("independent/order-records.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
}

#[test]
fn order_vectors() {
    let mut counts = [0; 3];
    let mut bad_inputs = 0;
    for row in vectors() {
        let kind = row["kind"].as_str().unwrap();
        if matches!(kind, "int" | "text") {
            continue;
        }
        let case = &row["case"];
        let encoded = bytes(&row["encoded"]);
        let result = OrderRecord::decode(&encoded, encoded.len());
        if row["disposition"] == "refused" {
            assert!(result.is_err(), "{case} {result:?}");
            assert!(row["object_id"].is_null());
            if !row["input"].is_null() {
                let invalid = fields(&row["input"]);
                assert!(invalid.encode(usize::MAX).is_err(), "{case}");
                assert!(invalid.id(usize::MAX).is_err(), "{case}");
                bad_inputs += 1;
            }
            if row["reason"] == "repeated_component" {
                assert_eq!(result, Err(mf_data::order::Error::Duplicate(0, 2)));
            }
            counts[2] += 1;
            continue;
        }
        let record = fields(&row["input"]);
        assert_eq!(result.unwrap(), record, "{case}");
        let actual = record.encode(encoded.len()).unwrap();
        assert_eq!(actual, encoded, "{case}");
        assert_eq!(
            record.id(encoded.len()).unwrap(),
            id(&row["object_id"]),
            "{case}"
        );
        assert_eq!(
            ObjectType::BLOB.id_of(&actual),
            id(&row["object_id"]),
            "{case}"
        );
        assert!(record.encode(encoded.len() - 1).is_err());
        assert!(OrderRecord::decode(&encoded, encoded.len() - 1).is_err());
        for i in 0..encoded.len() {
            assert!(
                OrderRecord::decode(&encoded[..i], encoded.len()).is_err(),
                "{case} {i}"
            );
        }
        let mut extra = encoded;
        extra.push(0);
        assert!(OrderRecord::decode(&extra, extra.len()).is_err());
        counts[usize::from(row["disposition"] == "blocked")] += 1;
    }
    assert_eq!(counts, [19, 18, 105]);
    assert_eq!(bad_inputs, 42);
}

// No order field has a signed integer. Exercise the shared convention on
// the scalar probes here without adding an unused production number type.
#[test]
fn scalar_probes() {
    let mut count = 0;
    for row in vectors() {
        let kind = &row["kind"];
        if kind != "int" && kind != "text" {
            continue;
        }
        count += 1;
        let b = bytes(&row["encoded"]);
        let valid = if kind == "text" {
            std::str::from_utf8(&b).is_ok()
        } else {
            matches!(b.as_slice(), [0]) || (b.len() > 1 && b[0] <= 1 && b.last() != Some(&0))
        };
        assert_eq!(valid, row["disposition"] == "accepted");
        if valid {
            let input = &row["input"];
            let out = if kind == "text" {
                input.as_str().unwrap().as_bytes().to_vec()
            } else {
                let n = input.as_i64().unwrap();
                let mut v = vec![u8::from(n < 0)];
                let mut mag = n.unsigned_abs();
                while mag != 0 {
                    v.push(mag as u8);
                    mag >>= 8;
                }
                v
            };
            assert_eq!(out, b);
            assert_eq!(ObjectType::BLOB.id_of(&out), id(&row["object_id"]));
        }
    }
    assert_eq!(count, 9);
}
