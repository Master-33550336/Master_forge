use super::*;
use crate::authority::{Call, Right};
use crate::broker::{Broker, Error};
use crate::ledger::Answer;
use mf_types::{Amount, Intent};
use mf_wire::record::Meter;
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
pub(super) fn control(root: &Path) -> PathBuf {
    fs::read_dir(root.join("control"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

fn check_log(root: &Path, pending: &[u8], position: i64, committed: bool) {
    let reservation = &pending[72..pending.len() - 32];
    assert_eq!(&reservation[..8], &position.to_le_bytes());
    let mut request = 9u64.to_le_bytes().to_vec();
    request.extend(b"reconcile");
    request.push(0);
    request.extend(position.to_le_bytes());
    let mut body = (reservation.len() as u64).to_le_bytes().to_vec();
    body.extend(reservation);
    body.extend(8u64.to_le_bytes());
    body.extend(if committed { b"resolved" } else { b"released" });
    let log = db(root)
        .query_row(
            "SELECT request,body FROM chain WHERE seq=? AND outcome='Done' AND result=x''",
            [position + i64::from(committed)],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?)),
        )
        .unwrap();
    assert_eq!(log, (request, body));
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
    check_log(&root.0, &pending, 20, true);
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
            let pending = fs::read(control(&root.0)).unwrap();
            kill_at(&root.0, "stage intent", cut);
            if cut == "after reconcile commit" {
                check_log(&root.0, &pending, 2, point == "before position");
            }
            let b = broker(&root.0, 1 << 30);
            let seq = if point == "before position" { 3 } else { 2 };
            assert_eq!(b.recorded::<()>(seq), Ok(Ok(())));
            check_log(&root.0, &pending, 2, point == "before position");
            assert_eq!(b.position().unwrap().sequence, seq);
            drop(b);
            let b = broker(&root.0, 1 << 30);
            assert_eq!(b.position().unwrap().sequence, seq);
            assert_eq!(b.recorded::<()>(seq), Ok(Ok(())));
            check_log(&root.0, &pending, 2, point == "before position");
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

const FULL: u64 = 532_480;

fn retry_fence(b: &mut Broker, name: &str) {
    match name {
        "stop" | "record stop" => assert_eq!(b.stop(caller(), 0), Ok(Answer::Stopped)),
        "revoke" => b.revoke(1).unwrap(),
        "grant" => b.grant(call(3), permit(&[Right::Cancel])).unwrap(),
        _ => unreachable!(),
    }
}
pub(super) fn full_child(root: &Path, name: &str) {
    if name == "ordinary" {
        broker(root, 1 << 30)
            .grant(call(3), permit(&[Right::Read]))
            .unwrap();
        return;
    }
    if name == "record stop" {
        // A stop while the protected file is unavailable lives in this
        // process. Retrying with the file restored must record it first.
        let path = control(root);
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(broker(root, FULL).stop(caller(), 0), Ok(Answer::Stopped));
        fs::write(path, bytes).unwrap();
    }
    retry_fence(&mut broker(root, FULL), name);
}

// Fill the last leaf with real revoke rows. Leave room for the original
// operation at the second cut, but force its log row onto a new page.
fn pending_fence(name: &str, point: &str) -> (Fixture, i64) {
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    b.grant(call(2), permit(&[Right::Read])).unwrap();
    if matches!(name, "stop" | "record stop") {
        b.fund(caller(), [(Meter::Fuel, 10)].into()).unwrap();
    }
    let count = match (name, point) {
        ("stop" | "record stop", "after reservation") => 25,
        (_, "after reservation") => 27,
        ("revoke", _) => 26,
        _ => 24,
    };
    for _ in 0..count {
        b.revoke(2).unwrap();
    }
    let position = b.position().unwrap().sequence + 1;
    drop(b);
    kill_at(&root.0, &format!("full {name}"), point);
    (root, position)
}

fn full_cut(name: &str, point: &str) {
    let (root, position) = pending_fence(name, point);
    let committed = point == "before position";
    let seq = position + i64::from(committed);
    let pending = fs::read(control(&root.0)).unwrap();
    assert_eq!(&pending[128..128 + name.len()], name.as_bytes());
    let pages = || {
        db(&root.0)
            .query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0))
            .unwrap()
    };
    let before = pages();
    let mut b = broker(&root.0, FULL);
    assert_eq!(b.recovery_cause(), None);
    assert!(pages() > before);
    assert_eq!(b.position().unwrap().sequence, seq);
    check_log(&root.0, &pending, position, committed);
    retry_fence(&mut b, name);
    drop(b);
    assert_eq!(broker(&root.0, FULL).recovery_cause(), None);
}

