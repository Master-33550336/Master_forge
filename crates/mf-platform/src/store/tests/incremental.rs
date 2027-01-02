use super::*;
use crate::authority::Right;
use crate::broker::{Error, RecoveryCause, control::work};
use room::{broker, caller, granted, permit};
use rusqlite::Connection;

mod snapshots;

fn db(root: &Fixture) -> Connection {
    Connection::open(root.0.join("catalog/catalog.sqlite")).unwrap()
}

fn submit_work(n: i64) -> [usize; 3] {
    let root = Fixture::new();
    granted(&root.0);
    let open = || broker(&root.0, 1 << 30);
    let mut b = open();
    intents::stage(&mut b);
    let mut i = intents::intent();
    i.request = RequestId::from_raw(83);
    let receipt = b.commit_intent(caller(), &i).unwrap();
    b.history(n, caller());
    drop(b);
    work::take();
    work::BRANCHES.with(|b| b.set(0));
    let mut b = open();
    assert_eq!(b.recovery_cause(), None);
    let [chain, state, _] = work::take();
    eprintln!(
        "open {n}: {chain} chain, {state} state, {} branches",
        work::BRANCHES.with(|b| b.get())
    );
    assert_eq!(chain, n as usize);
    assert!(state >= n as usize);
    // Renew the grant and replay the eleven operations of a Submit.
    let mut c = caller();
    c.grant = 2;
    let rights = [Right::WriteNew, Right::Read];
    let check = |b: &crate::broker::Broker| {
        for right in rights {
            b.authorize(c, right).unwrap();
        }
    };
    b.grant(c, permit(&rights)).unwrap();
    check(&b);
    check(&b);
    assert_eq!(b.commit_intent(c, &i), Ok(receipt));
    check(&b);
    assert_eq!(b.receipt_of(c, PROJECT, i.request), Ok(Some(receipt)));
    check(&b);
    assert_eq!(b.position().unwrap().sequence, n + 10);
    let work = work::take();
    eprintln!("history {n}: {work:?}");
    drop(b);
    assert_eq!(open().recovery_cause(), None);
    work
}

#[test]
fn submit_work_is_independent_of_history() {
    require_local_store!();
    let short = submit_work(100);
    let long = submit_work(10_000);
    assert_eq!(short, long);
    assert!(short.iter().all(|&n| n > 0));
}

#[test]
fn changed_rows_force_reverification_and_hold() {
    require_local_store!();
    for (sql, cause) in [
        (
            "UPDATE chain SET body=x'01' WHERE seq=0",
            RecoveryCause::LinkDigest,
        ),
        (
            "UPDATE permission SET quota=zeroblob(8)",
            RecoveryCause::LedgerDigest,
        ),
        (
            "UPDATE chain SET digest=zeroblob(32) WHERE seq=1",
            RecoveryCause::LinkDigest,
        ),
        ("DELETE FROM chain WHERE seq=1", RecoveryCause::Position),
    ] {
        let root = Fixture::new();
        granted(&root.0);
        let b = broker(&root.0, 1 << 30);
        let old = b.position();
        db(&root).execute(sql, []).unwrap();
        work::take();
        assert_eq!(b.authorize(caller(), Right::Read), Err(Error::RecoveryOnly));
        assert!(work::take()[0] > 0);
        assert_eq!(b.recovery_cause(), Some(cause), "{sql}");
        assert_eq!(b.position(), old);
        assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
    }
}

#[test]
fn peer_extension_rechecks_the_prefix_once() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    b.fund(caller(), [(mf_wire::record::Meter::Fuel, 10)].into())
        .unwrap();
    let mut peer = broker(&root.0, 1 << 30);
    assert_eq!(peer.stop(caller(), 0), Ok(crate::ledger::Answer::Stopped));
    let prior = peer.position().unwrap().sequence;
    assert_eq!(prior, 3);
    work::take();
    b.authorize(caller(), Right::Read).unwrap();
    assert!(work::take()[0] >= 3);
    b.authorize(caller(), Right::Read).unwrap();
    assert!(work::take()[0] < 3);
}

