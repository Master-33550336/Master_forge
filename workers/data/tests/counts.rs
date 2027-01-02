//! Count each framed row once. A reason may occur in either disposition.
use mf_data::counts::{Counts, Row};
use mf_types::records::{Disposition, ReasonCount, Set};

#[test]
fn separate_dispositions_and_merge_repeated_reasons() {
    let mut counts = Counts::default();
    for row in [
        Row::Accepted,
        Row::Rejected("invalid"),
        Row::Quarantined("invalid"),
        Row::Accepted,
        Row::Rejected("invalid"),
        Row::Accepted,
    ] {
        counts.record(row).unwrap();
    }
    let totals = counts.finish();
    assert_eq!(totals.framed, 6);
    assert_eq!(totals.accepted, 3);
    assert_eq!(totals.rejected, 2);
    assert_eq!(totals.quarantined, 1);
    assert_eq!(
        totals.reasons,
        Set(vec![
            ReasonCount {
                disposition: Disposition::Rejected,
                reason: "invalid".into(),
                count: 2
            },
            ReasonCount {
                disposition: Disposition::Quarantined,
                reason: "invalid".into(),
                count: 1
            },
        ])
    );
}

#[test]
fn reason_order_is_independent_of_arrival() {
    let long = "x".repeat(256);
    let mut counts = Counts::default();
    counts.record(Row::Quarantined("a")).unwrap();
    counts.record(Row::Rejected("aa")).unwrap();
    counts.record(Row::Rejected("z")).unwrap();
    counts.record(Row::Rejected(&long)).unwrap();
    // The encoded length precedes each string and compares little-endian.
    let totals = counts.finish();
    let reasons: Vec<_> = totals.reasons.0.iter().map(|r| r.reason.as_str()).collect();
    assert_eq!(reasons, [long.as_str(), "z", "aa", "a"]);
}

#[test]
fn a_short_final_fragment_does_not_inflate_the_quarantine_ratio() {
    use mf_data::records::{Error, Frames, Framing};
    let input = [
        include_bytes!("fixtures/numbers.0").as_slice(),
        include_bytes!("fixtures/numbers.1").as_slice(),
        include_bytes!("fixtures/short.f32").as_slice(),
    ]
    .concat();
    let mut rows = Frames::new(input.as_slice(), Framing::Fixed(16), 16);
    let mut counts = Counts::default();
    let result = loop {
        match rows.next_frame() {
            Ok(Some(_)) => counts.record(Row::Accepted).unwrap(),
            Ok(None) => break Ok(()),
            Err(e) => break Err(e),
        }
    };
    assert_eq!(result, Err(Error::Incomplete));
    let totals = counts.finish();
    assert_eq!(totals.framed, 1);
    assert_eq!(totals.accepted, 1);
    assert_eq!(totals.rejected, 0);
    assert_eq!(totals.quarantined, 0);
    assert!(totals.reasons.0.is_empty());
}

#[test]
fn supplied_order_covers_every_framed_row_even_when_skipped_later() {
    use mf_types::records::{DataSource, Occurrence, RecipeError as OrderError, SuppliedOrder};
    fn verify_order<const N: usize>(
        input: [([u8; 32], &str, u64); N],
        rows: &[Occurrence],
    ) -> Result<(), OrderError> {
        let sources = input.map(|(revision, split, n)| {
            (
                DataSource {
                    revision,
                    split: split.into(),
                    content: [0; 32],
                    licence: None,
                    purposes: Set(vec![]),
                    locality: [0; 32],
                },
                n,
            )
        });
        SuppliedOrder {
            occurrences: rows.to_vec(),
        }
        .check_coverage(sources.iter().map(|(s, n)| (s, *n)))
    }
    let inventory = [
        ([1; 32], "train", 2),
        ([1; 32], "dev", 1),
        ([2; 32], "dev", 0),
    ];
    let row = |split: &str, ordinal| Occurrence {
        revision: [1; 32],
        split: split.into(),
        ordinal,
    };
    let ordered = [row("dev", 0), row("train", 1), row("train", 0)];
    assert_eq!(verify_order(inventory, &ordered), Ok(()));
    assert_eq!(verify_order(inventory, &ordered[1..]), Err(OrderError::Gap));
    assert_eq!(
        verify_order([inventory[0], inventory[0]], &ordered),
        Err(OrderError::DuplicateSource)
    );
    for (replacement, error) in [
        (row("train", 1), OrderError::DuplicateOccurrence),
        (row("other", 0), OrderError::UnknownSplit),
        (row("dev", 1), OrderError::Unframed),
        (row("dev", u64::MAX), OrderError::Unframed),
        (
            Occurrence {
                revision: [2; 32],
                ..row("dev", 0)
            },
            OrderError::Unframed,
        ),
        (
            Occurrence {
                revision: [7; 32],
                ..row("dev", 0)
            },
            OrderError::UnknownSplit,
        ),
    ] {
        let mut changed = ordered.clone();
        changed[0] = replacement;
        assert_eq!(verify_order(inventory, &changed), Err(error));
    }
    assert_eq!(
        verify_order([([2; 32], "train", u64::MAX)], &[]),
        Err(OrderError::Gap)
    );
}
