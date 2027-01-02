use super::*;
use crate::ledger::{Answer, Key};
use mf_wire::record::{FactKind, Meter};

#[test]
fn recorded_cannot_see_an_unpublished_peer_stop() {
    require_local_store!();
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    b.fund(caller(), [(Meter::Fuel, 10)].into()).unwrap();
    assert_eq!(b.position().unwrap().sequence, 2);
    let path = root.0.clone();
    let (go, start) = channel();
    let (ready, paused) = channel();
    let (publish, resume) = channel();
    let limit = Duration::from_secs(20);
    let peer = std::thread::spawn(move || {
        let mut peer = broker(&path, 1 << 30);
        start.recv_timeout(limit).unwrap();
        room::meanwhile("before position", move || {
            ready.send(()).unwrap();
            resume.recv_timeout(limit).unwrap();
        });
        peer.stop(caller(), 0)
    });
    room::meanwhile("verified read", move || {
        go.send(()).unwrap();
        paused.recv_timeout(limit).unwrap();
    });
    let result = b.recorded::<Answer>(3);
    assert_eq!(b.position().unwrap().sequence, 2);
    publish.send(()).unwrap();
    assert_eq!(peer.join().unwrap(), Ok(Answer::Stopped));
    assert_eq!(result, Err(Error::NotFound));
    assert_eq!(b.recorded::<Answer>(3), Ok(Ok(Answer::Stopped)));
    assert_eq!(b.position().unwrap().sequence, 3);
}

#[test]
fn recorded_reads_only_the_verified_result() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    intents::stage(&mut b);
    let receipt = b.commit_intent(caller(), &intents::intent()).unwrap();
    let seq = b.position().unwrap().sequence;
    let other = db(&root);
    room::meanwhile("verified read", move || {
        assert_eq!(
            other
                .execute("UPDATE chain SET result=zeroblob(68) WHERE seq=?", [seq])
                .unwrap(),
            1
        );
    });
    assert_eq!(b.recorded::<[u8; 68]>(seq), Ok(Ok(receipt)));
    assert_eq!(b.recorded::<[u8; 68]>(seq), Err(Error::RecoveryOnly));
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::LinkDigest));
}

#[test]
fn stage_hit_and_metadata_share_the_verified_snapshot() {
    require_local_store!();
    for commit in [true, false] {
        let root = Fixture::new();
        granted(&root.0);
        let mut b = broker(&root.0, 1 << 30);
        intents::stage(&mut b);
        let seq = b.position().unwrap().sequence;
        let other = db(&root);
        room::meanwhile("stage index hit", move || {
            assert_eq!(other.execute("UPDATE chain SET result=CAST(substr(result,1,length(result)-1)||x'61' AS BLOB) WHERE seq=?", [seq]).unwrap(),1);
        });
        let result = if commit {
            b.commit_intent(caller(), &intents::intent()).map(drop)
        } else {
            b.stage_intent(caller(), b"abc", RevisionType::Report, "fixture")
                .map(drop)
        };
        assert_eq!(result, Err(Error::RecoveryOnly));
        assert_eq!(b.recovery_cause(), Some(RecoveryCause::LinkDigest));
        assert_eq!(b.position().unwrap().sequence, seq);
    }
}

fn revoke(db: &Connection) {
    assert_eq!(
        db.execute("UPDATE permission SET revoked=1", []).unwrap(),
        1
    );
}

#[test]
fn commit_checks_changed_state() {
    require_local_store!();
    permissions_cannot_hide_changed_state("commit");
}
#[test]
fn stop_checks_changed_state() {
    require_local_store!();
    permissions_cannot_hide_changed_state("stop");
}
#[test]
fn report_checks_changed_state() {
    require_local_store!();
    permissions_cannot_hide_changed_state("report");
}
fn permissions_cannot_hide_changed_state(op: &str) {
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    intents::stage(&mut b);
    let pos = b.position();
    revoke(&db(&root));
    let result = match op {
        "commit" => b.commit_intent(caller(), &intents::intent()).map(drop),
        "stop" => b.stop(caller(), 0).map(drop),
        _ => b.ack_quiesced(caller(), stop_report()).map(drop),
    };
    assert_eq!(
        b.recovery_cause(),
        Some(RecoveryCause::LedgerDigest),
        "{op}"
    );
    assert_eq!(
        result,
        Err(if op == "stop" {
            Error::NotFound
        } else {
            Error::RecoveryOnly
        }),
        "{op}"
    );
    assert_eq!(b.position(), pos);
    assert_eq!(b.recovery_stops().count(), 0);
}

