//! Agreement on synthetic preimages, decoded fragments and span units.
//! These checks do not read Parquet files or authorize a manifest.
mod plan;

use super::*;
use crate::ObjectType;
use serde_json::Value as Json;
use std::collections::BTreeSet;

const DEPTH: usize = 8;
const LIMIT: usize = 1 << 20;

fn list(v: &Json) -> &[Json] {
    v.as_array().unwrap()
}

fn n(v: &Json) -> u64 {
    v.as_u64().unwrap()
}

fn bytes(v: &Json) -> Vec<u8> {
    let s = v.as_str().unwrap();
    let s = s.strip_prefix("0x").unwrap_or(s);
    assert!(s.is_ascii() && s.len().is_multiple_of(2));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn blob(raw: &[u8]) -> [u8; 32] {
    *ObjectType::BLOB.id_of(raw).as_bytes()
}

fn occurrence(row: &Json) -> Occurrence {
    let o = &row["occurrence"];
    Occurrence {
        revision: bytes(&o["revision"]).try_into().unwrap(),
        split: o["split"].as_str().unwrap().into(),
        ordinal: n(&o["ordinal"]),
    }
}

fn span(row: &Json) -> RecordSpan {
    RecordSpan {
        occurrence: occurrence(row),
        raw_start: n(&row["raw_start"]),
        raw_end: n(&row["raw_end"]),
        record_offset: n(&row["record_offset"]),
        shard_offset: n(&row["shard_offset"]),
        length: n(&row["length"]),
    }
}

fn component(i: &Json, e: &Json) -> [u8; 32] {
    let value = ComponentPopulation {
        population: list(&i["entries"])
            .iter()
            .map(|r| PopulationEntry {
                manifest: bytes(&r["manifest"]).try_into().unwrap(),
                occurrence: occurrence(r),
                start: n(&r["start"]),
            })
            .collect(),
        index_table: i
            .get("indices")
            .map(|v| list(v).iter().map(n).collect())
            .unwrap_or_default(),
    };
    let raw = value.encode(LIMIT, DEPTH).unwrap();
    assert_eq!(raw.population, bytes(&e["population_hex"]));
    assert_eq!(blob(&raw.population).as_slice(), bytes(&e["population_id"]));
    assert_eq!(
        ComponentPopulation::decode(&raw.population, &raw.index_table, LIMIT, DEPTH),
        Ok(value)
    );
    if i.get("indices").is_some() {
        assert_eq!(raw.index_table, bytes(&e["table_hex"]));
        assert_eq!(blob(&raw.index_table).as_slice(), bytes(&e["table_id"]));
        assert_eq!(raw.component, bytes(&e["component_hex"]));
        assert_eq!(
            raw.identity().as_bytes().as_slice(),
            bytes(&e["component_id"])
        );
    }
    *raw.identity().as_bytes()
}

fn whole_records(i: &Json) -> bool {
    let manifest = bytes(&i["manifest"]).try_into().unwrap();
    let actual = Vec::<PopulationEntry>::read(&bytes(&i["population_hex"]), DEPTH).unwrap();
    actual.into_iter().eq(list(&i["order"])
        .iter()
        .filter(|r| r["disposition"] == "Accepted")
        .map(|r| PopulationEntry {
            manifest,
            occurrence: occurrence(r),
            start: 0,
        }))
}

fn table(i: &Json, e: &Json) -> &'static str {
    let raw = bytes(&i["table_hex"]);
    let indices = Vec::<u64>::read(&raw, DEPTH).unwrap();
    assert!(
        indices
            .iter()
            .copied()
            .eq(list(&i["indices"]).iter().map(n))
    );
    assert_eq!(encode(&indices, LIMIT, DEPTH).unwrap(), raw);
    assert_eq!(blob(&raw).as_slice(), bytes(&e["table_id"]));
    match ComponentPopulation::check_indices(&indices, n(&i["population_size"])) {
        Err(ShardError::IndexOutsidePopulation) => "IndexOutsidePopulation",
        Err(ShardError::IndexOutOfOrder) => "IndexOutOfOrder",
        Err(error) => panic!("{error}"),
        Ok(()) if indices.is_empty() && n(&i["weight"]) != 0 => "Refused",
        Ok(()) => "Accepted",
    }
}

