use super::*;
use crate::authority::{Call, Right};
use crate::broker::{Broker, Error};
use mf_types::{Amount, Intent};
use room::{broker, broker_for, caller, granted, permit};
use rusqlite::Connection;

const SCOPE: ProjectId = ProjectId::from_raw(42);
fn retry() -> Intent {
    Intent {
        project: SCOPE,
        request: RequestId::from_raw(83),
        if_match: RevisionId::from_raw(0),
        object: ObjectType::BLOB.id_of(b"artifact"),
        amount: Amount::Bytes(Bytes::new(1)),
    }
}
fn call(grant: u128) -> Call {
    Call {
        grant,
        now: 2,
        ..caller()
    }
}
fn authorize(b: &Broker, c: Call) {
    for right in [Right::WriteNew, Right::Read] {
        b.authorize(c, right).unwrap();
    }
}
pub(super) fn retry_child(root: &Path) {
    let writer = std::sync::Mutex::new(broker_for(root, 1 << 30, SCOPE));
    let ready = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                ready.wait();
                writer
                    .lock()
                    .unwrap()
                    .commit_intent(call(4), &retry())
                    .unwrap();
            });
        }
    });
}

fn db(root: &Path) -> Connection {
    Connection::open(root.join("catalog/catalog.sqlite")).unwrap()
}
fn control(root: &Path) -> PathBuf {
    fs::read_dir(root.join("control"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

#[test]
fn killed_concurrent_retry_resolves_once() {
    require_local_store!();
    // Reproduce the interrupted retry: the first grant committed at 9,
    // the renewed grant retried at 20, and the authority still named 19.
    let root = Fixture::new();
    let open = || broker_for(&root.0, 1 << 30, SCOPE);
    let mut b = open();
    let rights = [Right::WriteNew, Right::Read];
    let parent = permit(&[Right::WriteNew, Right::Read, Right::PolicyAdmin]);
    b.grant(call(1), parent.clone()).unwrap();
    b.stage_intent(call(1), b"artifact", RevisionType::Report, "fixture")
        .unwrap();
    b.grant(call(2), parent).unwrap();
    let mut child = permit(&rights);
    child.parent = Some(2);
    b.grant(call(3), child.clone()).unwrap();
    authorize(&b, call(3));
    authorize(&b, call(3));
    let i = retry();
    let receipt = b.commit_intent(call(3), &i).unwrap();
    assert_eq!(b.position().unwrap().sequence, 9);
    authorize(&b, call(3));
    assert_eq!(b.receipt_of(call(3), SCOPE, i.request), Ok(Some(receipt)));
    authorize(&b, call(3));
    b.grant(call(4), child).unwrap();
    authorize(&b, call(4));
    authorize(&b, call(4));
    let previous = b.position().unwrap();
    assert_eq!(previous.sequence, 19);
    drop(b);
    kill_at(&root.0, "concurrent retry", "before position");
    let file = control(&root.0);
    let pending = fs::read(&file).unwrap();
    assert_eq!(&pending[40..72], &previous.digest);
    assert_eq!(&pending[72..80], &20i64.to_le_bytes());
    let original = || {
        let db = db(&root.0);
        let mut stmt = db
            .prepare("SELECT * FROM chain WHERE seq<=20 ORDER BY seq")
            .unwrap();
        stmt.query_map([], |r| {
            (0..7)
                .map(|idx| r.get::<_, rusqlite::types::Value>(idx))
                .collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
    };
    let prefix = original();
    assert_eq!(prefix.len(), 21);
    let check = || {
        let db = db(&root.0);
        for table in ["event", "receipt", "revision", "outbox", "head"] {
            assert_eq!(
                db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                    .get::<_, i64>(0))
                    .unwrap(),
                1,
                "{table}"
            );
        }
        let saved: [u8; 68] = db
            .query_row(
                "SELECT b.result FROM chain a JOIN chain b ON a.body=b.body AND a.result=b.result
             WHERE a.seq=9 AND b.seq=20 AND a.request<>b.request AND b.request=?",
                [&pending[120..pending.len() - 32]],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(saved, receipt);
    };
    check();
    let b = open();
    assert_eq!(b.recorded::<[u8; 68]>(20), Ok(Ok(receipt)));
    assert_eq!(b.recorded::<()>(21), Ok(Ok(())));
    let settled = b.position().unwrap();
    assert_eq!(settled.sequence, 21);
    let bytes = fs::read(&file).unwrap();
    drop(b);
    let mut b = open();
    assert_eq!(b.position(), Some(settled));
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(original(), prefix);
    assert_eq!(b.commit_intent(call(4), &i), Ok(receipt));
    check();
}

fn interrupted(point: &str) -> Fixture {
    let root = Fixture::new();
    granted(&root.0);
    kill_at(&root.0, "stage intent", point);
    root
}

#[test]
fn killed_reconciliation_finishes_without_a_second_row() {
    require_local_store!();
    for point in ["after reservation", "before settlement", "before position"] {
        for cut in ["before reconcile commit", "after reconcile commit"] {
            let root = interrupted(point);
            kill_at(&root.0, "stage intent", cut);
            let b = broker(&root.0, 1 << 30);
            let seq = if point == "before position" { 3 } else { 2 };
            assert_eq!(b.recorded::<()>(seq), Ok(Ok(())));
            assert_eq!(b.position().unwrap().sequence, seq);
            drop(b);
            let b = broker(&root.0, 1 << 30);
            assert_eq!(b.position().unwrap().sequence, seq);
            assert_eq!(b.recorded::<()>(seq), Ok(Ok(())));
            assert_eq!(
                db(&root.0)
                    .query_row("SELECT count(*) FROM artifact", [], |row| row
                        .get::<_, i64>(0))
                    .unwrap(),
                i64::from(point == "before position")
            );
        }
    }
}

#[test]
fn unmatched_effect_keeps_commit_and_grant_cuts_held() {
    require_local_store!();
    for action in ["intent", "grant"] {
        for point in ["after reservation", "before settlement", "before position"] {
            let root = Fixture::new();
            granted(&root.0);
            if action == "grant" {
                fs::write(root.0.join("limit"), (1u64 << 30).to_string()).unwrap();
            } else {
                super::intents::stage(&mut broker(&root.0, 1 << 30));
            }
            kill_at(&root.0, action, point);
            let file = control(&root.0);
            let kept = fs::read(&file).unwrap();
            let db = db(&root.0);
            let count = || {
                db.query_row("SELECT count(*) FROM chain", [], |r| r.get::<_, i64>(0))
                    .unwrap()
            };
            let before = count();
            db.execute("UPDATE permission SET quota=zeroblob(8)", [])
                .unwrap();
            let mut b = broker(&root.0, 1 << 30);
            if action == "grant" {
                assert_eq!(
                    room::wide_grant(&mut b),
                    Err(Error::RecoveryOnly),
                    "{point}"
                );
            } else {
                assert_eq!(
                    b.receipt_of(caller(), PROJECT, super::intents::intent().request),
                    Err(Error::RecoveryOnly),
                    "{point}"
                );
            }
            assert_eq!(count(), before);
            assert_eq!(fs::read(file).unwrap(), kept);
        }
    }
}

#[test]
fn mismatches_stay_held_with_their_cause() {
    require_local_store!();
    use crate::broker::RecoveryCause::*;
    for (cause, offset, sql) in [
        (Position, Some(72), ""),
        (Predecessor, Some(40), ""),
        (BodyDigest, Some(80), ""),
        (Request, Some(150), ""),
        (Reservation, Some(112), ""),
        (
            LinkDigest,
            None,
            "UPDATE chain SET digest=zeroblob(32) WHERE seq=2",
        ),
        (
            LedgerDigest,
            None,
            "UPDATE chain SET state=zeroblob(32) WHERE seq=2",
        ),
        (LedgerDigest, None, "DELETE FROM artifact"),
        (Position, None, "UPDATE chain SET seq=3 WHERE seq=2"),
        (Request, None, "UPDATE chain SET request=x'01' WHERE seq=2"),
        (BodyDigest, None, "UPDATE chain SET body=x'01' WHERE seq=2"),
        (
            LinkDigest,
            None,
            "UPDATE chain SET result=x'01' WHERE seq=2",
        ),
        (Authority, None, ""),
    ] {
        let root = interrupted("before position");
        let file = control(&root.0);
        let mut bytes = fs::read(&file).unwrap();
        if let Some(i) = offset {
            bytes[i] ^= 1;
            let (body, tag) = bytes.split_last_chunk_mut::<32>().unwrap();
            tag.copy_from_slice(blake3::keyed_hash(&[42; 32], body).as_bytes());
            fs::write(&file, &bytes).unwrap();
        } else if sql.is_empty() {
            bytes[80] ^= 1;
            fs::write(&file, &bytes).unwrap();
        } else {
            db(&root.0).execute(sql, []).unwrap();
        }
        for _ in 0..2 {
            let b = broker(&root.0, 1 << 30);
            assert_eq!(b.recovery_cause(), Some(cause), "{sql}");
            assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
            assert_eq!(fs::read(&file).unwrap(), bytes);
            assert_eq!(
                db(&root.0)
                    .query_row("SELECT count(*) FROM chain", [], |row| row.get::<_, i64>(0))
                    .unwrap(),
                3
            );
        }
    }
}

#[test]
fn interrupted_log_must_match_the_exact_disposition() {
    require_local_store!();
    use crate::broker::RecoveryCause;
    for point in ["before settlement", "before position"] {
        let root = interrupted(point);
        kill_at(&root.0, "stage intent", "after reconcile commit");
        let file = control(&root.0);
        let held = fs::read(&file).unwrap();
        let db = db(&root.0);
        db.execute(
            "UPDATE chain SET body=x'00' WHERE seq=(SELECT max(seq) FROM chain)",
            [],
        )
        .unwrap();
        let b = broker(&root.0, 1 << 30);
        assert_eq!(b.recovery_cause(), Some(RecoveryCause::Disposition));
        assert_eq!(b.list(caller()), Err(Error::RecoveryOnly));
        assert_eq!(fs::read(file).unwrap(), held);
    }
}
