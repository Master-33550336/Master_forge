//! Reuse the independent cuts, substituting real files for their reference IDs.
use mf_data::shards::{Accepted, ShardError, write_shards};
use mf_types::{ObjectType, Reason, records::*};
use parquet::{
    file::reader::{FileReader, SerializedFileReader},
    record::RowAccessor,
};
use serde_json::Value;

fn bytes(v: &Value) -> Vec<u8> {
    let text = v.as_str().unwrap().trim_start_matches("0x");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn decode_fragments(file: Vec<u8>) -> Vec<Vec<u8>> {
    SerializedFileReader::new(bytes::Bytes::from(file))
        .unwrap()
        .get_row_iter(None)
        .unwrap()
        .map(|r| r.unwrap().get_bytes(0).unwrap().data().to_vec())
        .collect()
}

#[test]
fn independent_plans_produce_the_same_spans_and_complete_payloads() {
    let mut cases = 0;
    for line in
        include_str!("../../../schemas/contracts/vectors/shard-plan-admission.jsonl").lines()
    {
        let v: Value = serde_json::from_str(line).unwrap();
        if v["check"] != "shard_plan" || v["disposition"] != "Accepted" {
            continue;
        }
        let name = &v["case"];
        let input = &v["inputs"];
        let spec = ManifestSpec::decode(&bytes(&input["spec_hex"]), 1 << 20, 32).unwrap();
        let mut manifest =
            DataManifest::decode(&bytes(&input["manifest_hex"]), 1 << 20, 32).unwrap();
        let schema =
            OrderedSchema::decode(&bytes(&input["ordered_schema_hex"]), 1 << 20, 32).unwrap();
        let width = match spec.shard_plan.representation {
            Representation::U16 => 2,
            Representation::U32 => 4,
            Representation::Parquet => 1,
        };
        let rows = input["rows"].as_array().unwrap();
        let mut sequence = 0u8..;
        let data: Vec<_> = rows
            .iter()
            .map(|r| {
                sequence
                    .by_ref()
                    .take(r["length"].as_u64().unwrap() as usize * width)
                    .collect::<Vec<_>>()
            })
            .collect();
        let accepted: Vec<_> = rows
            .iter()
            .zip(&data)
            .map(|(row, payload)| {
                let o = &row["occurrence"];
                Accepted {
                    occurrence: Occurrence {
                        revision: bytes(&o["revision"]).try_into().unwrap(),
                        split: o["split"].as_str().unwrap().to_owned(),
                        ordinal: o["ordinal"].as_u64().unwrap(),
                    },
                    raw: row["raw_start"].as_u64().unwrap()..row["raw_end"].as_u64().unwrap(),
                    payload,
                }
            })
            .collect();
        let mut outputs = Vec::new();
        write_shards(
            &spec.shard_plan,
            &schema.kind,
            &accepted,
            1 << 20,
            |shard, file| {
                assert_eq!(shard.content, *ObjectType::BLOB.id_of(&file).as_bytes());
                outputs.push((shard, file));
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(outputs.len(), manifest.shards.len(), "{name}");
        let mut read = Vec::new();
        for ((actual, file), example) in outputs.into_iter().zip(&mut manifest.shards) {
            example.content = actual.content;
            assert_eq!(actual, *example, "{name}");
            if actual.representation == Representation::Parquet {
                let fragments = decode_fragments(file);
                assert!(
                    fragments
                        .iter()
                        .map(|r| r.len() as u64)
                        .eq(actual.spans.iter().map(|s| s.length))
                );
                read.extend(fragments.concat());
            } else {
                assert_eq!(file.len(), actual.elements as usize * width);
                read.extend(file);
            }
        }
        assert_eq!(read, data.concat(), "{name}");
        manifest
            .check_shards(
                &spec,
                &schema.kind,
                accepted.iter().map(|r| AcceptedRow {
                    occurrence: &r.occurrence,
                    raw_start: r.raw.start,
                    raw_end: r.raw.end,
                    elements: (r.payload.len() / width) as u64,
                }),
            )
            .unwrap();
        cases += 1;
    }
    assert_eq!(cases, 9);
}

#[test]
fn refuse_the_wrong_token_layout_and_incomplete_words_before_emission() {
    let plan = ShardPlan {
        representation: Representation::U16,
        max_elements: 1,
        parquet_profile: None,
    };
    let numeric = |dtype: &str| {
        SchemaKind::Numeric(Box::new(NumericLayout {
            dtype: dtype.into(),
            shape: vec![2],
        }))
    };
    let check = |kind: SchemaKind, payload: &[u8]| {
        let row = Accepted {
            occurrence: Occurrence {
                revision: [3; 32],
                split: "train".into(),
                ordinal: 0,
            },
            raw: 0..payload.len() as u64,
            payload,
        };
        write_shards(&plan, &kind, &[row], 4096, |_, _| {
            panic!("unexpected shard")
        })
    };
    assert_eq!(
        check(SchemaKind::Text, b"ab"),
        Err(ShardError::Contract(Reason::RecordNeedsParquet))
    );
    assert_eq!(
        check(numeric("u32"), &[0; 8]),
        Err(ShardError::Contract(Reason::TokenDtypeMismatch))
    );
    for payload in [&[0; 3][..], &[0; 2], &[0; 6]] {
        assert_eq!(
            check(numeric("u16"), payload),
            Err(ShardError::Contract(Reason::TokenCountMismatch))
        );
    }
}

#[test]
fn a_failed_sink_stops_before_another_shard() {
    let plan = ShardPlan {
        representation: Representation::Parquet,
        max_elements: 1,
        parquet_profile: Some(ParquetProfile::id_v1().unwrap()),
    };
    let row = Accepted {
        occurrence: Occurrence {
            revision: [3; 32],
            split: "train".into(),
            ordinal: 0,
        },
        raw: 0..3,
        payload: b"abc",
    };
    let mut calls = 0;
    assert_eq!(
        write_shards(&plan, &SchemaKind::Text, &[row], 4096, |_, _| {
            calls += 1;
            Err(ShardError::Write)
        }),
        Err(ShardError::Write)
    );
    assert_eq!(calls, 1);
}

#[test]
fn refuse_invalid_raw_ranges_and_bound_both_empty_spans_and_token_files() {
    let plan = ShardPlan {
        representation: Representation::U32,
        max_elements: u64::MAX,
        parquet_profile: None,
    };
    let check = |shape, rows: &[Accepted<'_>], limit| {
        let kind = SchemaKind::Numeric(Box::new(NumericLayout {
            dtype: "u32".into(),
            shape,
        }));
        write_shards(&plan, &kind, rows, limit, |_, _| panic!("unexpected shard"))
    };
    let mut row = Accepted {
        occurrence: Occurrence {
            revision: [3; 32],
            split: "train".into(),
            ordinal: 0,
        },
        raw: 0..0,
        payload: &[],
    };
    row.raw.start = 1;
    assert_eq!(
        check(vec![0], std::slice::from_ref(&row), 4096),
        Err(ShardError::Contract(Reason::WrongRawRange))
    );
    row.raw.start = 0;
    assert_eq!(
        check(vec![0], std::slice::from_ref(&row), 0),
        Err(ShardError::Limit)
    );
    assert_eq!(
        check(vec![u64::MAX], std::slice::from_ref(&row), 4096),
        Err(ShardError::Contract(Reason::TokenCountMismatch))
    );
    row.payload = &[0; 4096];
    row.raw.end = 4096;
    assert_eq!(check(vec![1024], &[row], 4095), Err(ShardError::Limit));
}

#[test]
fn shard_budget_counts_reserved_capacity_and_live_token_bytes() {
    let plan = ShardPlan {
        representation: Representation::U16,
        max_elements: 1,
        parquet_profile: None,
    };
    let kind = SchemaKind::Numeric(Box::new(NumericLayout {
        dtype: "u16".into(),
        shape: vec![1],
    }));
    let row = Accepted {
        occurrence: Occurrence {
            revision: [1; 32],
            split: "train".into(),
            ordinal: 0,
        },
        raw: 0..2,
        payload: &[2, 0],
    };
    let metadata = size_of::<RecordSpan>() + size_of::<&[u8]>() + row.occurrence.split.len();
    for limit in [metadata, metadata + 1] {
        assert_eq!(
            write_shards(
                &plan,
                &kind,
                std::slice::from_ref(&row),
                limit,
                |_, _| panic!("over budget")
            ),
            Err(ShardError::Limit)
        );
    }
    let mut calls = 0;
    write_shards(&plan, &kind, &[row], metadata + 2, |shard, file| {
        calls += 1;
        assert_eq!(shard.spans.capacity(), 1);
        assert_eq!(file, [2, 0]);
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 1);
}
