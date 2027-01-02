//! Check the wire representation in both directions against named examples.
mod named;

use mf_types::{ObjectType, Reason, records::Record};
use serde_json::Value as Json;
use std::collections::{BTreeMap, BTreeSet};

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
    let mut objects = BTreeSet::new();
    let mut requests = BTreeMap::<String, Vec<Json>>::new();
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
        let wire = match name {
            "PreviewRecord" => "Preview",
            "ConsentRecord" => "Consent",
            "QuarantineShard" => "Quarantine",
            _ => name,
        };
        assert_eq!(record.name(), format!("{wire}@1"), "{id}");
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
            Record::ComparisonRequest(_)
            | Record::MakePinRequest(_)
            | Record::ShowPinRequest(_)
            | Record::InvalidatePinRequest(_) => {
                let object = ObjectType::BLOB.id_of(&bytes);
                assert_eq!(row["object_id"], object.to_hex(), "{id}");
                assert!(objects.insert(object), "duplicate object for {id}");
                let examples = requests.entry(name.to_owned()).or_default();
                assert_eq!(id, format!("{name}.{}", examples.len()));
                examples.push(row["value"].clone());
            }
            _ => assert_eq!(row.as_object().unwrap().len(), 4, "{id}"),
        }
    }
    assert_eq!(
        (names.len(), ids.len(), schedules, programs),
        (79, 321, 25, 27)
    );
    check_changes(
        &requests["ComparisonRequest"],
        &[
            "candidate",
            "reference",
            "policy",
            "generator_version",
            "seed",
            "cases",
        ],
    );
    check_changes(
        &requests["MakePinRequest"],
        &[
            "project",
            "campaign",
            "cell",
            "expected_object",
            "expected_generation",
        ],
    );
    for name in ["ShowPinRequest", "InvalidatePinRequest"] {
        check_changes(&requests[name], &["project", "campaign"]);
    }
}

fn check_changes(examples: &[Json], fields: &[&str]) {
    assert_eq!(examples.len(), fields.len() + 1);
    for (&field, changed) in fields.iter().zip(&examples[1..]) {
        let mut expected = examples[0].clone();
        assert_ne!(expected[field], changed[field], "{field}");
        expected[field] = changed[field].clone();
        assert_eq!(&expected, changed, "only {field} may change");
    }
}

fn vector_bytes(rows: &str, id: &str) -> Vec<u8> {
    let row = rows
        .lines()
        .map(|line| serde_json::from_str::<Json>(line).unwrap())
        .find(|row| row["id"] == id)
        .unwrap_or_else(|| panic!("missing vector {id}"));
    unhex(row["hex"].as_str().unwrap())
}

// Record::decode rejects unknown names before it calls the typed decoders.
#[test]
fn typed_pin_requests_reject_unknown_versions() {
    use mf_types::records::{InvalidatePinRequest, MakePinRequest, ShowPinRequest};
    let rows = include_str!("../../../schemas/contracts/vectors/negative.jsonl");
    let make = vector_bytes(rows, "MakePinRequest.MakePinRequest.version");
    let show = vector_bytes(rows, "ShowPinRequest.ShowPinRequest.version");
    let invalidate = vector_bytes(rows, "InvalidatePinRequest.InvalidatePinRequest.version");
    assert_eq!(
        [
            MakePinRequest::decode(&make, make.len(), DEPTH).err(),
            ShowPinRequest::decode(&show, show.len(), DEPTH).err(),
            InvalidatePinRequest::decode(&invalidate, invalidate.len(), DEPTH).err(),
        ],
        [Some(Reason::Version); 3]
    );
}

#[test]
fn typed_pin_requests_reject_swapped_actions() {
    use mf_types::records::{InvalidatePinRequest, ShowPinRequest};
    let rows = include_str!("../../../schemas/contracts/vectors/positive.jsonl");
    let show = vector_bytes(rows, "ShowPinRequest.0");
    let invalidate = vector_bytes(rows, "InvalidatePinRequest.0");
    assert_eq!(
        [
            ShowPinRequest::decode(&invalidate, invalidate.len(), DEPTH).err(),
            InvalidatePinRequest::decode(&show, show.len(), DEPTH).err(),
        ],
        [Some(Reason::Version); 2]
    );
}

