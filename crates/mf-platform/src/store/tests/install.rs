use super::*;
use crate::{broker::Error, supervisor::Output};
use mf_types::records::QuarantineShard;
use mf_wire::{
    Codec, Frame, JOBS, MAX_BYTES, MAX_DEPTH, Message,
    record::{Chunk, Final, NamedObject, Outcome},
};
use room::{broker, caller, granted};
use rusqlite::Connection;

pub(crate) fn staged_output(name: &str, data: &[u8]) -> (Output, NamedObject) {
    let item = NamedObject {
        name: Some(name.into()),
        object: Some(ObjectType::BLOB.id_of(data).as_bytes().to_vec()),
        length: Some(data.len() as u64),
    };
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).unwrap();
    let mut out = Output::default();
    let mut send = |body| {
        let mut frame = vec![];
        codec
            .send(
                &mut frame,
                Frame {
                    request: RequestId::from_raw(1),
                    body,
                },
            )
            .unwrap();
        out.append(&frame);
    };
    let parts = data.chunks(16384);
    let count = parts.len() as u64;
    for (i, part) in parts.enumerate() {
        send(Message::Chunk(Chunk {
            attempt: Some(1),
            sequence: Some(i as u64 + 1),
            name: item.name.clone(),
            offset: Some(i as u64 * 16384),
            data: Some(part.to_vec()),
        }));
    }
    send(Message::Final(Final {
        attempt: Some(1),
        sequence: Some(count + 1),
        outcome: Some(Outcome::Complete as i32),
        outputs: vec![item.clone()],
        reason: None,
    }));
    assert!(out.accepted(1));
    (out, item)
}

fn catalog(root: &Path) -> Connection {
    Connection::open(root.join("catalog/catalog.sqlite")).unwrap()
}

fn counts(root: &Path) -> [i64; 3] {
    let db = catalog(root);
    ["object", "artifact", "pin"].map(|table| {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    })
}

#[test]
fn install_checks_the_staged_name_length_and_id() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let (mut out, item) = staged_output("result", b"abc");
    for wrong in [
        NamedObject {
            name: Some("other".into()),
            ..item.clone()
        },
        NamedObject {
            length: Some(2),
            ..item.clone()
        },
        NamedObject {
            length: Some(4),
            ..item.clone()
        },
        NamedObject {
            object: Some(ObjectType::BLOB.id_of(b"xyz").as_bytes().to_vec()),
            ..item.clone()
        },
        NamedObject {
            object: None,
            ..item.clone()
        },
    ] {
        let reason = b
            .install_output(caller(), &mut out, &wrong, false, "fixture")
            .unwrap_err();
        if wrong.name() == item.name() {
            assert!(
                reason.to_string().contains("output ID or length"),
                "{reason}"
            );
        } else {
            assert_eq!(reason, Error::Unstaged);
        }
        assert_eq!(counts(&root.0), [0; 3]);
    }
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, " "),
        Err(Error::InvalidLicense)
    );
    out.fence();
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Err(Error::Unstaged)
    );
    assert_eq!(counts(&root.0), [0; 3]);
}

#[test]
fn install_requires_restricted_quarantine() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let (mut out, item) = staged_output(QuarantineShard::NAME, b"abc");
    let error = b
        .install_output(caller(), &mut out, &item, false, "fixture")
        .unwrap_err();
    assert!(error.to_string().contains(QuarantineShard::NAME));
    assert_eq!(counts(&root.0), [0; 3]);
    let id = blob().expected;
    assert_eq!(
        b.install_output(caller(), &mut out, &item, true, "fixture"),
        Ok(id)
    );
    assert_eq!(b.read(caller(), id, 0..3), Err(Error::NotFound));
    assert_eq!(counts(&root.0), [1; 3]);
}

#[test]
fn install_again_keeps_one_object_and_one_pin() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let id = blob().expected;
    let (mut out, item) = staged_output("result", b"abc");
    for _ in 0..2 {
        let mut b = broker(&root.0, 1 << 30);
        assert_eq!(
            b.install_output(caller(), &mut out, &item, false, "fixture"),
            Ok(id)
        );
        assert_eq!(
            b.recorded::<ObjectId>(b.position().unwrap().sequence),
            Ok(Ok(id))
        );
        assert_eq!(b.read(caller(), id, 0..3).unwrap(), b"abc");
        assert_eq!(counts(&root.0), [1; 3]);
    }
    let mut b = broker(&root.0, 1 << 30);
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "other"),
        Err(Error::Conflict)
    );
    b.revoke(caller().grant).unwrap();
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Err(Error::NotFound)
    );
    assert_eq!(counts(&root.0), [1; 3]);
}

pub(super) fn child(root: &Path) {
    let (mut out, item) = staged_output("result", b"abc");
    broker(root, 1 << 30)
        .install_output(caller(), &mut out, &item, false, "fixture")
        .unwrap();
}

