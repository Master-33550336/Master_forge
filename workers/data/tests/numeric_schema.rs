//! The input framing and the output record schema are separate declarations.
use mf_data::{
    counts::Row,
    records::{Decoder, Error, Number, NumericSchema, scan},
};
use mf_types::records::Completeness;
use std::io::{BufReader, Read};

#[test]
fn incompatible_raw_framing_refuses_the_spec_before_reading() {
    struct Unopened;
    impl Read for Unopened {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            panic!("refuse before reading any source byte")
        }
    }
    for expected in [
        NumericSchema {
            dtype: Number::F32,
            shape: &[12],
        },
        NumericSchema {
            dtype: Number::F64,
            shape: &[11],
        },
        NumericSchema {
            dtype: Number::F64,
            shape: &[3, 4],
        },
    ] {
        let decoder = Decoder::Numeric {
            dtype: Number::F64,
            shape: &[12],
            finite_only: true,
            expected,
        };
        assert!(matches!(
            scan(BufReader::new(Unopened), decoder, 256, |_| panic!(
                "unexpected row"
            )),
            Err(Error::Schema)
        ));
    }
}

#[test]
fn wine_schema_is_checked_only_after_successful_conversion() {
    let names = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"];
    let input = b"a;b;c;d;e;f;g;h;i;j;k;l\n0;1;2;3;4;5;6;7;8;9;10;11\n0;1;2;3;4;5;6;7;8;9;10\n";
    for (expected, reason) in [
        (
            NumericSchema {
                dtype: Number::F64,
                shape: &[12],
            },
            None,
        ),
        (
            NumericSchema {
                dtype: Number::F64,
                shape: &[11],
            },
            Some(Error::Shape),
        ),
        (
            NumericSchema {
                dtype: Number::F64,
                shape: &[2, 6],
            },
            Some(Error::Shape),
        ),
        (
            NumericSchema {
                dtype: Number::F32,
                shape: &[12],
            },
            Some(Error::Dtype),
        ),
    ] {
        let report = scan(
            input.as_slice(),
            Decoder::Wine {
                names: &names,
                expected,
            },
            256,
            |record| {
                if record.ordinal == 0 {
                    assert_eq!(record.normalized.err(), reason);
                    if reason.is_some() {
                        assert!(matches!(record.disposition, Row::Rejected(_)));
                    } else {
                        assert_eq!(record.disposition, Row::Accepted);
                    }
                } else {
                    assert_eq!(record.normalized, Err(Error::FieldCount));
                    assert!(matches!(record.disposition, Row::Quarantined(_)));
                }
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(report.completeness, Completeness::Complete);
        assert_eq!(report.totals.framed, 2);
        assert_eq!(report.totals.accepted, u64::from(reason.is_none()));
        assert_eq!(report.totals.rejected, u64::from(reason.is_some()));
        assert_eq!(report.totals.quarantined, 1);
    }
}
