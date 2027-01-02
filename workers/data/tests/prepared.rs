//! Raw structured tuples have no line delimiters. The semicolon-separated
//! numeric input has exactly one header, outside the numeric payload.
use mf_data::records::{Error, FieldSchema, Frames, Framing, Number, WineCsv};
use mf_types::ObjectType;
use std::io::BufReader;

fn independent_tuple() -> Vec<u8> {
    let row: serde_json::Value = include_str!("independent/records.jsonl")
        .lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .find(|v| v["source"] == "fields" && v["ordinal"] == 0)
        .unwrap();
    let bytes = row["encoded"].as_str().unwrap();
    (0..bytes.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&bytes[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn consecutive_tuples_are_self_delimiting_and_bounded() {
    let row = independent_tuple();
    let schema = FieldSchema::new(include_bytes!("fixtures/schema"), 2);
    let input = [row.as_slice(), row.as_slice()].concat();
    let mut reader = Frames::new(
        BufReader::with_capacity(1, input.as_slice()),
        Framing::Fields,
        row.len(),
    );
    for i in 0..2 {
        let frame = reader.next_frame().unwrap().unwrap();
        assert_eq!(frame.ordinal, i);
        assert_eq!(frame.span, i * row.len() as u64..(i + 1) * row.len() as u64);
        assert_eq!(frame.raw, row);
        assert_eq!(schema.validate(frame.raw), Ok(()));
    }
    assert!(reader.next_frame().unwrap().is_none());
    for n in 1..row.len() {
        let mut reader = Frames::new(&input[..row.len() + n], Framing::Fields, row.len());
        assert_eq!(reader.next_frame().unwrap().unwrap().raw, row);
        assert_eq!(reader.next_frame().unwrap_err(), Error::Incomplete);
        assert_eq!(reader.next_frame().unwrap_err(), Error::Incomplete);
    }
    let mut limited = Frames::new(row.as_slice(), Framing::Fields, row.len() - 1);
    assert_eq!(limited.next_frame().unwrap_err(), Error::Limit);
    let mut huge = row;
    huge[8..16].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut reader = Frames::new(huge.as_slice(), Framing::Fields, huge.len());
    assert_eq!(reader.next_frame().unwrap_err(), Error::Limit);
}

#[test]
fn malformed_structured_bytes_never_make_a_key() {
    let schema_bytes = include_bytes!("fixtures/schema");
    let schema = FieldSchema::new(schema_bytes, 2);
    let row = independent_tuple();
    let id = ObjectType::BLOB.id_of(schema_bytes);
    for fields in [
        [None, None],
        [Some(b"\n".as_slice()), None],
        [None, Some(b"")],
    ] {
        let encoded = schema.encode(id, &fields, 512).unwrap();
        assert_eq!(schema.validate(&encoded), Ok(()));
    }
    assert_eq!(
        FieldSchema::new(b"other", 2).validate(&row),
        Err(Error::Schema)
    );
    assert_eq!(
        FieldSchema::new(schema_bytes, 3).validate(&row),
        Err(Error::FieldCount)
    );
    // Top-level count, version, schema length, list length, field count,
    // first option length, option tag, arity, payload length.
    for i in [0, 16, 24, 64, 72, 80, 88, 92, 100] {
        let mut changed = row.clone();
        changed[i] ^= 2;
        assert!(schema.validate(&changed).is_err(), "byte {i}");
    }
    let mut trailing = row;
    trailing.push(0);
    assert!(schema.validate(&trailing).is_err());
}

#[test]
fn wine_checks_the_header_and_rounds_each_word_to_even() {
    let header = br#""left";"right""#;
    let schema = ["\"left\"", "\"right\""];
    let csv = WineCsv::from_header(header, &schema).unwrap();
    assert!(matches!(
        WineCsv::from_header(header, &["\"right\"", "\"left\""]),
        Err(Error::Schema)
    ));
    for wrong in [
        b"".as_slice(),
        b"left;right",
        b"left",
        b"left,right",
        b"left;wrong",
        b"left;right;extra",
    ] {
        assert!(WineCsv::from_header(wrong, &schema).is_err());
    }
    for (raw, bits) in [
        ("0.1;-0", [0x3fb999999999999au64, 0x8000000000000000]),
        (
            "1.00000000000000011102230246251565404236316680908203125;1.00000000000000033306690738754696212708950042724609375",
            [0x3ff0000000000000, 0x3ff0000000000002],
        ),
    ] {
        let words: Vec<u8> = bits.into_iter().flat_map(u64::to_le_bytes).collect();
        let encoded = Number::F64.encode(&[2], &words, true, 256).unwrap();
        assert_eq!(csv.encode(raw.as_bytes(), 256), Ok(encoded.clone()));
        assert_eq!(
            csv.encode(raw.as_bytes(), encoded.len() - 1),
            Err(Error::Limit)
        );
    }
}

#[test]
fn invalid_csv_rows_have_no_numeric_payload() {
    let csv = WineCsv::from_header(br#""a";"b""#, &["\"a\"", "\"b\""]).unwrap();
    for bytes in [
        b"1".as_slice(),
        br#""1";2"#,
        b"1;2;3",
        b";2",
        b"1;",
        b"NaN;0",
        b"1;+inf",
        b"1e999;0",
        b"0;2x",
        b"0;\xff",
        br#""a";"b""#,
    ] {
        assert!(csv.encode(bytes, 256).is_err(), "{bytes:?}");
    }
}
