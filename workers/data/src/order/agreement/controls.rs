use super::*;

#[test]
fn checked_receipt_binds_attempt_predecessor_update_positions_masks_and_tokens() {
    let row = cases().find(|r| r["case"] == "pad").unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    let mut access = Access::new(x);
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut access)
        .unwrap();
    let first = stream.deliver().unwrap().unwrap();
    assert_eq!(first.tokens(), 14);
    let b = stream.deliver().unwrap().unwrap();
    assert_eq!(b.tokens(), 11);
    let positions = b.visits.iter().map(|v| v.draw).collect::<Vec<_>>();
    let full = [true; 7];
    let padded = [true, true, true, true, false, false, false];
    let mut changed = padded;
    changed.swap(2, 5);
    let receipt = Receipt {
        attempt: 7,
        predecessor: Boundary::Zero,
        update: 2,
        positions: &positions,
        masks: &[&padded, &full],
        tokens: 11,
    };
    b.check_receipt(7, Boundary::Zero, &receipt).unwrap();
    let cut = Boundary::CommittedCut(id(&x["program"]["manifests"][0]));
    // A receipt and its caller can agree with each other but disagree
    // with the cursor from which the batch was actually delivered.
    let other = Receipt {
        predecessor: cut,
        ..receipt
    };
    assert!(b.check_receipt(7, cut, &other).is_err());
    for invalid in [
        Receipt {
            attempt: 6,
            ..receipt
        },
        Receipt {
            predecessor: cut,
            ..receipt
        },
        Receipt {
            update: 1,
            ..receipt
        },
        Receipt {
            positions: &positions[..1],
            ..receipt
        },
        Receipt {
            positions: &[positions[1], positions[0]],
            ..receipt
        },
        Receipt {
            masks: &[&full, &full],
            ..receipt
        },
        Receipt {
            masks: &[&changed, &full],
            ..receipt
        },
        Receipt {
            masks: &[&padded],
            ..receipt
        },
        Receipt {
            tokens: 14,
            ..receipt
        },
    ] {
        assert!(b.check_receipt(7, Boundary::Zero, &invalid).is_err());
    }
}

#[test]
fn grant_withdrawal_blocks_a_prefetched_batch_and_quota_precedes_issue() {
    let row = cases().next().unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    let mut access = Access::new(x);
    for prefetch in [0, 1, 5, usize::MAX] {
        assert!(
            verified
                .open_stream(
                    &req,
                    &inputs,
                    &inventory,
                    ReaderLimits {
                        prefetch,
                        ..limits()
                    },
                    &mut access
                )
                .is_err()
        );
    }
    let mut stream = verified
        .open_stream(
            &req,
            &inputs,
            &inventory,
            ReaderLimits {
                bytes: 1,
                ..limits()
            },
            &mut access,
        )
        .unwrap();
    assert!(stream.deliver().is_err());
    assert_eq!(access.reads, 0);
    let mut access = Access::new(x);
    access.deny = Some(4);
    let mut stream = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut access)
        .unwrap();
    stream.deliver().unwrap().unwrap();
    let previous = stream.issued_cursor();
    assert!(stream.deliver().is_err());
    assert_eq!(stream.issued_cursor(), previous);
}

#[test]
fn exact_end_needs_known_prefix_and_writable_advance_only() {
    let row = cases().find(|r| r["case"] == "pad").unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    let mut access = Access::new(x);
    let mut end = |base, target, permitted: &[u64], writable: &[u64]| {
        verified
            .open_stream(&req, &inputs, &inventory, limits(), &mut access)
            .unwrap()
            .exact_end(base, target, permitted, writable)
    };
    assert!(end(None, 14, &[1], &[1]).is_err());
    assert!(end(Some(0), 14, &[1], &[]).is_err());
    assert!(end(Some(0), 15, &[1, 2], &[1, 2]).is_err());
    assert_eq!(end(Some(0), 25, &[2], &[2]).unwrap(), 2);
    let mut first = verified
        .open_stream(&req, &inputs, &inventory, limits(), &mut access)
        .unwrap();
    first.deliver().unwrap().unwrap();
    let reached = first.issued_cursor();
    let resumed = plan
        .verify(&reached, 1, Boundary::Zero, ObjectId::from_bytes([7; 32]))
        .unwrap();
    let req = request(x, &reached);
    let mut next = |base, target, permitted: &[u64], writable: &[u64]| {
        resumed
            .open_stream(&req, &inputs, &inventory, limits(), &mut access)
            .unwrap()
            .exact_end(base, target, permitted, writable)
    };
    assert_eq!(next(Some(14), 14, &[1], &[]).unwrap(), 1);
    assert!(next(Some(14), 14, &[], &[]).is_err());
    assert!(next(Some(14), 13, &[1], &[1]).is_err());
    assert!(next(Some(u64::MAX - 1), u64::MAX, &[2], &[2]).is_err());
}

#[test]
fn exact_end_counts_the_prefetched_batch_after_one_delivery() {
    let row = cases().find(|r| r["case"] == "fixed").unwrap();
    let x = &row["inputs"];
    let plan = Plan::read(x);
    let at = cursor(&x["cursor"]);
    let verified = plan
        .verify(&at, 1, Boundary::Zero, ObjectId::from_bytes([0; 32]))
        .unwrap();
    let sources = evidence(x).unwrap();
    let rows = sources.iter().map(rows).collect::<Vec<_>>();
    let inventory = inventory(&sources, &rows);
    let inputs = pools(x, &plan.segments);
    let req = request(x, &at);
    for prefetch in 2..=4 {
        let end = |target| {
            let mut access = Access::new(x);
            let mut stream = verified
                .open_stream(
                    &req,
                    &inputs,
                    &inventory,
                    ReaderLimits {
                        prefetch,
                        ..limits()
                    },
                    &mut access,
                )
                .unwrap();
            let first = stream.deliver().unwrap().unwrap();
            stream.exact_end(Some(first.tokens()), target, &[2], &[2])
        };
        assert!(end(31).is_err());
        assert_eq!(end(29), Ok(2));
    }
}
