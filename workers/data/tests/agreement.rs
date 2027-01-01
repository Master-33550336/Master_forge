//! Compare each source with independent bytes and identities, including
//! rows with no identity and the unframeable tail.
use mf_data::records::{Error, FieldSchema, Frame, Frames, Framing, Number, duplicate_key};
use mf_types::ObjectType;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write, io::BufReader};

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        write!(out, "{b:02x}").unwrap();
    }
    out
}

fn encode(name: &str, row: &Frame<'_>, actual: &mut Value) -> Result<Vec<u8>, Error> {
    match name {
        "text" => Ok(row.text()?.to_vec()),
        "numbers" | "short.f32" => Number::F32.encode(&[2, 2], row.raw, true, 256),
        "fields" => {
            let schema = include_bytes!("fixtures/schema");
            let frozen = FieldSchema::new(schema, 2);
            let fields: Vec<_> = row
                .text()?
                .split(|b| *b == b'\t')
                .map(|v| (v != b"-").then_some(v))
                .collect();
            if row.ordinal == 0 {
                let wrong = ObjectType::BLOB.id_of(b"right\tleft\n");
                assert_eq!(frozen.encode(wrong, &fields, 256), Err(Error::Schema));
                actual["schema_probe"] = json!({"schema_ref":wrong.to_hex(),"disposition":"refused","reason":"schema_reference","object_id":null});
            }
            frozen.encode(ObjectType::BLOB.id_of(schema), &fields, 256)
        }
        _ => panic!("unexpected fixture"),
    }
}

#[test]
fn every_framed_row_and_source_total_agrees() {
    let expected: Value = serde_json::from_str(include_str!("independent/counts.json")).unwrap();
    let mut records = include_str!("independent/records.jsonl").lines();
    let sources: &[(&str, &[&str], Framing)] = &[
        ("text", &["text.0", "text.1"], Framing::Lines),
        ("numbers", &["numbers.0", "numbers.1"], Framing::Fixed(16)),
        ("short.f32", &["short.f32"], Framing::Fixed(16)),
        ("fields", &["fields"], Framing::Lines),
    ];
    assert_eq!(expected.as_object().unwrap().len(), sources.len());
    for &(name, files, framing) in sources {
        let mut data = Vec::new();
        for file in files {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(file);
            data.extend(std::fs::read(path).unwrap());
        }
        let revision = ObjectType::BLOB.id_of(&data).to_hex();
        let mut frames = Frames::new(BufReader::with_capacity(1, data.as_slice()), framing, 16);
        let mut reasons = BTreeMap::new();
        let (mut accepted, mut quarantined, mut through) = (0u64, 0u64, 0u64);
        let tail = loop {
            let row = match frames.next_frame() {
                Ok(Some(row)) => row,
                Ok(None) => break Value::Null,
                Err(Error::Incomplete) => break json!([through, data.len()]),
                Err(e) => panic!("{name}: {e}"),
            };
            let mut result = json!({
                "source":name,"revision":revision,"split":"train","ordinal":row.ordinal,
                "start":row.span.start,"end":row.span.end,"reason":null,
                "encoded":null,"normalized":null,"duplicate_key":null,"object_id":null
            });
            assert_eq!(row.span.start, through);
            through = row.span.end;
            assert_eq!(row.raw, &data[row.span.start as usize..through as usize]);
            match encode(name, &row, &mut result) {
                Ok(bytes) => {
                    result["disposition"] = json!("accepted");
                    result["encoded"] = json!(hex(&bytes));
                    result["normalized"] = json!(hex(&bytes));
                    result["duplicate_key"] = json!(hex(&duplicate_key(&bytes)));
                    result["object_id"] = json!(ObjectType::BLOB.id_of(&bytes).to_hex());
                    accepted += 1;
                }
                Err(e) => {
                    let reason = match e {
                        Error::LoneCr => "lone_cr",
                        Error::MalformedText => "invalid_utf8",
                        Error::FieldCount => "field_count",
                        _ => panic!("{name} row {}: {e}", row.ordinal),
                    };
                    result["disposition"] = json!("quarantined");
                    result["reason"] = json!(reason);
                    *reasons.entry(reason).or_insert(0u64) += 1;
                    quarantined += 1;
                }
            }
            let independent: Value = serde_json::from_str(records.next().unwrap()).unwrap();
            assert_eq!(result, independent, "{name} row {}", row.ordinal);
        };
        assert_eq!(
            json!({
                "files":files,"revision":revision,"framed":accepted+quarantined,
                "accepted":accepted,"rejected":0,"quarantined":quarantined,
                "reason_counts":reasons,"complete":tail.is_null(),"tail":tail
            }),
            expected[name],
            "{name}"
        );
    }
    assert!(records.next().is_none());
}
