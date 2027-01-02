//! Cross-author comparison. Expected positions and refusal names come only
//! from the independent vectors. The fixture cut IDs stay opaque.
mod checks;
mod input;
mod parquet;
mod recovery;
mod refusals;
mod stream;
use super::*;
use input::*;
use mf_types::records::{AcceptedRow, SchemaKind};
use serde_json::Value;
use stream::{Access, request};

struct Plan {
    program: OrderRecord,
    curriculum: OrderRecord,
    segments: Vec<OrderRecord>,
    order: ObjectId,
    initial: Vec<ObjectId>,
    alternatives: Vec<ObjectId>,
    approvals: Vec<SegmentApproval>,
    seed: u64,
    step_order: ObjectId,
}
impl Plan {
    fn read(x: &Value) -> Self {
        let t = &x["trajectory"];
        Self {
            // The fixture supplies the original decision chain separately
            // from each segment reopened from a stored cursor.
            approvals: x["chain"]
                .as_array()
                .unwrap()
                .iter()
                .skip(1)
                .map(|s| SegmentApproval {
                    segment: id(&s["id"]),
                    rule: id(&x["curriculum"]["rules"][0]),
                })
                .collect(),
            program: program(&x["program"]),
            curriculum: curriculum(&x["curriculum"]),
            segments: list(&x["chain"], segment),
            order: id(&t["order"]),
            initial: list(&t["segments"], id),
            alternatives: list(&t["alternatives"], id),
            seed: num(&t["seed"]),
            step_order: id(&x["step_order"]),
        }
    }
    fn verify<'a>(
        &'a self,
        entry: &'a OrderRecord,
        n: usize,
        predecessor: Boundary,
        cut: ObjectId,
    ) -> Result<VerifiedOrder<'a>> {
        OrderLinks {
            order: self.order,
            initial: &self.initial,
            alternatives: &self.alternatives,
            approvals: &self.approvals,
            seed: self.seed,
            step_order: self.step_order,
            predecessor,
            current_cut: cut,
        }
        .verify(
            &self.program,
            &self.curriculum,
            &self.segments[..n],
            entry,
            LIMIT,
        )
    }
}

fn validate_candidate(x: &Value, plan: &Plan) -> Result<()> {
    let OrderRecord::Cursor(stored) = cursor(&x["stored"]) else {
        panic!()
    };
    // An explicit cut schedule in these examples either starts here or
    // names the preceding cut at the last segment change. The stored and
    // proposed cursor can agree with each other and still name a wrong cut.
    let predecessor = match x["cuts"].as_array().map(Vec::as_slice) {
        Some([_]) => Boundary::Zero,
        Some([previous, _]) => {
            let segment = x["chain"].as_array().unwrap().last().unwrap();
            assert_eq!(segment["boundary"], *previous);
            Boundary::CommittedCut(id(&segment["predecessor_cut"]))
        }
        None => stored.boundary,
        _ => panic!("unexpected cut schedule"),
    };
    let candidate = cursor(&x["candidate"]);
    plan.verify(
        &candidate,
        plan.segments.len(),
        predecessor,
        id(&x["stored"]["cut"]),
    )
    .map(drop)
}

fn rows(source: &Evidence) -> Vec<AcceptedRow<'_>> {
    let SchemaKind::Numeric(layout) = &source.schema.kind else {
        panic!()
    };
    let elements = layout.shape.iter().product::<u64>();
    let width = match layout.dtype.as_str() {
        "u16" => 2,
        "u32" => 4,
        _ => panic!(),
    };
    let bytes = width * elements;
    source
        .order
        .occurrences
        .iter()
        .enumerate()
        .map(|(i, occurrence)| AcceptedRow {
            occurrence,
            raw_start: i as u64 * bytes,
            raw_end: (i as u64 + 1) * bytes,
            elements,
        })
        .collect()
}

#[test]
fn reader_agreement() {
    let mut totals = [0; 4];
    for row in cases() {
        let x = &row["inputs"];
        let expected = &row["expected"];
        let case = format!("{} world {}", row["case"], x["world"]);
        eprintln!("checking {case}");
        totals[0] += 1;
        totals[1] += x["manifest_ids"].as_array().unwrap().len();
        let actual = match evidence(x) {
            Err(reason) => Some(refusals::span_error(reason)),
            Ok(_) if x["cursor"].is_null() => Some(refusals::partial(x)),
            Ok(sources) => {
                let plan = Plan::read(x);
                let result = if x["candidate"].is_null() {
                    Ok(())
                } else {
                    validate_candidate(x, &plan)
                };
                match result {
                    Err(reason) => Some(refusals::refusal(reason)),
                    Ok(()) => compare(x, expected, &plan, &sources),
                }
            }
        };
        assert_eq!(actual, expected["refused"].as_str(), "{case}");
        if actual.is_some() {
            totals[2] += 1;
        } else {
            totals[3] += expected["positions"].as_array().unwrap().len();
        }
    }
    assert_eq!(totals, [153, 282, 90, 1434]);
}

