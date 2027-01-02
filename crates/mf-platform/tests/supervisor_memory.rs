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
                        outputs: vec![NamedObject {
                            name: Some("out.0".into()),
                            length: Some(length),
                            object: Some(hash.finish().unwrap().as_bytes().to_vec()),
                        }],
                        reason: None,
                    }),
                },
            )
            .unwrap();
        out.append(&end);
        assert!(out.accepted(1));
    }
}
