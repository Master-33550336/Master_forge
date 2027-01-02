//! Agreement checks on small, synthetic inputs only. These examples never
//! open a source, issue a grant, or substitute for the worker or broker.
use super::*;
use crate::ObjectType;
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, BTreeSet};

const DEPTH: usize = 64;

fn bytes(v: &Json) -> Vec<u8> {
    let s = v.as_str().unwrap();
    let s = s.strip_prefix("0x").unwrap_or(s);
    assert!(s.is_ascii() && s.len().is_multiple_of(2));
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn read<T: Value>(v: &Json) -> T {
    let raw = bytes(v);
    let t = T::read(&raw, DEPTH).unwrap();
    assert_eq!(encode(&t, raw.len(), DEPTH).unwrap(), raw);
    t
}

fn blob(raw: &[u8]) -> [u8; 32] {
    *ObjectType::BLOB.id_of(raw).as_bytes()
}

fn source_id(i: &Json) -> DataSource {
    DataSource {
        revision: bytes(&i["revision"]).try_into().unwrap(),
        split: i["split"].as_str().unwrap().into(),
        content: [0; 32],
        licence: None,
        purposes: Set(vec![]),
        locality: [0; 32],
    }
}

fn pair(i: &Json) -> Result<(FrameKind, SchemaKind), RecipeError> {
    let framing: Framing = read(&i["framing_hex"]);
    let schema: OrderedSchema = read(&i["ordered_schema_hex"]);
    let normalization: Normalization = read(&i["normalization_hex"]);
    normalization.check()?;
    let transform = i["transform"].as_str().map(|v| Transform {
        implementation: [0; 32],
        version: v.into(),
        settings: [0; 32],
        tokenizer_or_encoder: None,
    });
    framing
        .kind
        .check_pairing(transform.as_slice(), &schema.kind)?;
    if let FrameKind::Structured(id) = &framing.kind {
        assert_eq!(*id, blob(&bytes(&i["ordered_schema_hex"])));
    }
    Ok((framing.kind, schema.kind))
}

fn manifest(i: &Json, e: &Json) -> bool {
    let s: ManifestSpec = read(&i["spec_hex"]);
    let m: DataManifest = read(&i["manifest_hex"]);
    let fields = [
        ("sources", s.sources == m.sources),
        ("transforms", s.transforms == m.transforms),
        ("framing", s.framing == m.framing),
        ("ordered_schema", s.ordered_schema == m.ordered_schema),
        ("normalization", s.normalization == m.normalization),
        ("supplied_order", s.supplied_order == m.supplied_order),
        ("tolerance", s.tolerance == m.validation.tolerance),
        ("shard_plan", s.shard_plan == m.shard_plan),
    ];
    let different: Vec<_> = fields
        .into_iter()
        .filter_map(|(key, same)| (!same).then_some(key))
        .collect();
    assert_eq!(
        different,
        e["mismatch"].as_str().into_iter().collect::<Vec<_>>()
    );
    different.is_empty()
}

fn tuple(parts: &[&[u8]]) -> Vec<u8> {
    let fields: Vec<Box<[u8]>> = parts.iter().map(|p| Box::from(*p)).collect();
    encode(&fields, usize::MAX, DEPTH).unwrap()
}

fn metadata(i: &Json, e: &Json) -> &'static str {
    let schema: OrderedSchema = read(&i["ordered_schema_hex"]);
    let SchemaKind::Fields(names) = schema.kind else {
        panic!()
    };
    let schema_id = blob(&bytes(&i["ordered_schema_hex"]));
    let evidence = |side: &str| {
        let fields: Vec<Option<Box<[u8]>>> = names
            .0
            .iter()
            .map(|name| {
                let v = if name == "line" {
                    &i[name]
                } else {
                    &i[side][name]
                };
                (!v.is_null()).then(|| bytes(v).into())
            })
            .collect();
        let raw = tuple(&[
            b"fields/1",
            &schema_id,
            &encode(&fields, usize::MAX, DEPTH).unwrap(),
        ]);
        let expected = &e[side];
        assert_eq!(raw, bytes(&expected["normalized_hex"]));
        let key = *blake3::hash(&raw).as_bytes();
        assert_eq!(key.as_slice(), bytes(&expected["duplicate_key"]));
        let keys: DuplicateKeys = read(&expected["duplicate_keys_hex"]);
        assert_eq!(keys.keys, [key]);
        let m: DataManifest = read(&expected["manifest_hex"]);
        assert_eq!(m.sources.0[0].content, blob(&raw));
        assert_eq!(m.ordered_schema, schema_id);
        assert_eq!(
            m.dedup.normalized_keys,
            blob(&bytes(&expected["duplicate_keys_hex"]))
        );
        let id = blob(&m.encode(usize::MAX, DEPTH).unwrap());
        assert_eq!(id.as_slice(), bytes(&expected["manifest_id"]));
        (key, id)
    };
    let (before, id) = evidence("before");
    let (after, new_id) = evidence("after");
    assert_eq!(before == after, id == new_id);
    if before == after {
        "Unchanged"
    } else {
        "Changed"
    }
}