#[test]
fn full_stop_before_commit() {
    require_local_store!();
    full_cut("stop", "after reservation");
}
#[test]
fn full_stop_after_commit() {
    require_local_store!();
    full_cut("stop", "before position");
}
#[test]
fn full_record_stop_before_commit() {
    require_local_store!();
    full_cut("record stop", "after reservation");
}
#[test]
fn full_record_stop_after_commit() {
    require_local_store!();
    full_cut("record stop", "before position");
}
#[test]
fn full_revoke_before_commit() {
    require_local_store!();
    full_cut("revoke", "after reservation");
}
#[test]
fn full_revoke_after_commit() {
    require_local_store!();
    full_cut("revoke", "before position");
}
#[test]
fn full_grant_cancel_before_commit() {
    require_local_store!();
    full_cut("grant", "after reservation");
}
#[test]
fn full_grant_cancel_after_commit() {
    require_local_store!();
    full_cut("grant", "before position");
}

#[test]
fn ordinary_grant_stays_bounded() {
    require_local_store!();
    for point in ["after reservation", "before position"] {
        let (root, position) = pending_fence("ordinary", point);
        let path = control(&root.0);
        let pending = fs::read(&path).unwrap();
        let b = broker(&root.0, FULL);
        assert_eq!(
            b.recovery_cause(),
            Some(crate::broker::RecoveryCause::CatalogFull)
        );
        assert_eq!(fs::read(path).unwrap(), pending);
        drop(b);
        assert_eq!(broker(&root.0, 1 << 30).recovery_cause(), None);
        check_log(&root.0, &pending, position, point == "before position");
    }
}

#[test]
fn unexpected_reservation_trailers_stay_held() {
    require_local_store!();
    for (name, trailer) in [
        ("ordinary", &[2][..]),
        ("ordinary", &[1, 1]),
        ("revoke", &[1]),
    ] {
        let (root, _) = pending_fence(name, "after reservation");
        let path = control(&root.0);
        let mut bytes = fs::read(&path).unwrap();
        bytes.truncate(bytes.len() - 32);
        bytes.extend(trailer);
        let tag = blake3::keyed_hash(&[42; 32], &bytes);
        bytes.extend(tag.as_bytes());
        fs::write(&path, &bytes).unwrap();
        let b = broker(&root.0, 1 << 30);
        assert_eq!(
            b.recovery_cause(),
            Some(crate::broker::RecoveryCause::Reservation)
        );
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn cancel_only_marker_is_outside_the_request_but_authenticated() {
    require_local_store!();
    let (root, position) = pending_fence("grant", "before position");
    let path = control(&root.0);
    let mut bytes = fs::read(&path).unwrap();
    let db = db(&root.0);
    let (request, body, link): (Vec<u8>, Vec<u8>, [u8; 32]) = db
        .query_row(
            "SELECT request,body,digest FROM chain WHERE seq=?",
            [position],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    let mut digest = blake3::Hasher::new();
    digest
        .update(&(body.len() as u64).to_le_bytes())
        .update(&body);
    assert_eq!(&bytes[80..112], digest.finalize().as_bytes());
    assert_eq!(&bytes[112..120], &(request.len() as u64).to_le_bytes());
    assert_eq!(&bytes[120..120 + request.len()], request);
    let schema: String = db
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='chain'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    // The new link covers the whole prefix, request, body and state.
    assert_eq!(
        blake3::Hash::from_bytes(link).to_hex().as_str(),
        "b78ae1dfd033b67c835e4f7c48bc7e1006bda5f7773b6d52a732464b08672e4c"
    );
    assert_eq!(
        blake3::hash(schema.as_bytes()).to_hex().as_str(),
        "6ec82047f0c5ea28a8c578384b9cbaad853d9c2909c53b195ddab2ca6f454448"
    );
    let marker = 120 + request.len();
    assert_eq!(&bytes[marker..bytes.len() - 32], &[1]);
    bytes[marker] = 2;
    fs::write(path, bytes).unwrap();
    assert_eq!(
        broker(&root.0, FULL).recovery_cause(),
        Some(crate::broker::RecoveryCause::Authority)
    );
}
