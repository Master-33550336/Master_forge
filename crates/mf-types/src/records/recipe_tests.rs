use super::*;

#[test]
fn exact_purpose_pairs_and_normalization_only() {
    for (text, id) in [("training", 1), ("evaluation", 2)] {
        assert_eq!(Purpose::id_for(text), Ok(id));
        assert_eq!(Purpose::text_for(id), Ok(text));
        let purpose = Purpose {
            text: text.into(),
            id,
        };
        let mut raw = purpose.encode(128, 8).unwrap();
        assert_eq!(Purpose::decode(&raw, 128, 8), Ok(purpose));
        let i = raw.len() - 8;
        for bad in [0, 3 - id, 3] {
            raw[i..].copy_from_slice(&bad.to_le_bytes());
            assert!(Purpose::decode(&raw, 128, 8).is_err());
            assert!(
                Purpose {
                    text: text.into(),
                    id: bad
                }
                .encode(128, 8)
                .is_err()
            );
        }
    }
    assert_eq!(
        Purpose::text_for(u64::MAX),
        Err(RecipeError::UnknownPurposeId)
    );
    for text in ["", "Training", "training ", "test"] {
        assert_eq!(Purpose::id_for(text), Err(RecipeError::UnknownPurposeText));
        assert!(
            Purpose {
                text: text.into(),
                id: 1
            }
            .encode(128, 8)
            .is_err()
        );
    }
    let identity = Normalization {
        transform: "identity".into(),
    };
    let mut raw = identity.encode(128, 8).unwrap();
    assert_eq!(Normalization::decode(&raw, 128, 8), Ok(identity));
    *raw.last_mut().unwrap() = b'Y';
    assert_eq!(
        Normalization::decode(&raw, 128, 8),
        Err(Reason::UnknownNormalization)
    );
    let bad = Normalization {
        transform: "NFC".into(),
    };
    assert_eq!(bad.check(), Err(RecipeError::UnknownNormalization));
    assert!(bad.encode(128, 8).is_err());
}

fn layout() -> Box<NumericLayout> {
    Box::new(NumericLayout {
        dtype: "f64".into(),
        shape: vec![12],
    })
}

#[test]
fn decoded_kind_controls_all_pairings() {
    let csv = Transform {
        implementation: [9; 32],
        version: "csv→numeric/1".into(),
        settings: [7; 32],
        tokenizer_or_encoder: None,
    };
    let frames = [
        FrameKind::TextLines(None),
        FrameKind::Numeric(layout()),
        FrameKind::Structured([7; 32]),
        FrameKind::TextLines(Some(NonEmpty(vec!["quality".into()]))),
    ];
    let schemas = [
        SchemaKind::Text,
        SchemaKind::Numeric(layout()),
        SchemaKind::Fields(NonEmpty(vec!["quality".into()])),
    ];
    for (i, frame) in frames.iter().enumerate() {
        for (j, schema) in schemas.iter().enumerate() {
            assert_eq!(frame.check_pairing(&[], schema).is_ok(), i == j);
            assert_eq!(
                frame
                    .check_pairing(std::slice::from_ref(&csv), schema)
                    .is_ok(),
                (i, j) == (3, 1)
            );
        }
    }
    let mut bad = csv;
    bad.version = "csv→numeric/2".into();
    assert_eq!(
        frames[3].check_pairing(&[bad], &schemas[1]),
        Err(RecipeError::UnknownTransform)
    );
    for (dtype, width) in [("f32", 12), ("f64", 11)] {
        let mut other = layout();
        other.dtype = dtype.into();
        other.shape = vec![width];
        assert_eq!(
            frames[1].check_pairing(&[], &SchemaKind::Numeric(other)),
            Err(RecipeError::NumericLayout)
        );
    }
    let empty = SchemaKind::Fields(NonEmpty(vec![]));
    assert_eq!(
        frames[2].check_pairing(&[], &empty),
        Err(RecipeError::EmptyFields)
    );
    assert_eq!(
        OrderedSchema { kind: empty }.encode(256, 16),
        Err(Reason::EmptyFields)
    );
    let bad_header = FrameKind::TextLines(Some(NonEmpty(vec![])));
    assert!(Framing { kind: bad_header }.encode(256, 16).is_err());
}

