#![forbid(unsafe_code)]
// One test in this process. The worker packets are built before each measurement.
use mf_platform::supervisor::Output;
use mf_types::{ObjectIdHasher, ObjectType, RequestId};
use mf_wire::{
    Codec, Frame, JOBS, MAX_BYTES, MAX_DEPTH, MAX_PART_BYTES, Message,
    record::{Chunk, Final, NamedObject, Outcome},
};

#[global_allocator]
static MEMORY: mf_os::CountingAllocator = mf_os::CountingAllocator::new(16384);

#[test]
fn staged_many_chunks() {
    let codec = Codec::new(MAX_BYTES, MAX_DEPTH, &[JOBS]).unwrap();
    for (size, count) in [(MAX_PART_BYTES, 4), (65536, 16), (16384, 256)] {
        let mut out = Output::default();
        let length = count * size as u64;
        let mut hash = ObjectIdHasher::new(ObjectType::BLOB, length);
        let part = vec![7; size];
        for i in 0..count {
            hash.update(&part);
            let mut packet = vec![];
            codec
                .send(
                    &mut packet,
                    Frame {
                        request: RequestId::from_raw(1),
                        body: Message::Chunk(Chunk {
                            attempt: Some(1),
                            sequence: Some(i + 1),
                            offset: Some(i * size as u64),
                            name: Some("out.0".into()),
                            data: Some(part.clone()),
                        }),
                    },
                )
                .unwrap();
            let first = [65532, 32764, 4092, 65536][i as usize % 4].min(packet.len() - 4);
            let start = MEMORY.reset_peak();
            out.append(&packet[..4]);
            out.append(&packet[4..4 + first]);
            for piece in packet[4 + first..].chunks(65536) {
                out.append(piece);
            }
            let live = MEMORY.live();
            let peak = MEMORY.peak() - start;
            assert_eq!(live, start, "part {i} of size {size} still allocated");
            assert!(
                peak <= packet.len() + size,
                "part {size}, first {first}, peak {peak}"
            );
            assert!(out.refusal().is_none());
        }
        let item = NamedObject {
            name: Some("out.0".into()),
            length: Some(length),
            object: Some(hash.finish().unwrap().as_bytes().to_vec()),
        };
        let mut end = vec![];
        codec
            .send(
                &mut end,
                Frame {
                    request: RequestId::from_raw(1),
                    body: Message::Final(Final {
                        attempt: Some(1),
                        sequence: Some(count + 1),
                        outcome: Some(Outcome::Complete as i32),
                        outputs: vec![item.clone()],
                        reason: None,
                    }),
                },
            )
            .unwrap();
        out.append(&end);
        assert!(out.accepted(1));
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        measure_install(&mut out, &item);
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn measure_install(output: &mut Output, item: &NamedObject) {
    use mf_platform::{
        authority::{Actor, Call, Constraint, Factor, Permit, Policy, Right, Scope},
        broker::{Broker, Local},
        store::Config,
    };
    use mf_types::{Bytes, DomainId, ProjectId};
    use std::fs;
    let root = std::env::temp_dir().join(format!("install-memory-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let directory = |name: &str| {
        let path = root.join(name);
        fs::create_dir(&path).unwrap();
        path
    };
    let scope = Scope {
        domain: DomainId::from_raw(1),
        project: ProjectId::from_raw(2),
        incarnation: 1,
    };
    let local = Local {
        control: directory("control"),
        project: directory("project"),
        backup: directory("backup"),
        key: [42; 32],
        store_id: 1,
        generation: 1,
    };
    let config = Config::new(
        Some(30.),
        Bytes::new(item.length()),
        Bytes::new(1 << 26),
        Bytes::new(1 << 30),
        Bytes::new(1 << 20),
    )
    .unwrap();
    let mut b = Broker::create(&directory("catalog"), scope, config, local).unwrap();
    let c = Call {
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
    let factors = Factor::ALL.map(|f| (f, Constraint::Rights([Right::WriteNew].into())));
    let permit = Permit {
        policy: Policy {
            factors: factors.into(),
            extension: false,
            campaign: false,
            revision: 1,
        },
        parent: None,
        objects: None,
        expires: 100,
        quota: item.length(),
    };
    b.grant(c, permit).unwrap();

    let start = MEMORY.reset_peak();
    let id = b.install_output(c, output, item, false, "fixture").unwrap();
    let peak = MEMORY.peak() - start;
    assert_eq!(id.as_bytes().as_slice(), item.object());
    // The store uses one fixed stack buffer. A second copy on the heap would
    // reach at least the smallest worker part measured here.
    assert_eq!(peak, 0, "install allocated {peak} bytes");
    drop(b);
    fs::remove_dir_all(root).unwrap();
}