#[test]
fn review_checks_the_verified_permission() {
    require_local_store!();
    preflight_permissions_stay_in_the_checked_snapshot("review");
}
#[test]
fn decide_checks_the_verified_permission() {
    require_local_store!();
    preflight_permissions_stay_in_the_checked_snapshot("decide");
}
#[test]
fn publish_checks_the_verified_permission() {
    require_local_store!();
    preflight_permissions_stay_in_the_checked_snapshot("publish");
}
#[test]
fn stage_checks_the_verified_permission() {
    require_local_store!();
    preflight_permissions_stay_in_the_checked_snapshot("stage");
}
#[test]
fn write_checks_the_verified_permission() {
    require_local_store!();
    preflight_permissions_stay_in_the_checked_snapshot("write");
}
fn preflight_permissions_stay_in_the_checked_snapshot(op: &str) {
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let c = caller();
    let mut p = room::wide(1, 2);
    p.cells.retain(|&id, _| id == 0);
    let review = b.review(c, &p).unwrap();
    let pos = b.position();
    let other = db(&root);
    room::meanwhile("verified read", move || revoke(&other));
    let request = RequestId::from_raw(10);
    let result = match op {
        "review" => b.review(c, &p).map(drop),
        "decide" => b
            .decide(c, request, &review, crate::broker::Action::Reject)
            .map(drop),
        "publish" => b
            .publish(
                c,
                5,
                Key {
                    lease: 4,
                    generation: 3,
                    operation: 7,
                    attempt: 41,
                },
                request,
                b"abc",
            )
            .map(drop),
        "stage" => b
            .stage_intent(c, b"abc", RevisionType::Report, "fixture")
            .map(drop),
        _ => b.advance_evidence(c, 2),
    };
    assert_eq!(result, Err(Error::RecoveryOnly), "{op}");
    assert_eq!(
        b.recovery_cause(),
        Some(RecoveryCause::LedgerDigest),
        "{op}"
    );
    assert_eq!(b.position(), pos);
}

#[test]
fn a_shorter_valid_history_cannot_replace_the_verified_head() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let b = broker(&root.0, 1 << 30);
    let path = recovery::control(&root.0);
    let earlier = fs::read(&path).unwrap();
    assert_eq!(b.position().unwrap().sequence, 1);
    b.authorize(caller(), Right::Read).unwrap();
    let pos = b.position();
    assert_eq!(pos.unwrap().sequence, 2);
    let other = db(&root);
    assert_eq!(
        other.execute("DELETE FROM chain WHERE seq=2", []).unwrap(),
        1
    );
    assert_eq!(other.execute("DELETE FROM access_log", []).unwrap(), 1);
    fs::write(path, earlier).unwrap();
    assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::Predecessor));
    assert_eq!(b.position(), pos);
    drop(b);
    assert_eq!(broker(&root.0, 1 << 30).recovery_cause(), None);
}

// Simulate a change after verification, restored before the logged write.
// The preflight must read exactly the permission it verified.
fn transient_revocation(root: &Fixture) {
    let other = db(root);
    room::meanwhile("verified read", move || {
        revoke(&other);
        room::meanwhile("before access write", move || {
            assert_eq!(
                other
                    .execute("UPDATE permission SET revoked=0", [])
                    .unwrap(),
                1
            );
        });
    });
}

#[test]
fn blob_read_checks_the_verified_permission() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    intents::stage(&mut b);
    for _ in 0..2 {
        transient_revocation(&root);
        assert_eq!(
            b.read(caller(), intents::intent().object, 0..3).unwrap(),
            b"abc"
        );
    }
}

