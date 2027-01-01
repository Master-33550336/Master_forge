//! Prepared bytes and source spans. Expected values here are hand-written.
use mf_data::records::{Error, FieldSchema, Frames, Framing, Number, duplicate_key};
use mf_types::ObjectType;
use std::io::{BufReader, Read};

const TEXT_A: &[u8] = include_bytes!("fixtures/text.0");
const TEXT_B: &[u8] = include_bytes!("fixtures/text.1");
const NUM_A: &[u8] = include_bytes!("fixtures/numbers.0");
const NUM_B: &[u8] = include_bytes!("fixtures/numbers.1");

#[test]
fn lines_keep_raw_ranges_across_every_split() {
    let source = [TEXT_A, TEXT_B].concat();
    type Line = (usize, usize, Result<&'static [u8], Error>);
    let rows: &[Line] = &[
        (0, 4, Ok(b"abc")),
        (4, 9, Ok(b"abc")),
        (9, 10, Ok(b"")),
        (10, 15, Ok("λZ".as_bytes())),
        (15, 17, Err(Error::MalformedText)),
        (17, 21, Err(Error::LoneCr)),
    ];
    for split in 0..=source.len() {
        let input = source[..split].chain(&source[split..]);
        let mut reader = Frames::new(BufReader::new(input), Framing::Lines, 5);
        for (ordinal, &(start, end, expected)) in rows.iter().enumerate() {
            let row = reader.next_frame().unwrap().unwrap();
            assert_eq!(row.ordinal, ordinal as u64);
            assert_eq!(row.span, start as u64..end as u64);
            assert_eq!(row.raw, &source[start..end]);
            assert_eq!(row.text(), expected);
        }
        assert!(reader.next_frame().unwrap().is_none());
    }
}

#[test]
fn no_extra_line_or_delimiter_loss() {
    for &(input, count) in &[(b"".as_slice(), 0), (b"\n", 1), (b"\n\n", 2), (b"\r\n", 1)] {
        let mut reader = Frames::new(input, Framing::Lines, 2);
        for _ in 0..count {
            assert_eq!(reader.next_frame().unwrap().unwrap().text().unwrap(), b"");
        }
        assert!(reader.next_frame().unwrap().is_none());
    }
    let mut reader = Frames::new(b"\r\r\n".as_slice(), Framing::Lines, 3);
    assert_eq!(
        reader.next_frame().unwrap().unwrap().text(),
        Err(Error::LoneCr)
    );
}

#[test]
fn an_overlong_record_or_a_read_error_never_becomes_a_shorter_record() {
    let mut reader = Frames::new(
        BufReader::with_capacity(1, b"ab\nrest".as_slice()),
        Framing::Lines,
        2,
    );
    assert_eq!(reader.next_frame().unwrap_err(), Error::Limit);
    assert_eq!(reader.next_frame().unwrap_err(), Error::Limit);
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("fixture read failure"))
        }
    }
    let mut reader = Frames::new(
        BufReader::new(b"abc".as_slice().chain(Broken)),
        Framing::Lines,
        10,
    );
    assert_eq!(reader.next_frame().unwrap_err(), Error::Read);
    assert_eq!(reader.next_frame().unwrap_err(), Error::Read);
}

#[test]
fn duplicate_key_is_the_raw_blake3_of_normalized_bytes() {
    let mut reader = Frames::new(TEXT_A, Framing::Lines, 5);
    for _ in 0..2 {
        let row = reader.next_frame().unwrap().unwrap();
        assert_eq!(
            duplicate_key(row.text().unwrap()),
            *blake3::hash(b"abc").as_bytes()
        );
    }
}

