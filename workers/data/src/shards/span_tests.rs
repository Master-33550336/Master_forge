//! Bind each independent span example to an actual file, including the
//! deliberately short nonfinal row group. No file metadata is trusted.
use super::{Accepted, check_parquet_spans, write_groups};
use mf_types::{
    ObjectType,
    records::{Occurrence, ParquetProfile, RecordSpan, Representation, Shard},
};
use serde_json::Value;

fn bytes(v: &Value) -> Vec<u8> {
    let hex = v.as_str().unwrap().trim_start_matches("0x");
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn occurrence(v: &Value) -> Occurrence {
    let o = &v["occurrence"];
    Occurrence {
        revision: bytes(&o["revision"]).try_into().unwrap(),
        split: o["split"].as_str().unwrap().into(),
        ordinal: o["ordinal"].as_u64().unwrap(),
    }
}

fn shard(v: &Value) -> Shard {
    let mut spans = vec![];
    let mut fragments = vec![];
    let mut sizes = vec![];
    for group in v["groups"].as_array().unwrap() {
        let values = group["fragment_hex"].as_array().unwrap();
        sizes.push(values.len());
        fragments.extend(values.iter().map(bytes));
        for s in group["spans"].as_array().unwrap() {
            spans.push(RecordSpan {
                occurrence: occurrence(s),
                raw_start: s["raw_start"].as_u64().unwrap(),
                raw_end: s["raw_end"].as_u64().unwrap(),
                record_offset: s["record_offset"].as_u64().unwrap(),
                shard_offset: s["shard_offset"].as_u64().unwrap(),
                length: s["length"].as_u64().unwrap(),
            });
        }
    }
    let refs: Vec<_> = fragments.iter().map(Vec::as_slice).collect();
    let mut rest = refs.as_slice();
    let groups = sizes.into_iter().map(|n| rest.split_off(..n).unwrap());
    let file = write_groups(groups, 1 << 20).unwrap();
    Shard {
        representation: Representation::Parquet,
        content: *ObjectType::BLOB.id_of(&file).as_bytes(),
        elements: v["elements"].as_u64().unwrap(),
        spans,
    }
}

#[test]
fn complete_span_coverage_and_exact_file_contents() {
    let profile = include_str!("../../../../schemas/contracts/vectors/positive.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .find(|v| v["id"] == "ParquetProfile.0")
        .unwrap();
    let profile = ParquetProfile::decode(&bytes(&profile["hex"]), 4096, 8).unwrap();
    let mut counts = (0, 0);
    for line in include_str!("../../../../schemas/contracts/vectors/shard-admission.jsonl").lines()
    {
        let v: Value = serde_json::from_str(line).unwrap();
        let i = &v["inputs"];
        let files = match v["check"].as_str().unwrap() {
            "parquet" => &v["expected"]["shards"],
            "validate_spans" => &i["shards"],
            _ => continue,
        };
        let records = i["records"].as_array().unwrap();
        let normalized: Vec<_> = records
            .iter()
            .map(|r| bytes(&r["normalized_hex"]))
            .collect();
        let accepted: Vec<_> = records
            .iter()
            .zip(&normalized)
            .map(|(r, payload)| Accepted {
                occurrence: occurrence(r),
                raw: r["raw_start"].as_u64().unwrap()..r["raw_end"].as_u64().unwrap(),
                payload,
            })
            .collect();
        let mut shards: Vec<_> = files.as_array().unwrap().iter().map(shard).collect();
        let check = |files: &[Shard]| check_parquet_spans(&profile, &accepted, files, 1 << 20);
        let ok = v["disposition"] == "Accepted";
        assert_eq!(check(&shards).is_ok(), ok, "{}", v["case"]);
        if ok {
            counts.0 += 1;
            assert!(check(&shards[..shards.len() - 1]).is_err());
            let mut repeated = shards.clone();
            repeated.extend_from_slice(&shards);
            assert!(check(&repeated).is_err());
            shards[0].representation = Representation::U16;
            assert!(check(&shards).is_err());
            shards[0].representation = Representation::Parquet;
            shards[0].content[0] ^= 1;
            assert!(check(&shards).is_err());
        } else {
            counts.1 += 1;
        }
    }
    assert_eq!(counts, (2, 12));
}

#[test]
fn short_fragments_share_one_exact_group_payload() {
    let mut separate = Vec::new();
    for n in 1..=7 {
        let row = &b"abcdefg"[..n];
        let rows = vec![row; super::GROUP];
        let values = super::group_values(&rows).unwrap();
        assert_eq!(values.len(), super::GROUP);
        assert!(values.iter().all(|v| v.data() == row));
        let base = values[0].data().as_ptr();
        if !values
            .iter()
            .enumerate()
            .all(|(i, v)| v.data().as_ptr() == base.wrapping_add(i * n))
        {
            separate.push(n);
        }
    }
    assert!(
        separate.is_empty(),
        "separate copies at widths {separate:?}"
    );
}
