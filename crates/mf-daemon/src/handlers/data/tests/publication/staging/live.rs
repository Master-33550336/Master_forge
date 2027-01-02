use super::*;
use mf_platform::{
    authority::{Actor, Call, Constraint, Factor, Permit, Policy, Right, Scope},
    broker::{Broker, Local},
    store::Config,
};
use mf_types::records::Validation;
use mf_types::{
    Bytes, DomainId, ProjectId,
    records::{Disposition, QuarantineRow},
};
use std::path::PathBuf;

pub(in super::super) struct Directory(PathBuf);
impl Drop for Directory {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

pub(in super::super) fn store(name: &str) -> (Directory, Broker, Call) {
    let root = std::env::temp_dir().join(format!("mf-validation-{name}-{}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let dir = Directory(root);
    let sub = |name: &str| {
        let path = dir.0.join(name);
        std::fs::create_dir(&path).unwrap();
        path
    };
    let mut broker = Broker::create(
        &sub("catalog"),
        Scope {
            domain: DomainId::from_raw(1),
            project: ProjectId::from_raw(1),
            incarnation: 1,
        },
        Config::new(
            Some(30.),
            Bytes::new(1 << 30),
            Bytes::new(1 << 20),
            Bytes::new(1 << 30),
            Bytes::new(1 << 20),
        )
        .unwrap(),
        Local {
            control: sub("control"),
            project: sub("project"),
            backup: sub("backup"),
            key: [0x17; 32],
            store_id: 1,
            generation: 1,
        },
    )
    .unwrap();
    let call = Call {
        actor: Actor {
            principal: 1,
            session: 1,
            audience: 1,
            purpose: 1,
            recipient: 1,
            attempt: 1,
        },
        grant: 1,
        now: 1,
    };
    broker
        .grant(
            call,
            Permit {
                policy: Policy {
                    factors: Factor::ALL
                        .into_iter()
                        .map(|f| (f, Constraint::Rights([Right::Read, Right::WriteNew].into())))
                        .collect(),
                    extension: false,
                    campaign: false,
                    revision: 1,
                },
                expires: 2,
                parent: None,
                objects: None,
                quota: 1 << 20,
            },
        )
        .unwrap();
    (dir, broker, call)
}

// The caller owns the grant. Give the handler only the install operation.
fn install(
    broker: &mut Broker,
    call: Call,
    output: &mut Output,
    validation: &Validation,
    license: &str,
) -> Result<(), PublicationError> {
    install_validation(
        output,
        call.actor.attempt,
        validation,
        |out, item, restricted| broker.install_output(call, out, item, restricted, license),
    )
}

#[test]
fn install_checked_reports_and_keep_quarantined_rows_private_on_retry() {
    let (_dir, mut broker, call) = store("report");
    let (_, manifest) = super::super::example();
    let report = super::super::evidence(&manifest);
    let private = QuarantineShard {
        rows: vec![QuarantineRow {
            occurrence: super::super::occurrence(5),
            raw_start: 10,
            raw_end: 12,
            raw: Box::new([255, 10]),
            reason: "invalid_layout".into(),
            disposition: Disposition::Quarantined,
        }],
    }
    .encode(4096, 16)
    .unwrap();
    let mut validation = manifest.validation;
    validation.quarantine = Some(Quarantine {
        shard: *blob(&private).as_bytes(),
    });
    let mut output = staged(&[(QUARANTINE, &private), (REPORT, &report)]);
    let position = broker.position().unwrap().sequence;
    let mut wrong = validation.clone();
    wrong.quarantine.as_mut().unwrap().shard[0] ^= 1;
    assert_eq!(
        install(&mut broker, call, &mut output, &wrong, "fixture"),
        Err(PublicationError::Evidence)
    );
    let mut stale = call;
    stale.actor.attempt += 1;
    assert_eq!(
        install(&mut broker, stale, &mut output, &validation, "fixture"),
        Err(PublicationError::Evidence)
    );
    assert_eq!(broker.position().unwrap().sequence, position);
    assert_eq!(
        install(&mut broker, call, &mut output, &validation, " "),
        Err(PublicationError::Broker(broker::Error::InvalidLicense))
    );
    for _ in 0..2 {
        install(&mut broker, call, &mut output, &validation, "fixture").unwrap();
        assert_eq!(
            broker
                .read(call, blob(&report), 0..report.len() as u64)
                .unwrap(),
            report
        );
        assert_eq!(
            broker.read(call, blob(&private), 0..1),
            Err(broker::Error::NotFound)
        );
    }
    broker.revoke(call.grant).unwrap();
    assert_eq!(
        install(&mut broker, call, &mut output, &validation, "fixture"),
        Err(PublicationError::Broker(broker::Error::NotFound))
    );
}