fn occurrence(split: &str, ordinal: u64) -> Occurrence {
    Occurrence {
        revision: [1; 32],
        split: split.into(),
        ordinal,
    }
}

#[test]
fn supplied_order_checks_each_framed_ordinal_once() {
    let source = |split: &str| DataSource {
        revision: [1; 32],
        split: split.into(),
        content: [2; 32],
        licence: None,
        purposes: Set(vec![]),
        locality: [0; 32],
    };
    let a = source("a");
    let b = source("b");
    let counts = [(&a, 2), (&b, 1)];
    let mut order = SuppliedOrder {
        occurrences: vec![occurrence("a", 1), occurrence("b", 0), occurrence("a", 0)],
    };
    let bytes = order.encode(1024, 16).unwrap();
    assert_eq!(SuppliedOrder::decode(&bytes, 1024, 16), Ok(order.clone()));
    assert_eq!(order.check_coverage(counts), Ok(()));
    assert_eq!(
        order.check_coverage([(&a, 2), (&a, 1)]),
        Err(RecipeError::DuplicateSource)
    );
    order.occurrences.pop();
    assert_eq!(order.check_coverage(counts), Err(RecipeError::Gap));
    order.occurrences.push(occurrence("c", 0));
    assert_eq!(order.check_coverage(counts), Err(RecipeError::UnknownSplit));
    order.occurrences[2] = occurrence("b", 1);
    assert_eq!(order.check_coverage(counts), Err(RecipeError::Unframed));
    order.occurrences[2] = occurrence("b", 0);
    assert_eq!(
        order.check_coverage(counts),
        Err(RecipeError::DuplicateOccurrence)
    );
    assert_eq!(order.encode(1024, 16), Err(Reason::Duplicate));
}

#[test]
fn report_uses_exact_counts_and_reason_pairs() {
    let mut report = ValidationReport {
        ordered_schema: [3; 32],
        framed: 3,
        accepted: 1,
        rejected: 1,
        quarantined: 1,
        reasons: Set(vec![
            ReasonCount {
                disposition: Disposition::Rejected,
                reason: "shape".into(),
                count: 1,
            },
            ReasonCount {
                disposition: Disposition::Quarantined,
                reason: "invalid_decimal".into(),
                count: 1,
            },
        ]),
        input_complete: false,
    };
    let bytes = report.encode(1024, 16).unwrap();
    assert_eq!(
        ValidationReport::decode(&bytes, 1024, 16),
        Ok(report.clone())
    );
    for change in 0..6 {
        let mut v = report.clone();
        match change {
            0 => v.framed = 2,
            1 => v.accepted = u64::MAX,
            2 => v.reasons.0[1].count = 0,
            3 => v.reasons.0[0].reason = "invalid_decimal".into(),
            4 => v.reasons.0[1].reason = "schema_reference".into(),
            _ => v.reasons.0[1].reason = "other".into(),
        }
        assert!(v.encode(1024, 16).is_err());
    }
    report.reasons.0[0].reason = "field_count".into();
    report.reasons.0[1].reason = "field_count".into();
    assert!(report.encode(1024, 16).is_ok());
}

