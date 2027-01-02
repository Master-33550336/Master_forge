use mf_data::counts::Row;
use mf_data::records::{Decoder, Error, FieldSchema, Number, NumericSchema, scan};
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
            } else if row.ordinal == 5 {
                assert_eq!(row.normalized, Err(Error::LoneCr));
                assert_eq!(row.disposition, Row::Quarantined("lone_cr"));
            } else {
                assert!(row.normalized.is_ok());
            }
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(report.completeness, Completeness::Complete);
    assert_eq!(report.totals.framed, 6);
    assert_eq!(report.totals.accepted, 4);
    assert_eq!(report.totals.quarantined, 2);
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
    let decoder = Decoder::Wine {
        names: &["\"a\"", "\"b\""],
        expected: NumericSchema {
            dtype: Number::F64,
            shape: &[2],
        },
    };
    for bad in [
        b"".as_slice(),
        b"1;2\n",
        b"a;b\n1;2",
        b"\"a\";b\n1;2",
        b"\"b\";\"a\"\n1;2",
        b"\xff\n",
    ] {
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
        expected: NumericSchema {
            dtype: Number::F32,
            shape: &[2, 2],
        },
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
fn limits_and_output_failure_abort_the_scan() {
    let numeric = Decoder::Numeric {
        dtype: Number::F64,
        shape: &[u64::MAX],
        finite_only: true,
        expected: NumericSchema {
            dtype: Number::F64,
            shape: &[u64::MAX],
        },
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
}

#[test]
fn decoded_wrong_schema_is_rejected_without_a_normalized_payload() {
    let schema = FieldSchema::new(b"single", 1);
    let row = schema
        .encode(ObjectType::BLOB.id_of(b"single"), &[None], 256)
        .unwrap();
    let other = FieldSchema::new(b"other", 1);
    let mut seen = 0;
    let report = scan(row.as_slice(), Decoder::Structured(&other), 256, |record| {
        assert_eq!(record.raw, row);
        assert_eq!(record.normalized, Err(Error::Schema));
        assert!(matches!(record.disposition, Row::Rejected(_)));
        seen += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(seen, 1);
    assert_eq!(report.totals.framed, 1);
    assert_eq!(report.totals.rejected, 1);
    assert_eq!(report.totals.quarantined, 0);
    assert_eq!(report.totals.accepted, 0);
}

#[test]
fn malformed_layout_precedes_schema_rejection_and_all_rows_reconcile() {
    let id = ObjectType::BLOB.id_of(b"one");
    let schema = FieldSchema::new(b"one", 1);
    let good = schema.encode(id, &[None], 256).unwrap();
    let two = FieldSchema::new(b"one", 2)
        .encode(id, &[None, None], 256)
        .unwrap();
    let wrong = FieldSchema::new(b"else", 1)
        .encode(ObjectType::BLOB.id_of(b"else"), &[None], 256)
        .unwrap();
    let mut malformed = wrong.clone();
    // The option tag does not decode, even though the schema also differs.
    malformed[88] = 3;
    let joined = [good.clone(), two, malformed, wrong, good].concat();
    let mut seen = Vec::new();
    let report = scan(
        joined.as_slice(),
        Decoder::Structured(&schema),
        256,
        |row| {
            assert!(matches!(
                (row.ordinal, row.disposition),
                (0 | 4, Row::Accepted) | (1 | 3, Row::Rejected(_)) | (2, Row::Quarantined(_))
            ));
            seen.push((row.ordinal, row.normalized.err()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(
        seen,
        [
            (0, None),
            (1, Some(Error::FieldCount)),
            (2, Some(Error::Layout)),
            (3, Some(Error::Schema)),
            (4, None)
        ]
    );
    assert_eq!(report.completeness, Completeness::Complete);
    let t = report.totals;
    assert_eq!(
        (t.framed, t.accepted, t.rejected, t.quarantined),
        (5, 2, 2, 1)
    );
    assert_eq!(t.framed, t.accepted + t.rejected + t.quarantined);
    assert_eq!(t.reasons.0.len(), 3);
}

#[test]
fn lone_cr_is_quarantined_but_crlf_remains_a_delimiter() {
    let mut seen = vec![];
    let result = scan(
        BufReader::with_capacity(1, b"a\rb\nok\r\nlast\r".as_slice()),
        Decoder::Utf8,
        16,
        |row| {
            seen.push((row.span, row.disposition));
            if row.ordinal == 1 {
                assert_eq!(row.normalized, Ok(b"ok".as_slice()));
            } else {
                assert!(row.normalized.is_err());
            }
            Ok(())
        },
    )
    .unwrap();
    assert!(matches!(
        seen.as_slice(),
        [
            (_, Row::Quarantined(_)),
            (_, Row::Accepted),
            (_, Row::Quarantined(_))
        ]
    ));
    assert_eq!(result.totals.quarantined, 2);
    assert_eq!(result.totals.accepted, 1);
}

#[test]
fn numeric_temporaries_share_the_frame_allowance() {
    let layout = NumericSchema {
        dtype: Number::F64,
        shape: &[64],
    };
    let numeric = Decoder::Numeric {
        dtype: layout.dtype,
        shape: layout.shape,
        finite_only: true,
        expected: layout,
    };
    let data = [0; 512];
    assert!(matches!(
        scan(data.as_slice(), numeric, 900, |_| Ok(())),
        Err(Error::Limit)
    ));
    scan(data.as_slice(), numeric, 2048, |_| Ok(())).unwrap();
}
#[test]
fn csv_temporaries_share_the_frame_allowance() {
    let layout = NumericSchema {
        dtype: Number::F64,
        shape: &[64],
    };
    let names: Vec<_> = (0..64).map(|i| format!("x{i}")).collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let wine = Decoder::Wine {
        names: &refs,
        expected: layout,
    };
    // Direct encoding fits with a short row. An equally wide numeric
    // array cannot fit with a larger live CSV frame at the same limit.
    let short = format!("{}\n{}", names.join(";"), ["1"; 64].join(";"));
    let csv = format!("{}\n{}", names.join(";"), ["1.00000"; 64].join(";"));
    let complete = scan(short.as_bytes(), wine, 1000, |_| Ok(())).unwrap();
    assert_eq!(complete.totals.accepted, 1);
    assert!(matches!(
        scan(csv.as_bytes(), wine, 1000, |_| Ok(())),
        Err(Error::Limit)
    ));
    scan(csv.as_bytes(), wine, 2048, |_| Ok(())).unwrap();
}