#[test]
fn comparison_writer_rejects_invalid_metadata_and_order() {
    let rows = include_str!("../../../schemas/contracts/vectors/positive.jsonl");
    let row = rows
        .lines()
        .map(|line| serde_json::from_str::<Json>(line).unwrap())
        .find(|row| row["id"] == "ComparisonRequest.6")
        .unwrap();
    let Record::ComparisonRequest(request) = named::record("ComparisonRequest", &row["value"])
    else {
        unreachable!()
    };
    let mut failures = Vec::new();
    for change in 0..6 {
        let mut invalid = request.clone();
        let cases = &mut invalid.cases.0;
        let population = &mut cases[1].workload.population;
        match change {
            0 => invalid.generator_version = 0,
            1 => cases[1].repeat = cases[0].repeat,
            2 => cases.swap(0, 1),
            3 => cases.swap(1, 2),
            4 => population[1].key = population[0].key.clone(),
            _ => population.swap(0, 1),
        }
        if invalid.encode(usize::MAX, DEPTH) != Err(Reason::Malformed) {
            failures.push(change);
        }
    }
    assert!(failures.is_empty(), "expected malformed for {failures:?}");
}

fn matches_reason(reason: &str, path: &str, actual: Reason) -> bool {
    match reason {
        "version" => actual == Reason::Version,
        "ZeroShardLimit"
        | "MissingParquetProfile"
        | "UnexpectedParquetProfile"
        | "WrongParquetProfile"
        | "ShardWithoutSpans" => format!("{actual:?}") == reason,
        "unknown purpose text" => {
            actual == Reason::UnknownPurposeText
                && actual.to_string().contains("Unknown purpose text")
        }
        "unknown purpose id" => {
            actual == Reason::UnknownPurposeId && actual.to_string().contains("Unknown purpose ID")
        }
        "purpose mismatch" => {
            actual == Reason::PurposeMismatch
                && actual
                    .to_string()
                    .contains("Purpose ID differs from its text")
        }
        "unknown normalization" => {
            actual == Reason::UnknownNormalization
                && actual.to_string().contains("Unknown normalization")
        }
        "empty required list" if path == "OrderedSchema.kind.Fields" => {
            actual == Reason::EmptyFields && actual.to_string().contains("Empty field list")
        }
        "unknown tag" | "reason pair" => actual == Reason::UnknownEnum,
        "excessive count" | "field count" | "empty required list" => actual == Reason::Count,
        // An option checks arity up front. A sum consumes its named fields,
        // so an arity mismatch gives a missing field or one left over.
        "payload count" => matches!(actual, Reason::Count | Reason::Missing | Reason::Surplus),
        "trailing byte" => actual == Reason::Surplus,
        "repeated reason" | "duplicate occurrence" => actual == Reason::Duplicate,
        "width"
        | "short length"
        | "impossible length"
        | "utf8"
        | "duplicate"
        | "descending"
        | "finite"
        | "bool"
        | "range"
        | "total"
        | "fraction"
        | "slice"
        | "literal"
        | "disposition"
        | "quarantine"
        | "raw span"
        | "dedup total"
        | "quarantine reason"
        | "quarantine disposition" => actual == Reason::Malformed,
        "case order" | "population order" | "zero generator version" => actual == Reason::Malformed,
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
            Err(e) if matches_reason(reason, row["path"].as_str().unwrap(), e) => (),
            Err(e) => failures.push(format!("{id}: expected {reason}, got {e:?}")),
            Ok(record) => failures.push(format!(
                "{id}: expected {reason}, accepted {}",
                record.name()
            )),
        }
    }
    assert_eq!(ids.len(), 1564);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn policy_ids_use_the_captured_definition_bytes() {
    use mf_types::records::policy_id;
    let schema = include_str!("../../../schemas/contracts/policy/digests.txt")
        .split_whitespace()
        .next()
        .unwrap();
    let rows = include_str!("../../../schemas/contracts/vectors/policy-id.jsonl");
    let mut ids = BTreeSet::new();
    let mut versions = BTreeSet::new();
    for line in rows.lines() {
        let row: Json = serde_json::from_str(line).unwrap();
        assert_eq!(row["schema_digest"], schema);
        let mut bytes = unhex(row["definition_hex"].as_str().unwrap());
        let expected = unhex(row["policy_id"].as_str().unwrap());
        assert_eq!(policy_id(&bytes).as_slice(), expected);
        assert!(ids.insert(expected.clone()));

        // The captured list starts with the string "p", then the signed version.
        let fields = bytes[9..].strip_prefix(b"s\0\0\0\0\0\0\0\x01p").unwrap();
        let version = match fields {
            [b'i', 0, 0, 0, 0, 0, 0, 0, 1, 1, ..] => 1,
            [b'i', 0, 0, 0, 0, 0, 0, 0, 2, 0, 200, ..] => 200,
            _ => panic!("unexpected policy version"),
        };
        assert!(versions.insert(version));
        let text: String = bytes.iter().copied().map(char::from).collect();
        assert_ne!(policy_id(text.as_bytes()).as_slice(), expected);
        *bytes.last_mut().unwrap() ^= 1;
        assert_ne!(policy_id(&bytes).as_slice(), expected);
    }
    assert_eq!(versions, BTreeSet::from([1, 200]));
}