fn malformed(i: &Json, e: &Json) {
    let raw = bytes(&i["hex"]);
    let reason = match i["type"].as_str().unwrap() {
        "*PopulationEntry" => Vec::<PopulationEntry>::read(&raw, DEPTH).unwrap_err(),
        "*u64" => Vec::<u64>::read(&raw, DEPTH).unwrap_err(),
        "ComponentIds" => ComponentIds::read(&raw, DEPTH).unwrap_err(),
        other => panic!("{other}"),
    };
    assert_eq!(
        e["reason"],
        match reason {
            Reason::Count => "field count",
            Reason::Malformed => "width",
            Reason::Surplus => "trailing byte",
            other => panic!("{other}"),
        }
    );
}

fn group_rows() -> u64 {
    std::str::from_utf8(ParquetGroupRows::BYTES)
        .unwrap()
        .parse()
        .unwrap()
}

// Advance only by actual decoded bytes. Reconstruct each row exactly once,
// including its empty value, even across shard boundaries.
fn fragments(i: &Json, shards: &Json) -> bool {
    let rows = list(&i["records"]);
    if let Some(source) = i.get("source_hex") {
        let source = bytes(source);
        let mut start = 0;
        for record in rows {
            assert_eq!(start, n(&record["raw_start"]) as usize);
            let end = n(&record["raw_end"]) as usize;
            let raw = &source[start..end];
            let payload = raw
                .strip_suffix(b"\r\n")
                .or_else(|| raw.strip_suffix(b"\n"))
                .unwrap_or(raw);
            assert_eq!(payload, bytes(&record["normalized_hex"]));
            start = end;
        }
        assert_eq!(start, source.len());
        assert_eq!(list(shards).len(), list(&i["lengths_by_shard"]).len());
    }
    let limit = group_rows();
    let mut row = 0;
    let mut offset = 0;
    for (k, shard) in list(shards).iter().enumerate() {
        let mut total = 0;
        let mut lengths = Vec::new();
        let groups = list(&shard["groups"]);
        for (index, group) in groups.iter().enumerate() {
            let values = list(&group["fragment_hex"]);
            let spans = list(&group["spans"]);
            let count = spans.len() as u64;
            if count == 0 || count > limit || (index + 1 < groups.len() && count != limit) {
                return false;
            }
            if spans.len() != values.len() {
                return false;
            }
            for (s, v) in spans.iter().zip(values) {
                let Some(record) = rows.get(row) else {
                    return false;
                };
                let value = bytes(v);
                let payload = bytes(&record["normalized_hex"]);
                let expected = RecordSpan {
                    occurrence: occurrence(record),
                    raw_start: n(&record["raw_start"]),
                    raw_end: n(&record["raw_end"]),
                    record_offset: offset as u64,
                    shard_offset: total,
                    length: value.len() as u64,
                };
                if span(s) != expected
                    || !payload[offset..].starts_with(&value)
                    || (value.is_empty() && !payload.is_empty())
                {
                    return false;
                }
                lengths.push(expected.length);
                total += expected.length;
                offset += value.len();
                if offset == payload.len() {
                    row += 1;
                    offset = 0;
                }
            }
        }
        if total != n(&shard["elements"]) {
            return false;
        }
        if let Some(expected) = i.get("lengths_by_shard") {
            assert!(lengths.into_iter().eq(list(&expected[k]).iter().map(n)));
        }
    }
    row == rows.len()
}

