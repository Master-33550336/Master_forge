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

// The original references come from the independent example. For a change
// to a segment, also check a cursor that names the altered bytes. A check
// of the ID alone would miss the bad counters and weights.
fn linked(rows: &[Value], change: Option<&Value>) -> [OrderRecord; 5] {
    [
        "linked_program",
        "linked_curriculum",
        "linked_first",
        "linked_segment",
        "linked_cursor",
    ]
    .map(|name| {
        let old = rows.iter().find(|row| row["case"] == name).unwrap();
        let row = change
            .filter(|r| name != "linked_first" && r["kind"] == old["kind"])
            .unwrap_or(old);
        let data = bytes(&row["encoded"]);
        OrderRecord::decode(&data, data.len()).unwrap()
    })
}

fn check_links(context: &Value, records: &[OrderRecord; 5]) -> Result<(), mf_data::order::Error> {
    use mf_data::order::{OrderLinks, SegmentApproval};
    OrderLinks {
        approvals: &[SegmentApproval {
            rule: id(&context["alternatives"][0]),
            segment: records[3].id(4096)?,
        }],
        order: id(&context["order"]),
        initial: &list(&context["segments"], id),
        alternatives: &list(&context["alternatives"], id),
        seed: num(&context["seed"]),
        step_order: id(&context["step_order"]),
        predecessor: Boundary::CommittedCut(id(&context["previous_cut"])),
        current_cut: id(&context["current_cut"]),
    }
    .check(&records[0], &records[1], &records[2..4], &records[4], 4096)
}

fn relink(records: &mut [OrderRecord; 5]) {
    let id = records[3].id(4096).unwrap();
    let OrderRecord::Cursor(c) = &mut records[4] else {
        panic!()
    };
    c.chain[1] = id;
}

#[test]
fn a_decodable_record_can_still_break_the_supplied_order() {
    let rows: Vec<_> = vectors().collect();
    let base = &rows
        .iter()
        .find(|row| row["case"] == "linked_program")
        .unwrap()["context"];
    check_links(base, &linked(&rows, None)).unwrap();
    let mut changed = 0;
    let mut relinked = 0;
    for row in rows.iter().filter(|r| r["disposition"] == "blocked") {
        let name = &row["case"];
        let context = row.get("context").unwrap_or(base);
        let mut records = linked(&rows, Some(row));
        assert!(check_links(context, &records).is_err(), "{name}");
        changed += 1;
        if row["kind"] == "Segment@1" {
            relink(&mut records);
            assert!(
                check_links(context, &records).is_err(),
                "{name} with matching cursor reference"
            );
            relinked += 1;
        }
    }
    assert_eq!((changed, relinked), (18, 6));
}

#[test]
fn correct_totals_do_not_excuse_wrong_component_counts() {
    let rows: Vec<_> = vectors().collect();
    let base = &rows
        .iter()
        .find(|row| row["case"] == "linked_program")
        .unwrap()["context"];
    let mut changed = linked(&rows, None);
    let OrderRecord::Segment(s) = &mut changed[3] else {
        panic!()
    };
    // Still 64 positions and the same two component numbers.
    s.counters = vec![(0, 39), (1, 25)];
    relink(&mut changed);
    assert!(check_links(base, &changed).is_err());

    let mut changed = linked(&rows, None);
    let OrderRecord::Cursor(c) = &mut changed[4] else {
        panic!()
    };
    // Still 96 positions, every slot is in range, but 55/33/8 instead of 56/32/8.
    c.counters = vec![(0, 7, 6), (1, 6, 3), (2, 2, 2)];
    assert!(check_links(base, &changed).is_err());
}

fn reappearing() -> (OrderRecord, Vec<OrderRecord>, OrderCursor) {
    let [program, _, first, second, cursor] = linked(&vectors().collect::<Vec<_>>(), None);
    let OrderRecord::Segment(mut a) = first else {
        panic!()
    };
    let OrderRecord::Segment(mut b) = second else {
        panic!()
    };
    let OrderRecord::Cursor(mut c) = cursor else {
        panic!()
    };
    a.components[0].units = 3;
    a.components[1].units = 0;
    a.stages[0].batch = 1;
    a.stages[0].weights = vec![1, 0];
    let mut d = b.clone();
    b.boundary = 5;
    b.components = vec![b.components[1]];
    b.components[0].units = 2;
    b.counters = vec![(0, 5), (1, 0)];
    b.stages = vec![Stage {
        start: 5,
        end: 32,
        batch: 1,
        weights: vec![1],
    }];
    d.components = vec![b.components[0], a.components[1], a.components[0]];
    d.boundary = 8;
    d.index = 2;
    d.plan_revision = 3;
    d.decision = Some(ObjectType::BLOB.id_of(b"third decision"));
    d.predecessor_cut = Some(ObjectType::BLOB.id_of(b"eight"));
    d.stages = vec![Stage {
        start: 8,
        end: 32,
        batch: 1,
        weights: vec![1, 0, 1],
    }];
    d.counters = vec![(0, 5), (1, 0), (2, 3)];
    c.k = 11;
    c.i = 11;
    c.counters = vec![(0, 2, 1), (1, 0, 0), (2, 2, 0)];
    c.boundary = Boundary::CommittedCut(d.predecessor_cut.unwrap());
    (
        program,
        vec![a, b, d]
            .into_iter()
            .map(OrderRecord::Segment)
            .collect(),
        c,
    )
}