// Check the single field and the expected disposition for each fixture.
// The live dispatcher and recipient enforce admission separately.
#[test]
fn delivery_admission_examples_are_well_formed_single_changes() {
    use mf_types::records::{EffectRole, RecipientResult};
    let rows = include_str!("../../../schemas/contracts/vectors/delivery-admission.jsonl");
    let mut cases = BTreeSet::new();
    for line in rows.lines() {
        let row: Json = serde_json::from_str(line).unwrap();
        let case = row["case"].as_str().unwrap();
        assert!(cases.insert(case.to_owned()), "{case}");
        let decode = |key: &str| {
            let bytes = unhex(row[key].as_str().unwrap());
            let record = Record::decode(&bytes, bytes.len(), DEPTH).unwrap();
            assert_eq!(
                record.name(),
                format!("{}@1", row["record"].as_str().unwrap()),
                "{case}"
            );
            assert_eq!(record.encode(bytes.len(), DEPTH).unwrap(), bytes, "{case}");
            record
        };
        let mut baseline = decode("baseline_hex");
        let changed = decode("mutated_hex");
        assert_ne!(baseline, changed, "{case}");

        // Copy only the named field. The entire record must now match.
        macro_rules! change {
            ($kind:ident, $($field:ident).+, $disposition:literal) => {{
                let (Record::$kind(a), Record::$kind(b)) = (&mut baseline, &changed) else {
                    panic!("wrong record for {case}")
                };
                a.$($field).+.clone_from(&b.$($field).+);
                (concat!(stringify!($kind), $(".", stringify!($field)),+), $disposition)
            }};
        }
        let (field, disposition) = match case {
            "change_binding" => change!(WorkerEffect, intent.mapping, "Difference"),
            "change_payload" => change!(WorkerEffect, intent.payload, "Difference"),
            "change_visit" => change!(WorkerEffect, intent.visit, "Difference"),
            "change_position" => change!(WorkerEffect, intent.position, "Difference"),
            "change_strict_predecessor" => {
                change!(WorkerEffect, intent.strict_predecessor, "Difference")
            }
            "change_id" => change!(WorkerEffect, intent.occurrence, "Difference"),
            "swap_dispatcher" => change!(DeliveryAuthority, dispatcher, "Refuse conflicts"),
            "swap_recipient" => change!(DeliveryAuthority, recipient, "Refuse conflicts"),
            "same_id_other_bytes" => change!(WorkerEffect, intent.payload, "Refuse conflicts"),
            "worker_report_as_evidence" => change!(DeliveryRecovery, evidence, "Pending"),
            "comparison_dispatch" => change!(WorkerEffect, role, "Cannot dispatch"),
            "comparison_query" => change!(DeliveryAuthority, dispatcher, "Cannot query"),
            "stale_fence" => change!(WorkerEffect, fence, "Refuse conflicts"),
            "late_response" => change!(WorkerContinuation, fence, "Reject late replies"),
            "skipped_settlement" => change!(
                DeliveryRecovery,
                settlement,
                "No retry before final settlement"
            ),
            "reused_lease" => change!(DeliveryAuthority, lease, "No query without a fresh lease"),
            "retry_new_draw" => change!(PendingDelivery, keys, "No new draw"),
            "out_of_order_confirmation" => {
                let Record::RecipientEvidence(e) = &mut baseline else {
                    panic!("{case}")
                };
                let RecipientResult::Confirmed(c) = &mut e.result else {
                    panic!("{case}")
                };
                assert_eq!(c.contiguous_position, 1);
                c.contiguous_position = 2;
                (
                    "RecipientEvidence.result.Confirmed.contiguous_position",
                    "Hold gaps",
                )
            }
            _ => panic!("unknown delivery case {case}"),
        };
        assert_eq!(baseline, changed, "{case}");
        assert_eq!(row["field"], field, "{case}");
        assert_eq!(row["disposition"], disposition, "{case}");
        match &changed {
            Record::WorkerEffect(e) if case == "stale_fence" => assert_eq!(e.fence, 1),
            Record::WorkerEffect(e) if case == "same_id_other_bytes" => {
                assert_eq!(e.role, EffectRole::Authoritative)
            }
            Record::WorkerEffect(e) => assert_eq!(e.role, EffectRole::Comparison),
            Record::WorkerContinuation(r) => assert_eq!(r.fence, 1),
            Record::DeliveryAuthority(a) if case == "reused_lease" => assert_eq!(a.lease, 1),
            _ => (),
        }
    }
    assert_eq!(cases.len(), 18);
}
