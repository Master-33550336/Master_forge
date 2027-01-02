use super::*;

const HEX_NAME: usize = 64;
const SLOT: usize = size_of::<(String, Vec<u8>)>();

fn one_span() -> Vec<RecordSpan> {
    let mut split = String::with_capacity(16);
    split.push_str("train");
    let mut spans = Vec::with_capacity(2);
    spans.push(RecordSpan {
        occurrence: Occurrence {
            revision: [1; 32],
            split,
            ordinal: 0,
        },
        raw_start: 0,
        raw_end: 1,
        record_offset: 0,
        shard_offset: 0,
        length: 1,
    });
    spans
}

// Reserve the list slots separately so a short budget can only fail
// on the charge under test. Spare capacity counts as live storage.
fn check_shard(spans: bool, file_capacity: usize, repeat: bool) {
    let span_bytes = if spans {
        2 * size_of::<RecordSpan>() + 16
    } else {
        0
    };
    let needed = span_bytes + file_capacity + HEX_NAME;
    for free in [needed - 1, needed] {
        let mut file = Vec::with_capacity(file_capacity);
        if file_capacity != 0 {
            file.push(7);
        }
        let id = ObjectType::BLOB.id_of(&file);
        let shard = Shard {
            content: *id.as_bytes(),
            representation: Representation::Parquet,
            elements: file.len() as u64,
            spans: if spans { one_span() } else { vec![] },
        };
        let mut answer = Answer::default();
        answer.blobs.reserve_exact(1);
        if repeat {
            answer.blobs.push((id.to_hex(), file.clone()));
        }
        let mut shards = Vec::with_capacity(1);
        let mut out = Outputs {
            answer: &mut answer,
            free,
            depth: 32,
        };
        let result = out.retain_shard(&mut shards, shard, file);
        if free < needed {
            assert_eq!(result, Err(ShardError::Limit));
            assert!(shards.is_empty());
            assert_eq!(answer.blobs.len(), usize::from(repeat));
        } else {
            result.unwrap();
            assert_eq!(out.free, if repeat { free - span_bytes } else { 0 });
            assert_eq!(shards.len(), 1);
            assert_eq!(answer.blobs.len(), 1);
            assert_eq!(answer.blobs[0].0, id.to_hex());
        }
    }
}

#[test]
fn charge_the_hex_name_even_for_an_empty_file() {
    check_shard(false, 0, false);
}

#[test]
fn charge_the_entire_file_capacity() {
    check_shard(false, 256, false);
}

#[test]
fn charge_the_span_list_and_split_capacity() {
    check_shard(true, 256, false);
}

#[test]
fn charge_a_repeated_file_and_name_until_lookup_then_refund_both() {
    check_shard(true, 256, true);
}

fn check_named(name: &str) {
    for capacity in [0, 128] {
        for reserved in [true, false] {
            let needed = capacity + name.len() + if reserved { 0 } else { SLOT };
            for mut free in [needed - 1, needed] {
                let mut answer = Answer::default();
                if reserved {
                    answer.blobs.reserve_exact(1);
                }
                let mut bytes = Vec::with_capacity(capacity);
                if capacity != 0 {
                    bytes.push(1);
                }
                let short = free < needed;
                let result = stage_named(&mut answer, &mut free, name, bytes);
                if short {
                    let expected = if reserved {
                        Error::Limit.to_string()
                    } else {
                        ShardError::Limit.to_string()
                    };
                    assert_eq!(result, Err(expected));
                    assert!(answer.blobs.is_empty());
                    assert_eq!(answer.blobs.capacity(), usize::from(reserved));
                } else {
                    result.unwrap();
                    assert_eq!(free, 0);
                    assert_eq!(answer.blobs.len(), 1);
                    assert_eq!(answer.blobs[0].0, name);
                    assert_eq!(answer.blobs[0].1.capacity(), capacity);
                }
            }
        }
    }
}

#[test]
fn charge_the_validation_report_name_bytes_and_slot() {
    check_named(ValidationReport::NAME);
}

#[test]
fn charge_the_quarantine_name_bytes_and_slot() {
    check_named(QuarantineShard::NAME);
}