fn verify_relinked(
    p: &OrderRecord,
    segments: &[OrderRecord],
    c: &OrderCursor,
) -> Result<(), mf_data::order::Error> {
    use mf_data::order::{OrderLinks, SegmentApproval};
    let mut c = c.clone();
    c.chain.clear();
    let mut segments = segments.to_vec();
    for segment in &mut segments {
        let OrderRecord::Segment(s) = segment else {
            panic!()
        };
        s.predecessor = c.chain.last().copied();
        c.chain.push(segment.id(4096)?);
    }
    let initial = [c.chain[0]];
    let rule = ObjectType::BLOB.id_of(b"allowed");
    let curriculum = OrderRecord::Curriculum(Curriculum {
        order: c.program,
        segments: initial.to_vec(),
        rules: vec![rule],
    });
    OrderLinks {
        order: c.program,
        initial: &initial,
        approvals: &c
            .chain
            .iter()
            .skip(1)
            .map(|&segment| SegmentApproval { rule, segment })
            .collect::<Vec<_>>(),
        alternatives: &[rule],
        seed: c.seed,
        step_order: c.program,
        predecessor: c.boundary,
        current_cut: ObjectType::BLOB.id_of(b"eleven"),
    }
    .check(p, &curriculum, &segments, &OrderRecord::Cursor(c), 4096)
}

#[test]
fn removed_numbers_stay_reserved_when_components_return() {
    let (p, segments, c) = reappearing();
    verify_relinked(&p, &segments, &c).unwrap();
    let mut changed = c.clone();
    changed.counters[1].1 = 1;
    assert!(verify_relinked(&p, &segments, &changed).is_err());
    let mut changed = c.clone();
    changed.counters[1].2 = 1;
    assert!(verify_relinked(&p, &segments, &changed).is_err());
    let mut changed = segments.clone();
    let OrderRecord::Segment(s) = &mut changed[2] else {
        panic!()
    };
    s.counters.remove(1);
    assert!(verify_relinked(&p, &changed, &c).is_err());
    let mut changed = segments.clone();
    let OrderRecord::Segment(s) = &mut changed[2] else {
        panic!()
    };
    s.components[2].index_table = ObjectType::BLOB.id_of(b"other table");
    assert!(verify_relinked(&p, &changed, &c).is_err());
    let mut changed = segments.clone();
    let OrderRecord::Segment(s) = &segments[1] else {
        panic!()
    };
    let OrderRecord::Segment(t) = &mut changed[2] else {
        panic!()
    };
    t.decision = s.decision;
    assert!(verify_relinked(&p, &changed, &c).is_err());
}

#[test]
fn check_the_planned_suffix_even_at_the_zero_boundary() {
    let (p, mut segments, mut c) = reappearing();
    segments.truncate(1);
    c.k = 0;
    c.i = 0;
    c.counters = vec![(0, 0, 0), (1, 0, 0)];
    c.boundary = Boundary::Zero;
    verify_relinked(&p, &segments, &c).unwrap();
    let OrderRecord::Segment(s) = &mut segments[0] else {
        panic!()
    };
    s.stages[0].batch = u64::MAX;
    assert!(verify_relinked(&p, &segments, &c).is_err());
    let OrderRecord::Segment(s) = &mut segments[0] else {
        panic!()
    };
    s.stages[0].end = 1;
    s.stages.push(Stage {
        start: 1,
        end: 32,
        batch: 1,
        weights: vec![1, 0],
    });
    assert!(verify_relinked(&p, &segments, &c).is_err());
    let OrderRecord::Segment(s) = &mut segments[0] else {
        panic!()
    };
    s.stages[0].batch = u64::MAX - 31;
    verify_relinked(&p, &segments, &c).unwrap();
    let OrderRecord::Segment(s) = &mut segments[0] else {
        panic!()
    };
    s.components[0].units = 1001;
    assert!(verify_relinked(&p, &segments, &c).is_err());
}

#[test]
fn weight_ceiling_is_checked_before_the_first_ticket() {
    let (mut p, mut segments, mut c) = reappearing();
    let OrderRecord::Program(program) = &mut p else {
        panic!()
    };
    program.bounds.max_weight = 1;
    c.program = p.id(4096).unwrap();
    c.k = 0;
    c.i = 0;
    c.boundary = Boundary::Zero;
    c.counters = vec![(0, 0, 0), (1, 0, 0)];
    segments.truncate(1);
    let OrderRecord::Segment(first) = &mut segments[0] else {
        panic!()
    };
    first.program = c.program;
    assert_eq!(first.stages[0].weights, [1, 0]);
    verify_relinked(&p, &segments, &c).unwrap();
    let OrderRecord::Segment(first) = &mut segments[0] else {
        panic!()
    };
    first.stages[0].weights = vec![2, 0];
    assert_eq!(
        verify_relinked(&p, &segments, &c),
        Err(mf_data::order::Error::Invalid("the weight bound"))
    );
}