#[test]
fn seal_checks_the_verified_permission() {
    require_local_store!();
    segment_check("seal");
}
#[test]
fn segment_read_checks_the_verified_permission() {
    require_local_store!();
    segment_check("read");
}
#[test]
fn release_checks_the_verified_permission() {
    require_local_store!();
    segment_check("release");
}

fn segment_check(op: &str) {
    use mf_types::segment::{SealRequest, SegmentStore};
    let root = Fixture::new();
    granted(&root.0);
    let mut s = broker(&root.0, 1 << 30).segments(caller());
    let request = || SealRequest {
        request: RequestId::from_raw(101),
        bytes: b"abc",
        expected: ObjectType::AIR_SEGMENT.id_of(b"abc"),
    };
    if op == "seal" {
        transient_revocation(&root);
    }
    let h = s.seal(request()).unwrap();
    transient_revocation(&root);
    match op {
        "seal" => assert_eq!(s.seal(request()).unwrap(), h),
        "read" => assert_eq!(s.read(&h).unwrap(), b"abc"),
        _ => s.release(h).unwrap(),
    }
}

fn stop_report() -> mf_wire::record::Fact {
    let codec = mf_wire::Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, mf_wire::ALL).unwrap();
    let bytes = include_bytes!("../../../../../../schemas/recorded/tree-gone.bin");
    let mf_wire::Message::Fact(mut f) = codec.receive(&mut &bytes[..]).unwrap().unwrap().body
    else {
        panic!()
    };
    f.kind = Some(FactKind::StopAsked as i32);
    f
}

fn local_stop(root: &Fixture, project: u64) -> crate::broker::Broker {
    let open = || room::broker_for(&root.0, 1 << 30, ProjectId::from_raw(project));
    let mut b = open();
    b.grant(
        caller(),
        permit(&[Right::Read, Right::Cancel, Right::Execute]),
    )
    .unwrap();
    b.fund(caller(), [(Meter::Fuel, 10)].into()).unwrap();
    let file = recovery::control(&root.0);
    let position = fs::read(&file).unwrap();
    fs::remove_file(&file).unwrap();
    assert_eq!(b.stop(caller(), 0), Ok(Answer::Stopped));
    drop(b);
    fs::write(file, position).unwrap();
    open()
}

#[test]
fn an_unverified_delivery_cannot_clear_a_local_stop() {
    require_local_store!();
    let root = Fixture::new();
    let mut b = local_stop(&root, 871);
    let other = db(&root);
    // The first read checks permission. The second checks delivery.
    room::meanwhile("verified read", move || {
        room::meanwhile("verified read", move || {
            other
                .execute("INSERT INTO stop_delivery VALUES(0,'NoWork')", [])
                .unwrap();
        });
    });
    assert_eq!(b.stop(caller(), 0), Err(Error::RecoveryOnly));
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::LedgerDigest));
    assert_eq!(b.recovery_stops().next().map(|(_, node)| node), Some(0));
}

#[test]
fn an_unverified_assignment_cannot_route_a_stop_report() {
    require_local_store!();
    let root = Fixture::new();
    let mut b = local_stop(&root, 872);
    let f = stop_report();
    db(&root)
        .execute(
            "INSERT INTO assignment VALUES(?,?,0,1,1,x'00',0,0,0,0)",
            rusqlite::params![f.attempt() as i64, f.epoch() as i64],
        )
        .unwrap();
    assert_eq!(b.ack_quiesced(caller(), f), Err(Error::RecoveryOnly));
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::LedgerDigest));
    assert_eq!(b.recovery_stops().next().map(|(_, node)| node), Some(0));
}

#[test]
fn refused_report_rechecks_state_before_changing_fences() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let other = db(&root);
    let mut stranger = caller();
    stranger.grant = 9;
    room::meanwhile("verified read", move || revoke(&other));
    assert_eq!(
        b.ack_quiesced(stranger, stop_report()),
        Err(Error::NotFound)
    );
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::LedgerDigest));
}