fn bytes(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn numbers_preserve_word_bits_and_shape_even_across_a_split_word() {
    let mut reader = Frames::new(BufReader::new(NUM_A.chain(NUM_B)), Framing::Fixed(16), 16);
    let row = reader.next_frame().unwrap().unwrap();
    assert_eq!(row.span, 0..16);
    let encoded = Number::F32.encode(&[2, 2], row.raw, true, 256).unwrap();
    assert_eq!(
        encoded,
        bytes(concat!(
            "0400000000000000",
            "09000000000000006e756d657269632f31",
            "0300000000000000663332",
            "28000000000000000200000000000000",
            "08000000000000000200000000000000",
            "08000000000000000200000000000000",
            "100000000000000000000000000000800000803f000020c0"
        ))
    );
    assert_eq!(
        Number::F32
            .encode(&[2, 2], row.raw, true, encoded.len())
            .unwrap(),
        encoded
    );
    assert_eq!(
        Number::F32.encode(&[2, 2], row.raw, true, encoded.len() - 1),
        Err(Error::Limit)
    );
    assert!(reader.next_frame().unwrap().is_none());
    let pos = Number::F32
        .encode(&[], &0f32.to_le_bytes(), true, 128)
        .unwrap();
    let neg = Number::F32
        .encode(&[], &(-0f32).to_le_bytes(), true, 128)
        .unwrap();
    assert_ne!(duplicate_key(&pos), duplicate_key(&neg));
}

#[test]
fn a_truncated_tail_is_incomplete_and_never_a_row() {
    let short = include_bytes!("fixtures/short.f32").as_slice();
    let mut rows = Frames::new(
        BufReader::new(NUM_A.chain(NUM_B).chain(short)),
        Framing::Fixed(16),
        16,
    );
    assert_eq!(rows.next_frame().unwrap().unwrap().span, 0..16);
    assert_eq!(rows.next_frame().unwrap_err(), Error::Incomplete);
    assert_eq!(rows.next_frame().unwrap_err(), Error::Incomplete);
    let mut invalid = Frames::new(short, Framing::Fixed(0), 16);
    assert_eq!(invalid.next_frame().unwrap_err(), Error::Width);
    let mut limited = Frames::new(short, Framing::Fixed(16), 15);
    assert_eq!(limited.next_frame().unwrap_err(), Error::Limit);
    assert_eq!(
        Number::F32.encode(&[2, 2], short, true, 256),
        Err(Error::Width)
    );
    assert_eq!(
        Number::F32.encode(&[u64::MAX, 2], &[], true, 256),
        Err(Error::Width)
    );
    assert_eq!(
        Number::F64.encode(&[1], &f64::INFINITY.to_le_bytes(), true, 128),
        Err(Error::NonFinite)
    );
    let nan = 0x7fc00042u32.to_le_bytes();
    assert_eq!(
        Number::F32.encode(&[], &nan, true, 128),
        Err(Error::NonFinite)
    );
    assert!(
        Number::F32
            .encode(&[], &nan, false, 128)
            .unwrap()
            .ends_with(&nan)
    );
}

#[test]
fn optional_fields_preserve_order_and_distinguish_empty_from_absent() {
    let schema = include_bytes!("fixtures/schema");
    let id = ObjectType::BLOB.id_of(schema);
    let frozen = FieldSchema::new(schema, 2);
    let mut rows = Frames::new(
        include_bytes!("fixtures/fields").as_slice(),
        Framing::Lines,
        4,
    );
    let a = "1500000000000000010000000100000000000000010000000000000061";
    let b = "1500000000000000010000000100000000000000010000000000000062";
    let absent = "0c00000000000000000000000000000000000000";
    let empty = "14000000000000000100000001000000000000000000000000000000";
    for (span, length, first, second) in [
        (0..4, "4200000000000000", a, b),
        (4..8, "3900000000000000", a, absent),
        (8..12, "3000000000000000", absent, absent),
        (12..15, "4100000000000000", a, empty),
    ] {
        let row = rows.next_frame().unwrap().unwrap();
        assert_eq!(row.span, span);
        let values: Vec<_> = row
            .text()
            .unwrap()
            .split(|b| *b == b'\t')
            .map(|v| (v != b"-").then_some(v))
            .collect();
        let encoded = frozen.encode(id, &values, 256).unwrap();
        let expected = bytes(&format!(
            "030000000000000008000000000000006669656c64732f312000000000000000{id}{length}0200000000000000{first}{second}"
        ));
        assert_eq!(encoded, expected);
        assert_eq!(
            frozen.encode(id, &values, encoded.len() - 1),
            Err(Error::Limit)
        );
    }
    let bad = rows.next_frame().unwrap().unwrap();
    assert_eq!(bad.span, 15..17);
    assert_eq!(
        frozen.encode(id, &[Some(bad.text().unwrap())], 256),
        Err(Error::FieldCount)
    );
    assert!(rows.next_frame().unwrap().is_none());
    assert_eq!(
        frozen.encode(id, &[None, None, None], 256),
        Err(Error::FieldCount)
    );
    let other = ObjectType::BLOB.id_of(b"right\tleft\n");
    assert_eq!(
        frozen.encode(other, &[Some(b"a"), Some(b"b")], 256),
        Err(Error::Schema)
    );
}
