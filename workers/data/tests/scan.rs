use mf_data::records::{Decoder, Error, FieldSchema, Number, scan};
use mf_types::{ObjectType, records::Completeness};
use std::io::{BufReader, Read};

#[test]
fn text_counts_and_quarantine_follow_original_spans() {
    let a = include_bytes!("fixtures/text.0").as_slice();
    let b = include_bytes!("fixtures/text.1").as_slice();
    let mut spans = vec![];
    let report = scan(
        BufReader::with_capacity(1, a.chain(b)),
        Decoder::Utf8,
        5,
        |row| {
            spans.push((row.ordinal, row.span));
            if row.ordinal == 4 {
                assert_eq!(row.normalized, Err(Error::MalformedText));
                assert_eq!(row.raw, b"\xff\n");
            } else {
                assert!(row.normalized.is_ok());
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(report.completeness, Completeness::Complete);
    assert_eq!(report.totals.framed, 6);
    assert_eq!(report.totals.accepted, 5);
    assert_eq!(report.totals.quarantined, 1);
    assert_eq!(report.totals.rejected, 0);
    assert_eq!(report.totals.reasons.0[0].count, 1);
    assert_eq!(
        spans,
        [
            (0, 0..4),
            (1, 4..9),
            (2, 9..10),
            (3, 10..15),
            (4, 15..17),
            (5, 17..21)
        ]
    );
}

#[test]
fn wine_header_is_checked_before_row_zero_and_never_counted() {
    let decoder = Decoder::Wine(&["a", "b"]);
    for bad in [b"".as_slice(), b"1;2\n", b"\"b\";\"a\"\n1;2", b"\xff\n"] {
        assert!(matches!(
            scan(bad, decoder, 256, |_| panic!("bad header")),
            Err(Error::Header)
        ));
    }
    let rows = b"\"a\";\"b\"\r\n1;2\n-0;0.1\n;2\n3;4";
    let mut seen = vec![];
    let result = scan(rows.as_slice(), decoder, 256, |row| {
        seen.push((row.ordinal, row.span));
        if row.ordinal == 2 {
            assert_eq!(row.normalized, Err(Error::Decimal));
        } else {
            assert!(row.normalized.is_ok());
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, [(0, 9..13), (1, 13..20), (2, 20..23), (3, 23..26)]);
    assert_eq!(result.totals.framed, 4);
    assert_eq!(result.totals.quarantined, 1);
    assert_eq!(result.totals.accepted, 3);
    assert_eq!(result.completeness, Completeness::Complete);
}

#[test]
fn partial_numeric_and_structured_data_never_become_a_complete_source() {
    let numeric = Decoder::Numeric {
        dtype: Number::F32,
        shape: &[2, 2],
        finite_only: true,
    };
    let input = [
        include_bytes!("fixtures/numbers.0").as_slice(),
        include_bytes!("fixtures/numbers.1").as_slice(),
        include_bytes!("fixtures/short.f32").as_slice(),
    ]
    .concat();
    let schema = FieldSchema::new(b"single", 1);
    let mut fields = schema
        .encode(ObjectType::BLOB.id_of(b"single"), &[None], 256)
        .unwrap();
    fields.extend_from_slice(&[3, 0]);
    for (bytes, decoder) in [(&input, numeric), (&fields, Decoder::Structured(&schema))] {
        let mut seen = 0;
        let report = scan(bytes.as_slice(), decoder, 256, |row| {
            assert!(row.normalized.is_ok());
            seen += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 1);
        assert_eq!(report.completeness, Completeness::Incomplete);
        assert_eq!(report.totals.framed, 1);
        assert_eq!(report.totals.quarantined, 0);
    }
}

#[test]
fn limits_schema_mismatch_and_output_failure_abort_the_scan() {
    let numeric = Decoder::Numeric {
        dtype: Number::F64,
        shape: &[u64::MAX],
        finite_only: true,
    };
    assert!(matches!(
        scan(b"".as_slice(), numeric, 64, |_| Ok(())),
        Err(Error::Width)
    ));
    assert!(matches!(
        scan(b"some\n".as_slice(), Decoder::Utf8, 4, |_| Ok(())),
        Err(Error::Limit)
    ));
    assert!(matches!(
        scan(b"x\n".as_slice(), Decoder::Utf8, 4, |_| Err(Error::Read)),
        Err(Error::Read)
    ));
    let schema = FieldSchema::new(b"single", 1);
    let row = schema
        .encode(ObjectType::BLOB.id_of(b"single"), &[None], 256)
        .unwrap();
    let other = FieldSchema::new(b"other", 1);
    assert!(matches!(
        scan(
            row.as_slice(),
            Decoder::Structured(&other),
            256,
            |_| panic!("wrong schema")
        ),
        Err(Error::Schema)
    ));
}