fn numeric(words: &[u8]) -> Vec<u8> {
    assert!(words.len().is_multiple_of(8));
    let shape = encode(&vec![(words.len() / 8) as u64], 64, DEPTH).unwrap();
    tuple(&[b"numeric/1", b"f64", &shape, words])
}

fn decoded(i: &Json, e: &Json) -> &'static str {
    let schema: OrderedSchema = read(&i["ordered_schema_hex"]);
    let SchemaKind::Numeric(layout) = schema.kind else {
        panic!()
    };
    let bits = e["f64_bits"].as_array().unwrap();
    let words: Vec<_> = bits
        .iter()
        .flat_map(|word| bytes(word).into_iter().rev())
        .collect();
    assert_eq!(numeric(&words), bytes(&i["numeric_hex"]));
    let reason = layout.rejection_reason("f64", &[bits.len() as u64]);
    assert_eq!(e["reason"], json!(reason));
    if reason.is_some() {
        "Rejected"
    } else {
        "Accepted"
    }
}

fn body(raw: &[u8]) -> &[u8] {
    raw.strip_suffix(b"\r\n")
        .or_else(|| raw.strip_suffix(b"\n"))
        .unwrap_or(raw)
}

fn csv(raw: &[u8], columns: usize) -> Result<Vec<u8>, &'static str> {
    let s = std::str::from_utf8(body(raw)).map_err(|_| "invalid_utf8")?;
    let mut words = vec![];
    for cell in s.split(';') {
        let number = cell.parse::<f64>().map_err(|_| "invalid_decimal")?;
        if !number.is_finite() {
            return Err("non_finite");
        }
        words.extend(number.to_le_bytes());
    }
    if words.len() != 8 * columns {
        return Err("field_count");
    }
    Ok(numeric(&words))
}

fn source(i: &Json, e: &Json) -> &'static str {
    let (frame, schema) = pair(i).unwrap();
    let data = bytes(&i["source_hex"]);
    let mut offset = 0;
    let mut complete = true;
    // Decode only the layouts exercised by these fixtures.
    let mut rows = vec![];
    match (&frame, &schema) {
        (FrameKind::TextLines(header), _) => {
            let mut lines = data.split_inclusive(|&b| b == b'\n');
            if let Some(names) = header {
                let Some(first) = lines.next() else {
                    return "Refused";
                };
                if !body(first)
                    .split(|&b| b == b';')
                    .eq(names.0.iter().map(String::as_bytes))
                {
                    return "Refused";
                }
                offset = first.len();
            }
            for line in lines {
                let decoded = if body(line).contains(&b'\r') {
                    Err("lone_cr")
                } else if let Some(names) = header {
                    csv(line, names.0.len())
                } else {
                    std::str::from_utf8(body(line))
                        .map(|s| s.as_bytes().to_vec())
                        .map_err(|_| "invalid_utf8")
                };
                rows.push((line, decoded));
            }
        }
        (FrameKind::Numeric(layout), _) => {
            assert_eq!(layout.dtype, "f64");
            let width = 8 * layout.shape.iter().product::<u64>() as usize;
            let chunks = data.chunks_exact(width);
            complete = chunks.remainder().is_empty();
            rows.extend(chunks.map(|chunk| (chunk, Ok(numeric(chunk)))));
        }
        (FrameKind::Structured(id), SchemaKind::Fields(names)) => {
            let mut input = data.as_slice();
            while !input.is_empty() {
                let mut fields = Fields::exact(input, 3).unwrap();
                let Ok((tag, reference, payload)) = fields
                    .take()
                    .and_then(|t| Ok((t, fields.take()?, fields.take()?)))
                else {
                    complete = false;
                    break;
                };
                assert_eq!(tag, b"fields/1");
                assert_eq!(reference, id);
                let values = Vec::<Option<Box<[u8]>>>::read(payload, DEPTH).unwrap();
                assert_eq!(values.len(), names.0.len());
                let size = tuple(&[tag, reference, payload]).len();
                let (raw, rest) = input.split_at(size);
                rows.push((raw, Ok(raw.to_vec())));
                input = rest;
            }
        }
        _ => panic!("unexpected source layout"),
    }
    assert_eq!(bytes(&e["content"]), blob(&data));
    let source = source_id(i);
    let report: ValidationReport = read(&e["report_hex"]);
    assert_eq!(
        report.ordered_schema,
        blob(&bytes(&i["ordered_schema_hex"]))
    );
    assert_eq!(report.input_complete, complete);
    assert_eq!(report.framed, rows.len() as u64);
    let order: SuppliedOrder = read(&e["supplied_order_hex"]);
    order.check_coverage([(&source, report.framed)]).unwrap();
    assert_eq!(e["rows"].as_array().unwrap().len(), rows.len());
    let mut keys = vec![];
    let mut skipped = vec![];
    let mut quarantine = vec![];
    let mut reasons = BTreeMap::new();
    for (n, (raw, result)) in rows.into_iter().enumerate() {
        let start = offset;
        offset += raw.len();
        let occurrence = &order.occurrences[n];
        assert_eq!(occurrence.ordinal, n as u64);
        let row = &e["rows"][n];
        assert_eq!(row["ordinal"], n);
        assert_eq!(row["raw_start"], start);
        assert_eq!(row["raw_end"], offset);
        let (kind, reason) = match result {
            Ok(normalized) => {
                assert_eq!(bytes(&row["normalized_hex"]), normalized);
                if let SchemaKind::Numeric(layout) = &schema
                    && let FrameKind::TextLines(Some(names)) = &frame
                    && let Some(why) = layout.rejection_reason("f64", &[names.0.len() as u64])
                {
                    ("Rejected", Some(why))
                } else {
                    keys.push(*blake3::hash(&normalized).as_bytes());
                    ("Accepted", None)
                }
            }
            Err(why) => {
                assert!(row.get("normalized_hex").is_none());
                quarantine.push(QuarantineRow {
                    occurrence: occurrence.clone(),
                    raw_start: start as u64,
                    raw_end: offset as u64,
                    raw: raw.into(),
                    reason: why.into(),
                    disposition: Disposition::Quarantined,
                });
                ("Quarantined", Some(why))
            }
        };
        assert_eq!(row["disposition"], kind);
        assert_eq!(row["reason"], json!(reason));
        if let Some(why) = reason {
            skipped.push(n);
            *reasons.entry((kind, why)).or_insert(0u64) += 1;
        }
    }
    assert_eq!(offset == data.len(), complete);
    assert_eq!(e["skipped"], json!(skipped));
    assert_eq!(report.accepted, keys.len() as u64);
    assert_eq!(report.quarantined, quarantine.len() as u64);
    assert_eq!(report.rejected, (skipped.len() - quarantine.len()) as u64);
    for count in &report.reasons.0 {
        let kind = match count.disposition {
            Disposition::Rejected => "Rejected",
            Disposition::Quarantined => "Quarantined",
        };
        assert_eq!(
            reasons.remove(&(kind, count.reason.as_str())),
            Some(count.count)
        );
    }
    assert!(reasons.is_empty());
    assert_eq!(read::<DuplicateKeys>(&e["duplicate_keys_hex"]).keys, keys);
    if quarantine.is_empty() {
        assert!(e.get("quarantine_hex").is_none());
    } else {
        assert_eq!(
            read::<QuarantineShard>(&e["quarantine_hex"]).rows,
            quarantine
        );
    }
    if complete { "Complete" } else { "Incomplete" }
}

