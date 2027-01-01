//! Check the wire representation in both directions against named examples.
mod named;

use mf_types::{Reason, records::Record};
use serde_json::Value as Json;
use std::collections::BTreeSet;

fn unhex(s: &str) -> Vec<u8> {
    assert!(s.is_ascii() && s.len().is_multiple_of(2));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

const DEPTH: usize = 64;

#[test]
fn every_record_round_trips_with_independent_identities() {
    let mut names = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let (mut schedules, mut programs) = (0, 0);
    let rows = include_str!("../../../schemas/contracts/vectors/positive.jsonl");
    for row in rows.lines() {
        let row: Json = serde_json::from_str(row).unwrap();
        let id = row["id"].as_str().unwrap();
        assert!(ids.insert(id.to_owned()), "duplicate {id}");
        let name = row["record"].as_str().unwrap();
        names.insert(name.to_owned());
        let bytes = unhex(row["hex"].as_str().unwrap());
        let expected = named::record(name, row.get("value").unwrap());
        let n = bytes.len();
        let record = Record::decode(&bytes, n, DEPTH).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(record.name(), format!("{name}@1"), "{id}");
        assert_eq!(record, expected, "{id}");
        assert_eq!(expected.encode(n, DEPTH).unwrap(), bytes, "{id}");
        assert_eq!(record.encode(n, DEPTH).unwrap(), bytes, "{id}");
        match record {
            Record::Arithmetic(a) => {
                schedules += 1;
                assert_eq!(
                    a.schedule_id(n, DEPTH).unwrap().as_slice(),
                    unhex(row["schedule_id"].as_str().unwrap()),
                    "{id}"
                );
            }
            Record::Program(p) => {
                programs += 1;
                assert_eq!(
                    p.program_id(n, DEPTH).unwrap().as_slice(),
                    unhex(row["program_id"].as_str().unwrap()),
                    "{id}"
                );
            }
            _ => assert_eq!(row.as_object().unwrap().len(), 4, "{id}"),
        }
    }
    assert_eq!(
        (names.len(), ids.len(), schedules, programs),
        (59, 257, 25, 27)
    );
}

fn matches_reason(reason: &str, actual: Reason) -> bool {
    match reason {
        "version" => actual == Reason::Version,
        "unknown tag" => actual == Reason::UnknownEnum,
        "excessive count" | "field count" | "empty required list" => actual == Reason::Count,
        // An option checks arity up front. A sum consumes its named fields,
        // so an arity mismatch gives a missing field or one left over.
        "payload count" => matches!(actual, Reason::Count | Reason::Missing | Reason::Surplus),
        "trailing byte" => actual == Reason::Surplus,
        "repeated reason" => actual == Reason::Duplicate,
        "width" | "short length" | "impossible length" | "utf8" | "duplicate" | "descending"
        | "finite" | "bool" | "range" | "total" | "fraction" | "slice" | "literal"
        | "disposition" | "quarantine" => actual == Reason::Malformed,
        _ => panic!("unrecognized refusal class {reason}"),
    }
}

#[test]
fn every_mutation_is_refused_for_its_expected_reason() {
    let rows = include_str!("../../../schemas/contracts/vectors/negative.jsonl");
    let mut ids = BTreeSet::new();
    let mut failures = Vec::new();
    for row in rows.lines() {
        let row: Json = serde_json::from_str(row).unwrap();
        let id = row["id"].as_str().unwrap();
        assert!(ids.insert(id.to_owned()), "duplicate {id}");
        let reason = row["reason"].as_str().unwrap();
        let bytes = unhex(row["hex"].as_str().unwrap());
        match Record::decode(&bytes, bytes.len(), DEPTH) {
            Err(e) if matches_reason(reason, e) => (),
            Err(e) => failures.push(format!("{id}: expected {reason}, got {e:?}")),
            Ok(record) => failures.push(format!(
                "{id}: expected {reason}, accepted {}",
                record.name()
            )),
        }
    }
    assert_eq!(ids.len(), 1190);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