#[test]
fn restricted_shard_and_dedup_totals_are_checked() {
    let mut shard = QuarantineShard {
        rows: vec![QuarantineRow {
            occurrence: occurrence("a", 0),
            raw_start: 10,
            raw_end: 12,
            raw: vec![255, 10].into(),
            reason: "invalid_utf8".into(),
            disposition: Disposition::Quarantined,
        }],
    };
    let bytes = shard.encode(512, 16).unwrap();
    assert_eq!(
        Record::decode(&bytes, 512, 16).unwrap().name(),
        "Quarantine@1"
    );
    assert_eq!(QuarantineShard::decode(&bytes, 512, 16), Ok(shard.clone()));
    assert!(Record::schema("QuarantineShard@1").is_none());
    for end in [9, 11, 13] {
        shard.rows[0].raw_end = end;
        assert!(shard.encode(512, 16).is_err());
    }
    shard.rows[0].raw_end = 12;
    shard.rows[0].reason = "field_count".into();
    shard.rows[0].disposition = Disposition::Rejected;
    assert!(shard.encode(512, 16).is_err());
    shard.rows[0].disposition = Disposition::Quarantined;
    shard.rows[0].reason = "unknown".into();
    assert!(shard.encode(512, 16).is_err());
    for (accepted, unique, repeats, ok) in
        [(2, 1, 1, true), (1, 1, 1, false), (0, u64::MAX, 1, false)]
    {
        assert_eq!(
            DedupStats {
                accepted,
                unique,
                repeats
            }
            .encode(128, 8)
            .is_ok(),
            ok
        );
    }
}

#[test]
fn manifest_spec_requires_a_valid_explicit_tolerance() {
    let mut spec = ManifestSpec {
        sources: NonEmpty(vec![DataSource {
            revision: [1; 32],
            split: "train".into(),
            content: [2; 32],
            licence: Some([3; 32]),
            purposes: Set(vec!["training".into()]),
            locality: [4; 32],
        }]),
        transforms: vec![],
        framing: [5; 32],
        ordered_schema: [6; 32],
        normalization: [7; 32],
        supplied_order: [8; 32],
        shard_plan: ShardPlan {
            representation: Representation::U16,
            max_elements: 3,
            parquet_profile: None,
        },
        tolerance: Fraction {
            numerator: 0,
            denominator: 1,
        },
    };
    let bytes = spec.encode(1024, 16).unwrap();
    assert_eq!(ManifestSpec::decode(&bytes, 1024, 16), Ok(spec.clone()));
    for (numerator, denominator) in [(0, 0), (2, 1)] {
        spec.tolerance = Fraction {
            numerator,
            denominator,
        };
        assert_eq!(spec.encode(1024, 16), Err(Reason::Malformed));
        let mut invalid = bytes.clone();
        // Tolerance precedes the length and bytes of the nested plan.
        let n = invalid.len() - 8 - spec.shard_plan.encode(1024, 16).unwrap().len();
        invalid[n - 24..n - 16].copy_from_slice(&numerator.to_le_bytes());
        invalid[n - 8..n].copy_from_slice(&denominator.to_le_bytes());
        assert_eq!(
            ManifestSpec::decode(&invalid, 1024, 16),
            Err(Reason::Malformed)
        );
    }
    spec.tolerance = Fraction {
        numerator: u64::MAX,
        denominator: u64::MAX,
    };
    assert!(spec.encode(1024, 16).is_ok());
}

#[test]
fn reasons_are_closed_per_disposition() {
    for (reason, rejected, quarantined) in [
        ("schema_reference", true, false),
        ("dtype", true, false),
        ("shape", true, false),
        ("field_count", true, true),
        ("invalid_layout", false, true),
        ("invalid_utf8", false, true),
        ("lone_cr", false, true),
        ("invalid_decimal", false, true),
        ("non_finite", false, true),
        ("", false, false),
        ("SHAPE", false, false),
    ] {
        assert_eq!(Disposition::Rejected.allows_reason(reason), rejected);
        assert_eq!(Disposition::Quarantined.allows_reason(reason), quarantined);
    }
}

#[test]
fn rejected_reason_counts_must_not_wrap_to_zero() {
    let rejected = |reason: &str, count| ReasonCount {
        disposition: Disposition::Rejected,
        reason: reason.into(),
        count,
    };
    let reasons = Set(vec![rejected("dtype", u64::MAX), rejected("shape", 1)]);
    // Both distinct reasons are in canonical order. Only the sum is invalid.
    let bytes = encode(&reasons, 512, 16).unwrap();
    assert_eq!(Set::<ReasonCount>::read(&bytes, 16), Ok(reasons.clone()));
    assert_eq!(reasons.check_counts(0, 0, 0, 0), Err(Reason::Malformed));
}
