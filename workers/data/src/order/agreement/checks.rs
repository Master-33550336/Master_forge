//! Additional observations made during an uninterrupted run and at cuts.
use super::*;

pub(super) fn tails(plan: &Plan, rows: &[Vec<AcceptedRow<'_>>], expected: &Value) {
    let mut excluded = vec![];
    let OrderRecord::Program(p) = &plan.program else {
        panic!()
    };
    if let Unit::Window(w) = &p.unit {
        for (n, r) in rows.iter().flatten().enumerate() {
            let starts = w.starts(r.elements).unwrap();
            for j in 0..starts.excluded {
                excluded.push([n as u64, (starts.eligible() + j) * w.stride]);
            }
        }
    }
    assert_eq!(expected["excluded"], serde_json::json!(excluded));
}

pub(super) fn locks(x: &Value, expected: &Value, order: &VerifiedOrder<'_>) {
    let snapshot = x["snapshot"] != false;
    assert_eq!(expected["replayable"], snapshot);
    let Some(locks) = expected["locks"].as_array() else {
        return;
    };
    for lock in locks {
        let row = cases()
            .find(|r| r["case"] == lock["peer"] && r["inputs"]["world"] == x["world"])
            .unwrap();
        let peer = &row["inputs"];
        let p = Plan::read(peer);
        let saved = row["expected"]["cursors"]
            .as_array()
            .unwrap()
            .last()
            .unwrap();
        let final_cursor = cursor(saved);
        let OrderRecord::Cursor(ref c) = final_cursor else {
            panic!()
        };
        let other = p
            .verify(
                &final_cursor,
                p.segments.len(),
                c.boundary,
                id(&saved["cut"]),
            )
            .unwrap();
        let k = num(&lock["k"]);
        let kind = match lock["kind"].as_str().unwrap() {
            "Distributional" => OrderLock::Distributional,
            "Exact" => {
                assert!(!snapshot && peer["snapshot"] == false);
                assert_eq!(expected["exact_lock"], "refused");
                OrderLock::Exact(Playback::Live, Playback::Live)
            }
            _ => panic!(),
        };
        let refusal = match order.check_lock(&other, k, kind, LIMIT) {
            Ok(()) => None,
            Err(Error::Invalid("the curriculum and manifests")) => Some("curriculum"),
            Err(Error::Invalid("the realized mixture")) => Some("realized_mixture"),
            Err(Error::Invalid("replayable sources and verified order")) => Some("non_replayable"),
            Err(e) => panic!("{e}"),
        };
        assert_eq!(refusal, lock["refused"].as_str(), "{lock}");
    }
}

pub(super) fn reshard(
    x: &Value,
    expected: &Value,
    plan: &Plan,
    checked: &VerifiedOrder<'_>,
    stored: &Value,
    inventory: &[ReaderManifest<'_>],
) {
    let suffix = &expected["reshard"];
    let world = num(&suffix["world"]);
    let cut = id(&stored["cut"]);
    let (changed, status) = checked
        .reshard(cut, id(&stored["id"]), world, LIMIT, |old, _| {
            assert_eq!(old.carry, None);
            Ok(None)
        })
        .unwrap();
    assert_eq!(
        status,
        Playback::ContinuedResharded {
            at: num(&stored["k"])
        }
    );
    assert_eq!(suffix["status"], "ContinuedResharded");
    assert_eq!(suffix["exact"], false);
    let new = plan
        .verify(
            &changed,
            1,
            Boundary::CommittedCut(cut),
            ObjectId::from_bytes([0; 32]),
        )
        .unwrap();
    let inputs = pools(x, &plan.segments);
    let req = request(x, &changed);
    let mut access = Access::new(x);
    let mut stream = new
        .open_stream(&req, &inputs, inventory, limits(), &mut access)
        .unwrap();
    let mut i = num(&stored["i"]) as usize;
    let mut ranks = vec![];
    while let Some(b) = stream.deliver().unwrap() {
        for v in &b.visits {
            let mut position = expected["positions"][i].clone();
            position["rank"] = suffix["ranks"][ranks.len()].clone();
            assert_visit(v, &position);
            ranks.push(v.draw.rank);
            i += 1;
        }
    }
    assert_eq!(i, expected["positions"].as_array().unwrap().len());
    assert_eq!(ranks, list(&suffix["ranks"], num));
}

pub(super) fn recovery(
    expected: &Value,
    plan: &Plan,
    before: &OrderCursor,
    after: &OrderRecord,
    cut: ObjectId,
) {
    let Some(events) = expected["recovery"].as_array() else {
        return;
    };
    let event = events.iter().find(|e| e["k"] == before.k).unwrap();
    assert_eq!(before.chain, list(&event["before_install"], id));
    let OrderRecord::Cursor(c) = after else {
        panic!()
    };
    assert_eq!(c.chain, list(&event["after_install"], id));
    let refreshed = plan
        .verify(
            after,
            c.chain.len(),
            Boundary::CommittedCut(cut),
            ObjectId::from_bytes([0; 32]),
        )
        .unwrap();
    let repeated = refreshed
        .activate(&plan.segments[before.chain.len()], cut, LIMIT)
        .unwrap();
    assert_eq!(&repeated, after);
    assert_eq!(c.chain, list(&event["repeated_decision"], id));
}