fn inventory<'a>(
    sources: &'a [Evidence],
    measured: &'a [Vec<AcceptedRow<'a>>],
) -> Vec<ReaderManifest<'a>> {
    sources
        .iter()
        .zip(measured)
        .map(|(src, records)| {
            ReaderManifest::check(
                src.id,
                &src.manifest,
                &src.spec,
                &src.schema,
                records,
                LIMIT,
                DEPTH,
            )
            .unwrap()
        })
        .collect()
}

fn assert_visit(v: &Visit, expected: &Value) {
    let d = &v.draw;
    assert_eq!(
        (
            d.position,
            d.update,
            d.rank,
            d.component,
            d.pass,
            d.slot,
            d.item
        ),
        (
            num(&expected["i"]),
            num(&expected["update"]),
            num(&expected["rank"]),
            num(&expected["component"]),
            num(&expected["pass"]),
            num(&expected["slot"]),
            num(&expected["eligible_index"])
        )
    );
    assert_eq!(
        (v.record, v.start, v.span, v.real),
        (
            num(&expected["record"]),
            num(&expected["start"]),
            num(&expected["span"]),
            num(&expected["real"])
        )
    );
    assert_eq!(v.reset, expected["reset"]);
    assert_eq!(
        v.valid().collect::<Vec<_>>(),
        list(&expected["valid"], |b| b.as_bool().unwrap())
    );
    assert_eq!(v.targets, list(&expected["targets"], num));
    assert_eq!(v.payload, bytes(&expected["data"]));
}

fn compare(x: &Value, expected: &Value, plan: &Plan, sources: &[Evidence]) -> Option<&'static str> {
    let measured = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(sources, &measured);
    if !x["batch"].is_null() {
        return Some(broken_batch(x, plan, &inventory));
    }
    if !x["target"].is_null() {
        match exact(x, plan, &inventory) {
            Ok((k, tokens, advance)) => {
                assert_eq!(
                    expected["exact_end"],
                    serde_json::json!({"k":k,"tokens":tokens,"advance":advance})
                );
            }
            Err(_) => return Some("exact_end"),
        }
    }
    checks::tails(plan, &measured, expected);
    let mut by_rank = vec![Vec::new(); num(&x["world"]) as usize];
    let positions = expected["positions"].as_array().unwrap();
    let cursors = expected["cursors"].as_array().unwrap();
    let mut predecessor = Boundary::Zero;
    for stored in std::iter::once(&x["cursor"]).chain(cursors) {
        let mut at = cursor(stored);
        let mut current = stored["cut"]
            .as_str()
            .map_or(ObjectId::from_bytes([0; 32]), |_| id(&stored["cut"]));
        let n = stored["chain"].as_array().unwrap().len();
        let verified = plan.verify(&at, n, predecessor, current).unwrap();
        if num(&stored["k"]) == num(&x["planned_updates"]) {
            checks::locks(x, expected, &verified);
            assert_eq!(
                verified.counts().collect::<Vec<_>>(),
                list(&expected["preview"], num)
            );
        }
        let mut live_boundary = predecessor;
        if !stored["cut"].is_null() {
            if x["reshard_at"] == stored["k"] {
                checks::reshard(x, expected, plan, &verified, stored, &inventory);
            }
            at = verified.restore(current, id(&stored["id"]), LIMIT).unwrap();
            predecessor = Boundary::CommittedCut(current);
            live_boundary = predecessor;
            current = ObjectId::from_bytes([0; 32]);
        } else if stored["k"] != 0 {
            // An uncommitted prefix is checked above but cannot be a restart point.
            continue;
        }
        let mut i = num(&stored["i"]) as usize;
        let mut active = n;

        loop {
            let next = plan.segments.get(active).map(|s| match s {
                OrderRecord::Segment(s) => s.boundary,
                _ => panic!(),
            });
            let inputs = pools(x, &plan.segments[..active]);
            let checked = plan.verify(&at, active, live_boundary, current).unwrap();
            let req = request(x, &at);
            let mut access = Access::new(x);
            let mut stream = checked
                .open_stream(&req, &inputs, &inventory, limits(), &mut access)
                .unwrap();
            stream.collisions = x["collision"] == true;
            while i < positions.len() && next != Some(num(&positions[i]["update"])) {
                let batch = stream.deliver().unwrap().unwrap();
                assert!(!batch.visits.is_empty());
                for visit in &batch.visits {
                    if stored["k"] == 0 {
                        by_rank[visit.draw.rank as usize].push(visit.draw.position);
                    }
                    assert_visit(visit, &positions[i]);
                    i += 1;
                }
                let update = batch.visits[0].draw.update as usize;
                let issued = stream.issued_cursor();
                let mut expected_cursor = cursor(&cursors[update]);
                // Only an actual commit advances the live predecessor.
                let OrderRecord::Cursor(c) = &mut expected_cursor else {
                    panic!()
                };
                c.boundary = live_boundary;
                assert_eq!(issued, expected_cursor);
            }
            let Some(k) = next else {
                assert_eq!(i, positions.len());
                assert!(stream.deliver().unwrap().is_none());
                break;
            };
            let cut = &cursors[k as usize - 1];
            let installed = cursor(cut);
            let cut_id = id(&cut["cut"]);
            let OrderRecord::Cursor(ref previous) = installed else {
                panic!()
            };
            let approved = plan
                .verify(&installed, active, previous.boundary, cut_id)
                .unwrap();
            at = approved
                .activate(&plan.segments[active], cut_id, LIMIT)
                .unwrap();
            checks::recovery(expected, plan, previous, &at, cut_id);
            active += 1;
            current = ObjectId::from_bytes([0; 32]);
            live_boundary = Boundary::CommittedCut(cut_id);
        }
    }
    assert_eq!(expected["by_rank"], serde_json::json!(by_rank));
    None
}