#[test]
fn old_damage_is_checked_on_open_and_at_reconciliation() {
    require_local_store!();
    for point in [None, Some("after reservation"), Some("before position")] {
        let root = Fixture::new();
        granted(&root.0);
        if let Some(point) = point {
            kill_at(&root.0, "stage intent", point);
        }
        db(&root)
            .execute("UPDATE chain SET body=x'01' WHERE seq=0", [])
            .unwrap();
        let b = broker(&root.0, 1 << 30);
        assert_eq!(b.recovery_cause(), Some(RecoveryCause::LinkDigest));
        assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
    }
}

#[test]
fn old_grant_vector_opens_and_switches_once() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let open = || broker(&root.0, 1 << 30);
    let mut b = open();
    let mut c = caller();
    c.grant = 2;
    c.now = 2;
    b.grant(c, permit(&[Right::Read])).unwrap();
    for _ in 0..24 {
        b.revoke(2).unwrap();
    }
    c.grant = 3;
    b.grant(c, permit(&[Right::Cancel])).unwrap();
    let tip = b.old_grants();
    assert_eq!(
        blake3::Hash::from_bytes(tip.digest).to_hex().as_str(),
        "14d0b1d7bf36fa76c802008e0fc3c08a2aea618a860f33b345d3bd1ff833a6aa"
    );
    drop(b);
    let b = open();
    assert_eq!(b.position(), Some(tip));
    b.authorize(c, Right::Cancel).unwrap();
    drop(b);
    let b = open();
    assert_eq!(b.recovery_cause(), None);
    b.authorize(c, Right::Cancel).unwrap();
    b.flat_tip("mf-platform control link 2");
    drop(b);
    assert_eq!(open().recovery_cause(), Some(RecoveryCause::LinkDigest));
}

#[test]
fn current_link_never_accepts_a_flat_digest() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    broker(&root.0, 1 << 30).flat_tip("mf-platform control link 3");
    assert_eq!(
        broker(&root.0, 1 << 30).recovery_cause(),
        Some(RecoveryCause::LedgerDigest)
    );
}

#[test]
fn indexes_match_first_receipts_and_stages_after_peer_writes() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let open = || broker(&root.0, 1 << 30);
    let mut b = open();
    b.fund(caller(), [(mf_wire::record::Meter::Fuel, 10)].into())
        .unwrap();
    for i in 0..12u64 {
        let mut c = caller();
        c.now = i + 1;
        b.stage_intent(c, &[i as u8 % 4], RevisionType::Report, "test")
            .unwrap();
        c.grant = 2 + u128::from(i % 3);
        b.grant(c, permit(&[Right::Read])).unwrap();
        assert_eq!(b.grant(c, permit(&[Right::Cancel])), Err(Error::Conflict));
    }
    b.compare_indexes();
    let mut peer = open();
    peer.stop(caller(), 0).unwrap();
    b.compare_indexes();
    drop(peer);
    drop(b);
    open().compare_indexes();
}

#[test]
fn a_valid_but_divergent_history_cannot_replace_the_verified_head() {
    require_local_store!();
    let root = Fixture::new();
    let other = Fixture::new();
    granted(&root.0);
    granted(&other.0);
    let b = broker(&root.0, 1 << 30);
    b.authorize(caller(), Right::Read).unwrap();
    let old = b.position();
    let replacement = broker(&other.0, 1 << 30);
    replacement.authorize(caller(), Right::WriteNew).unwrap();
    replacement.authorize(caller(), Right::Read).unwrap();
    drop(replacement);
    let connection = db(&root);
    connection
        .execute(
            "ATTACH DATABASE ? AS peer",
            [other.0.join("catalog/catalog.sqlite").to_str().unwrap()],
        )
        .unwrap();
    connection.execute_batch(
        "BEGIN; DELETE FROM main.chain; INSERT INTO main.chain SELECT * FROM peer.chain;
         DELETE FROM main.access_log; INSERT INTO main.access_log SELECT * FROM peer.access_log; COMMIT"
    ).unwrap();
    drop(connection);
    let file = |f: &Fixture| {
        fs::read_dir(f.0.join("control"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    };
    fs::copy(file(&other), file(&root)).unwrap();
    assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
    assert_eq!(b.recovery_cause(), Some(RecoveryCause::Predecessor));
    assert_eq!(b.position(), old);
    drop(b);
    assert_eq!(broker(&root.0, 1 << 30).recovery_cause(), None);
}
