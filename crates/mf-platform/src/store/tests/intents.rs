use super::*;
use crate::broker::Broker;
use mf_types::{Amount, Intent};
use room::{broker, caller, granted};

pub(super) fn intent() -> Intent {
    Intent {
        project: PROJECT,
        request: RequestId::from_raw(51),
        if_match: RevisionId::from_raw(0),
        object: blob().expected,
        amount: Amount::Bytes(Bytes::new(3)),
    }
}
pub(super) fn stage(b: &mut Broker) {
    b.stage_intent(caller(), b"abc", RevisionType::Report, "fixture")
        .unwrap();
}
pub(super) fn child(root: &Path, action: &str) {
    let mut b = broker(root, 1 << 30);
    if action == "stage intent" {
        stage(&mut b)
    } else {
        b.commit_intent(caller(), &intent()).unwrap();
    }
}
fn count(root: &Path, table: &str) -> i64 {
    let db = rusqlite::Connection::open(root.join("catalog/catalog.sqlite")).unwrap();
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}
#[test]
fn killed_commit_has_one_durable_boundary() {
    require_local_store!();
    for (point, committed, pending) in [
        ("row probe", false, false),
        ("before settlement", false, true),
        ("before position", true, true),
        ("after position", true, false),
    ] {
        let root = Fixture::new();
        granted(&root.0);
        stage(&mut broker(&root.0, 1 << 30));
        kill_at(&root.0, "intent", point);
        for table in ["head", "event", "outbox", "revision", "receipt"] {
            assert_eq!(
                count(&root.0, table),
                i64::from(committed),
                "{point}: {table}"
            );
        }
        let before = count(&root.0, "chain");
        let b = broker(&root.0, 1 << 30);
        if pending {
            assert_eq!(b.recorded::<()>(before), Ok(Ok(())), "{point}");
        }
        assert_eq!(count(&root.0, "chain"), before + i64::from(pending));
        let answer = b.receipt_of(caller(), PROJECT, intent().request);
        if committed {
            let raw = answer.unwrap().unwrap();
            let receipt = mf_types::Receipt::read(&raw).unwrap();
            assert_eq!(receipt.object(), blob().expected);
            assert_eq!(receipt.revision().raw(), 1);
        } else {
            assert_eq!(answer, Ok(None));
        }
    }
}
#[test]
fn killed_first_legacy_write_rolls_back_project() {
    require_local_store!();
    let root = Fixture::new();
    broker(&root.0, 1 << 30).legacy_fixture();
    granted(&root.0);
    assert_eq!(count(&root.0, "project"), 0);
    kill_at(&root.0, "stage intent", "before settlement");
    for table in ["project", "pin", "object", "artifact"] {
        assert_eq!(count(&root.0, table), 0, "{table}");
    }
}

#[test]
fn expired_cursor_resyncs_at_the_retained_boundary() {
    require_local_store!();
    let root = Fixture::new();
    granted(&root.0);
    let b = broker(&root.0, 1 << 30);
    b.retained_fixture();
    use crate::broker::Events;
    assert_eq!(
        b.events(caller(), PROJECT, 1, 0, 1),
        Ok(Events::Resync { incarnation: 1 })
    );
    assert_eq!(
        b.events(caller(), PROJECT, 1, 0, 0),
        Ok(Events::Resync { incarnation: 1 })
    );
    let Events::Page { watermark, items } = b.events(caller(), PROJECT, 1, 8, 1).unwrap() else {
        panic!()
    };
    assert_eq!((watermark, items.len()), (9, 1));
    assert_eq!((items[0].seq, items[0].origin_seq), (9, 1));
}
