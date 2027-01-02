use crate::handlers::data::{PublicationError, install_validation};
use mf_platform::{broker, supervisor::Output};
use mf_types::{
    ObjectId, ObjectType, RequestId,
    records::{Quarantine, QuarantineShard, ValidationReport},
};
use mf_wire::{
    Codec, Frame, Message,
    record::{Chunk, Final, NamedObject, Outcome},
};

const REPORT: &str = ValidationReport::NAME;
const QUARANTINE: &str = QuarantineShard::NAME;
fn blob(value: &[u8]) -> ObjectId {
    ObjectType::BLOB.id_of(value)
}
pub(super) fn staged(parts: &[(&str, &[u8])]) -> Output {
    let codec = Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS]).unwrap();
    let mut out = Output::default();
    let mut send = |body| {
        let mut bytes = vec![];
        codec
            .send(
                &mut bytes,
                Frame {
                    request: RequestId::from_raw(1),
                    body,
                },
            )
            .unwrap();
        out.append(&bytes);
    };
    let mut outputs = vec![];
    for (i, &(name, bytes)) in parts.iter().enumerate() {
        send(Message::Chunk(Chunk {
            attempt: Some(1),
            sequence: Some(i as u64 + 1),
            name: Some(name.into()),
            offset: Some(0),
            data: Some(bytes.to_vec()),
        }));
        outputs.push(NamedObject {
            name: Some(name.into()),
            length: Some(bytes.len() as u64),
            object: Some(blob(bytes).as_bytes().to_vec()),
        });
    }
    send(Message::Final(Final {
        attempt: Some(1),
        sequence: Some(outputs.len() as u64 + 1),
        outcome: Some(Outcome::Complete as i32),
        outputs,
        reason: None,
    }));
    assert!(out.accepted(1));
    out
}
#[test]
fn verify_all_validation_ids_before_install_and_restrict_quarantine() {
    let mut validation = super::report();
    validation.report = *blob(b"counts").as_bytes();
    validation.quarantine = Some(Quarantine {
        shard: *blob(b"private").as_bytes(),
    });
    let report = (REPORT, b"counts".as_slice());
    let raw = (QUARANTINE, b"private".as_slice());
    for (attempt, parts) in [
        (2, vec![report, raw]),
        (1, vec![report]),
        (1, vec![report, ("alias", raw.1)]),
        (1, vec![report, (QUARANTINE, b"other")]),
        (1, vec![(REPORT, b"other"), raw]),
        (1, vec![report, raw, ("extra", raw.1)]),
    ] {
        let mut output = staged(&parts);
        assert_eq!(
            install_validation(&mut output, attempt, &validation, |_, _, _| panic!()),
            Err(PublicationError::Evidence)
        );
    }
    let mut output = staged(&[raw, report]);
    let mut checked = vec![];
    install_validation(&mut output, 1, &validation, |out, item, restricted| {
        use std::io::Read;
        let name = item.name();
        let (id, mut reader) = out.staged(name).unwrap();
        assert_eq!(id.as_bytes(), item.object());
        let mut bytes = vec![];
        reader.read_to_end(&mut bytes).unwrap();
        assert_eq!(id, blob(&bytes));
        checked.push((name.to_owned(), restricted, bytes));
        Ok(id)
    })
    .unwrap();
    assert_eq!(
        checked,
        [
            (REPORT.into(), false, report.1.to_vec()),
            (QUARANTINE.into(), true, raw.1.to_vec())
        ]
    );
    assert_eq!(
        install_validation(&mut output, 1, &validation, |_, _, _| Err(
            broker::Error::Unavailable
        )),
        Err(PublicationError::Broker(broker::Error::Unavailable))
    );
    assert_eq!(
        install_validation(&mut output, 1, &validation, |_, _, _| Ok(blob(b"wrong"))),
        Err(PublicationError::WrongObject)
    );
    validation.quarantined = 0;
    validation.quarantine = None;
    let mut clean = staged(&[report]);
    install_validation(&mut clean, 1, &validation, |out, item, restricted| {
        let (id, _) = out.staged(item.name()).unwrap();
        assert_eq!(item.name(), REPORT);
        assert_eq!(id.as_bytes(), item.object());
        assert!(!restricted);
        Ok(id)
    })
    .unwrap();
}

// The local catalog is supported on the same systems as the store checks.
#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(super) mod live;

#[test]
fn the_report_cannot_name_the_same_file_as_quarantine() {
    let mut v = super::report();
    v.report = *blob(b"private").as_bytes();
    v.quarantine = Some(Quarantine { shard: v.report });
    let mut out = staged(&[(REPORT, b"private"), (QUARANTINE, b"private")]);
    let mut calls = 0;
    let result = install_validation(&mut out, 1, &v, |_, _, _| {
        calls += 1;
        Ok(blob(b"private"))
    });
    assert_eq!(calls, 0);
    assert_eq!(result, Err(PublicationError::Evidence));
}