fn groups(i: &Json, e: &Json) {
    let count = n(&i["repeat"]) + 1;
    let size = bytes(&i["fragment_hex"]).len() as u64;
    let last = bytes(&i["last_hex"]).len() as u64;
    let elements = (count - 1) * size + last;
    assert_eq!(elements, n(&e["elements"]));
    let rows = group_rows();
    let groups = list(&e["groups"]);
    assert_eq!(groups.len() as u64, count.div_ceil(rows));
    let mut position = 0;
    for group in groups {
        let len = rows.min(count - position);
        assert_eq!(len, n(&group["count"]));
        for (key, j) in [("first", position), ("last", position + len - 1)] {
            assert_eq!(
                span(&group[key]),
                RecordSpan {
                    occurrence: occurrence(i),
                    raw_start: 0,
                    raw_end: elements + bytes(&i["delimiter_hex"]).len() as u64,
                    record_offset: j * size,
                    shard_offset: j * size,
                    length: if j + 1 == count { last } else { size }
                }
            );
        }
        position += len;
    }
}

fn tokens(v: &Json, input: Option<&Json>) -> bool {
    let raw = bytes(&v["shard_hex"]);
    let shard = Shard::read(&raw, DEPTH).unwrap();
    assert_eq!(encode(&shard, LIMIT, DEPTH).unwrap(), raw);
    let payload = bytes(&v["payload_hex"]);
    let width = match shard.representation {
        Representation::U16 => 2,
        Representation::U32 => 4,
        Representation::Parquet => panic!("expected tokens"),
    };
    if shard.elements.checked_mul(width) != Some(payload.len() as u64) {
        return false;
    }
    assert_eq!(shard.content, blob(&payload));
    if let Some(i) = input {
        let mut packed = Vec::<u8>::new();
        let rows = list(&i["tokens"]);
        assert_eq!(shard.spans.len(), rows.len());
        assert_eq!(v["shard"]["elements"], shard.elements);
        assert_eq!(v["shard"]["representation"][0], format!("U{}", width * 8));
        assert_eq!(bytes(&v["shard"]["content"]), shard.content);
        for (j, (s, row)) in shard.spans.iter().zip(rows).enumerate() {
            assert_eq!(*s, span(&v["shard"]["spans"][j]));
            assert_eq!(s.occurrence.ordinal, j as u64);
            assert_eq!(s.record_offset, 0);
            assert_eq!(s.shard_offset, packed.len() as u64 / width);
            assert_eq!(s.length, list(row).len() as u64);
            assert_eq!(s.raw_start, n(&i["raw_ranges"][j][0]));
            assert_eq!(s.raw_end, n(&i["raw_ranges"][j][1]));
            for word in list(row).iter().map(n) {
                if width == 2 {
                    packed.extend(u16::try_from(word).unwrap().to_le_bytes())
                } else {
                    packed.extend(u32::try_from(word).unwrap().to_le_bytes())
                }
            }
        }
        assert_eq!(packed, payload);
    }
    true
}

#[test]
fn independent_shard_examples() {
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut accepted = 0;
    for line in include_str!("../../../../schemas/contracts/vectors/shard-admission.jsonl").lines()
    {
        let row: Json = serde_json::from_str(line).unwrap();
        let name = row["case"].as_str().unwrap();
        assert!(names.insert(name.to_owned()));
        let i = &row["inputs"];
        let e = &row["expected"];
        let verdict = |ok| if ok { "Accepted" } else { "Refused" };
        let result = match row["check"].as_str().unwrap() {
            "population" => {
                component(i, e);
                "Accepted"
            }
            "component" => {
                assert!(ids.insert(component(i, e)));
                "Accepted"
            }
            "whole_records" => verdict(whole_records(i)),
            "table" => table(i, e),
            "decode" => {
                malformed(i, e);
                "Refused"
            }
            "parquet" => verdict(fragments(i, &e["shards"])),
            "validate_spans" => verdict(fragments(i, &i["shards"])),
            "groups" => {
                groups(i, e);
                "Accepted"
            }
            "tokens" => verdict(tokens(e, Some(i))),
            "token_count" => verdict(tokens(i, None)),
            other => panic!("unknown check {other}"),
        };
        assert_eq!(row["disposition"], result, "{name}");
        accepted += usize::from(result == "Accepted");
    }
    assert_eq!((names.len(), accepted, ids.len()), (48, 17, 3));
}