#[test]
fn install_reuses_the_file_after_a_stop_before_the_record() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    kill_at(&root.0, "install output", "after directory sync");
    assert_eq!(counts(&root.0), [0; 3]);
    let id = blob().expected;
    let hex = id.to_hex();
    let path = root
        .0
        .join("catalog/domains/1/b3-v1/objects")
        .join(&hex[..2])
        .join(&hex);
    assert_eq!(fs::read(&path).unwrap(), b"abc");
    let mut b = broker(&root.0, 1 << 30);
    assert_eq!(b.read(caller(), id, 0..3), Err(Error::NotFound));
    let (mut out, item) = staged_output("result", b"abc");
    publication::reset_events();
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Ok(id)
    );
    publication::assert_sync_count(Path::new("after rename"), 0);
    assert_eq!(counts(&root.0), [1; 3]);
    assert_eq!(b.read(caller(), id, 0..3).unwrap(), b"abc");
}

// A second connection can take the write slot only outside a write transaction.
// Count during the store's actual hash updates, including any repeated checks.
thread_local! {
    static HASHES: std::cell::RefCell<Option<(Connection, usize, usize)>> =
        const { std::cell::RefCell::new(None) };
}
pub(in crate::store) fn hashed(bytes: usize) {
    HASHES.with_borrow_mut(|watch| {
        if let Some((db, before, during)) = watch {
            match db.execute_batch("BEGIN IMMEDIATE") {
                Ok(()) => {
                    db.execute_batch("ROLLBACK").unwrap();
                    *before += bytes;
                }
                Err(e) if e.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy) => {
                    *during += bytes;
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
}

#[test]
fn install_hashes_no_output_bytes_in_the_write_transaction() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let (mut out, item) = staged_output("result", b"abc");
    let db = catalog(&root.0);
    db.busy_timeout(std::time::Duration::ZERO).unwrap();
    HASHES.set(Some((db, 0, 0)));
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Ok(blob().expected)
    );
    let (_, outside, inside) = HASHES.take().unwrap();
    assert!(outside >= 3);
    assert_eq!(inside, 0);
}

#[test]
fn install_can_raise_but_never_lower_the_restriction() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let id = blob().expected;
    let (mut out, item) = staged_output("result", b"abc");
    for (restricted, readable) in [(false, true), (true, false), (false, false), (true, false)] {
        let mut b = broker(&root.0, 1 << 30);
        assert_eq!(
            b.install_output(caller(), &mut out, &item, restricted, "fixture"),
            Ok(id)
        );
        let answer = b.read(caller(), id, 0..3);
        if readable {
            assert_eq!(answer.unwrap(), b"abc");
        } else {
            assert_eq!(answer, Err(Error::NotFound));
        }
        assert_eq!(counts(&root.0), [1; 3]);
    }
}

#[test]
fn install_matches_quarantine_by_exact_name_and_accepts_empty_outputs() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let name = format!("{}.summary", QuarantineShard::NAME);
    let (mut out, item) = staged_output(&name, b"");
    let id = ObjectType::BLOB.id_of(b"");
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Ok(id)
    );
    assert_eq!(b.read(caller(), id, 0..0), Ok(vec![]));
    let mut missing = item;
    missing.length = None;
    assert!(
        b.install_output(caller(), &mut out, &missing, false, "fixture")
            .is_err()
    );
    assert_eq!(counts(&root.0), [1; 3]);
}

#[test]
fn install_records_the_declared_id_even_when_it_is_wrong() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let (mut out, item) = staged_output("result", b"abc");
    let wrong = NamedObject {
        object: Some(ObjectType::BLOB.id_of(b"def").as_bytes().to_vec()),
        ..item.clone()
    };
    let db = catalog(&root.0);
    let entry = |seq: i64| -> (Vec<u8>, Vec<u8>) {
        db.query_row("SELECT request,body FROM chain WHERE seq=?", [seq], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap()
    };
    assert_eq!(
        b.install_output(caller(), &mut out, &wrong, false, "fixture"),
        Err(Error::OutputMismatch)
    );
    let refused = entry(b.position().unwrap().sequence);
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Ok(blob().expected)
    );
    let done = entry(b.position().unwrap().sequence);
    assert_eq!(refused.0, done.0);
    assert_ne!(refused.1, done.1);
}

#[test]
fn install_with_another_license_cannot_restrict_the_original() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let mut b = broker(&root.0, 1 << 30);
    let (mut out, item) = staged_output("result", b"abc");
    let id = blob().expected;
    assert_eq!(
        b.install_output(caller(), &mut out, &item, false, "fixture"),
        Ok(id)
    );
    assert_eq!(
        b.install_output(caller(), &mut out, &item, true, "other"),
        Err(Error::Conflict)
    );
    assert_eq!(b.read(caller(), id, 0..3).unwrap(), b"abc");
    let license: String = catalog(&root.0)
        .query_row("SELECT license_id FROM artifact", [], |row| row.get(0))
        .unwrap();
    assert_eq!(license, "fixture");
    assert_eq!(counts(&root.0), [1; 3]);
}