#[test]
fn admission_matches_each_recipe_vector() {
    let mut cases = BTreeSet::new();
    for line in include_str!("../../../../schemas/contracts/vectors/recipe-admission.jsonl").lines()
    {
        let row: Json = serde_json::from_str(line).unwrap();
        let case = row["case"].as_str().unwrap();
        assert!(cases.insert(case.to_owned()));
        let i = &row["inputs"];
        let e = &row["expected"];
        let accept = |ok| if ok { "Accepted" } else { "Refused" };
        let result = match row["check"].as_str().unwrap() {
            "pair" => accept(pair(i).is_ok()),
            "manifest" => accept(manifest(i, e)),
            "sources" => {
                let spec: ManifestSpec = read(&i["spec_hex"]);
                let order = SuppliedOrder {
                    occurrences: vec![],
                };
                accept(
                    order
                        .check_coverage(spec.sources.0.iter().map(|s| (s, 0)))
                        .is_ok(),
                )
            }
            "order" => {
                let order: SuppliedOrder = read(&i["supplied_order_hex"]);
                accept(
                    order
                        .check_coverage([(&source_id(i), i["framed"].as_u64().unwrap())])
                        .is_ok(),
                )
            }
            "tolerance" => {
                // Value would round these products through f64. Read them as u128.
                let raw = line
                    .split_once("\"expected\":")
                    .unwrap()
                    .1
                    .strip_suffix('}')
                    .unwrap();
                let exact: BTreeMap<String, u128> = serde_json::from_str(raw).unwrap();
                let n = |k: &str| u128::from(i[k].as_u64().unwrap());
                let left = n("quarantined") * n("denominator");
                let right = n("numerator") * n("framed");
                assert_eq!((left, right), (exact["left"], exact["right"]));
                if left <= right { "Usable" } else { "Unusable" }
            }
            "source" => source(i, e),
            "metadata" => metadata(i, e),
            "decoded" => decoded(i, e),
            _ => panic!("unknown check {case}"),
        };
        assert_eq!(result, row["disposition"], "{case}");
    }
    assert_eq!(cases.len(), 72);
}