fn limits() -> ReaderLimits {
    ReaderLimits {
        object: LIMIT,
        depth: DEPTH,
        sort: LIMIT as u64,
        prefetch: 2,
        bytes: LIMIT,
    }
}

fn broken_batch(x: &Value, plan: &Plan, inventory: &[ReaderManifest<'_>]) -> &'static str {
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let inputs = pools(x, &plan.segments[..1]);
    let req = request(x, &at);
    let mut access = Access::new(x);
    let mut stream = verified
        .open_stream(&req, &inputs, inventory, limits(), &mut access)
        .unwrap();
    let b = &x["batch"];
    let mut batch = stream.deliver().unwrap().unwrap();
    for (i, v) in batch.visits.iter_mut().enumerate() {
        assert_visit(v, &b["planned"][i]);
        v.payload = bytes(&b["fetched"][i]["data"]);
    }
    // These two references are opaque fixture IDs. They are never stored
    // or interpreted as the wire format of a batch receipt.
    let reference = ObjectType::BLOB.id_of(&serde_json::to_vec(&b["fetched"]).unwrap());
    if batch
        .check_reference(reference, id(&b["reference"]))
        .is_err()
    {
        return "prefetch_reference";
    }
    let mut fresh = verified
        .open_stream(&req, &inputs, inventory, limits(), &mut access)
        .unwrap();
    let planned = fresh.deliver().unwrap().unwrap();
    if planned.check_delivery(&batch).is_err() {
        return "delivery";
    }
    planned
        .check_reference(reference, id(&b["receipt"]))
        .unwrap_err();
    "receipt"
}

fn exact(x: &Value, plan: &Plan, inventory: &[ReaderManifest<'_>]) -> Result<(u64, u64, bool)> {
    let mut at = cursor(&x["cursor"]);
    let stage = num(&x["checking_segment"]) as usize;
    let start = num(&x["current"]);
    let mut base = 0;
    let mut predecessor = Boundary::Zero;
    if stage > 0 || start > 0 {
        let initial = plan.verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))?;
        let inputs = pools(x, &plan.segments[..1]);
        let req = request(x, &at);
        let mut access = Access::new(x);
        let mut stream = initial.open_stream(&req, &inputs, inventory, limits(), &mut access)?;
        let next = if stage > 0 {
            num(&x["chain"][stage]["boundary"])
        } else {
            start
        };
        for _ in 0..next {
            let b = stream.deliver()?.unwrap();
            base += b.tokens();
        }
        let reached = stream.issued_cursor();
        at = if stage > 0 {
            let cut = id(&x["chain"][stage]["predecessor_cut"]);
            let prefix = plan.verify(&reached, 1, Boundary::Zero, cut)?;
            predecessor = Boundary::CommittedCut(cut);
            prefix.activate(&plan.segments[stage], cut, LIMIT)?
        } else {
            reached
        };
    }
    let order = plan.verify(&at, stage + 1, predecessor, ObjectId::from_bytes([0; 32]))?;
    let inputs = pools(x, &plan.segments[..=stage]);
    let req = request(x, &at);
    let mut access = Access::new(x);
    let stream = order.open_stream(&req, &inputs, inventory, limits(), &mut access)?;
    let target = num(&x["target"]);
    let k = stream.exact_end(
        Some(base),
        target,
        &list(&x["permitted"], num),
        &list(&x["writable"], num),
    )?;
    Ok((k, target, k > start))
}

mod controls;
