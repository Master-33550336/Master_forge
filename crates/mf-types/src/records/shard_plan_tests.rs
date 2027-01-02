use super::*;
use crate::Reason::*;

fn parquet(limit: u64) -> ShardPlan {
    ShardPlan {
        representation: Representation::Parquet,
        max_elements: limit,
        parquet_profile: Some(ParquetProfile::id_v1().unwrap()),
    }
}

fn numeric(dtype: &str, shape: &[u64]) -> SchemaKind {
    SchemaKind::Numeric(Box::new(NumericLayout {
        dtype: dtype.into(),
        shape: shape.to_vec(),
    }))
}

#[test]
fn plan_requires_the_profile_only_for_parquet() {
    let plan = parquet(1);
    let mut wrong = plan.parquet_profile.unwrap();
    wrong[31] ^= 1;
    for (representation, limit, profile, reason) in [
        (
            Representation::Parquet,
            0,
            plan.parquet_profile,
            ZeroShardLimit,
        ),
        (Representation::Parquet, 1, None, MissingParquetProfile),
        (Representation::Parquet, 1, Some(wrong), WrongParquetProfile),
        (
            Representation::U16,
            1,
            plan.parquet_profile,
            UnexpectedParquetProfile,
        ),
        (
            Representation::U32,
            1,
            plan.parquet_profile,
            UnexpectedParquetProfile,
        ),
    ] {
        let invalid = ShardPlan {
            representation,
            max_elements: limit,
            parquet_profile: profile,
        };
        assert_eq!(invalid.encode(1024, 16), Err(reason));
        assert_eq!(invalid.check_schema(&SchemaKind::Text), Err(reason));
    }
}

#[test]
fn only_the_exact_token_type_matches() {
    for (representation, dtype) in [(Representation::U16, "u16"), (Representation::U32, "u32")] {
        let plan = ShardPlan {
            representation,
            max_elements: u64::MAX,
            parquet_profile: None,
        };
        for other in ["u16", "u32", "U16", "i32", "f64"] {
            assert_eq!(
                plan.check_schema(&numeric(other, &[4])),
                if dtype == other {
                    Ok(())
                } else {
                    Err(TokenDtypeMismatch)
                }
            );
        }
        for kind in [
            SchemaKind::Text,
            SchemaKind::Fields(NonEmpty(vec!["id".into()])),
        ] {
            assert_eq!(plan.check_schema(&kind), Err(RecordNeedsParquet));
            assert_eq!(parquet(1).check_schema(&kind), Ok(()));
        }
    }
}

fn span(row: u64, record_offset: u64, shard_offset: u64, length: u64) -> RecordSpan {
    RecordSpan {
        occurrence: Occurrence {
            revision: [7; 32],
            split: "train".into(),
            ordinal: row,
        },
        raw_start: row * 8,
        raw_end: row * 8 + 8,
        record_offset,
        shard_offset,
        length,
    }
}

fn shard(elements: u64, spans: Vec<RecordSpan>) -> Shard {
    Shard {
        content: [0; 32],
        representation: Representation::Parquet,
        elements,
        spans,
    }
}

fn manifest() -> (ManifestSpec, DataManifest) {
    let spec = ManifestSpec {
        sources: NonEmpty(vec![DataSource {
            revision: [7; 32],
            split: "train".into(),
            content: [1; 32],
            licence: None,
            purposes: Set(vec![]),
            locality: [2; 32],
        }]),
        transforms: vec![],
        framing: [3; 32],
        ordered_schema: [4; 32],
        normalization: [5; 32],
        supplied_order: [6; 32],
        tolerance: Fraction {
            numerator: 0,
            denominator: 1,
        },
        shard_plan: parquet(2),
    };
    let manifest = DataManifest {
        sources: spec.sources.clone(),
        transforms: vec![],
        framing: spec.framing,
        ordered_schema: spec.ordered_schema,
        normalization: spec.normalization,
        supplied_order: spec.supplied_order,
        shard_plan: spec.shard_plan.clone(),
        shards: vec![
            shard(2, vec![span(0, 0, 0, 0), span(2, 0, 0, 2)]),
            shard(2, vec![span(2, 2, 0, 1), span(1, 0, 1, 1)]),
        ],
        validation: Validation {
            framed: 3,
            accepted: 3,
            rejected: 0,
            quarantined: 0,
            reasons: Set(vec![]),
            quarantine: None,
            completeness: Completeness::Complete,
            tolerance: spec.tolerance.clone(),
            report: [8; 32],
        },
        dedup: Dedup {
            parameters: [9; 32],
            normalized_keys: [10; 32],
            statistics: [11; 32],
        },
        licence_set: Set(vec![]),
        bytes_per_unit: None,
        scored_bytes: None,
    };
    (spec, manifest)
}

fn accepted(row: &RecordSpan) -> AcceptedRow<'_> {
    AcceptedRow {
        occurrence: &row.occurrence,
        raw_start: row.raw_start,
        raw_end: row.raw_end,
        elements: row.length,
    }
}

#[test]
fn exact_cuts_and_empty_rows_follow_supplied_order() {
    let (spec, mut m) = manifest();
    let rows = [span(0, 0, 0, 0), span(2, 0, 0, 3), span(1, 0, 0, 1)];
    let check = |m: &DataManifest, rows: &[RecordSpan]| {
        m.check_shards(&spec, &SchemaKind::Text, rows.iter().map(accepted))
    };
    assert_eq!(check(&m, &rows), Ok(()));
    let raw = m.encode(4096, 32).unwrap();
    assert_eq!(DataManifest::decode(&raw, 4096, 32), Ok(m.clone()));
    assert_eq!(check(&m, &rows[..2]), Err(WrongRowOrder));
    assert_eq!(
        check(&m, &[rows.as_slice(), &rows[..1]].concat()),
        Err(WrongRowOrder)
    );
    let mut wrong = rows.clone();
    wrong.swap(1, 2);
    assert_eq!(check(&m, &wrong), Err(WrongRowOrder));
    wrong = rows.clone();
    wrong[1].length = 4;
    assert_eq!(check(&m, &wrong), Err(RowLengthMismatch));
    wrong = rows.clone();
    wrong[1].raw_end += 1;
    assert_eq!(check(&m, &wrong), Err(WrongRawRange));
    m.shards.push(shard(0, vec![]));
    assert_eq!(check(&m, &rows), Err(ShardWithoutSpans));
    m.shards[2].spans.push(span(3, 0, 0, 0));
    m.validation.accepted += 1;
    m.validation.framed += 1;
    assert_eq!(
        check(&m, &[rows.as_slice(), &[span(3, 0, 0, 0)]].concat()),
        Ok(())
    );
}

#[test]
fn compare_plans_even_when_cuts_would_agree() {
    let (mut spec, mut m) = manifest();
    m.shards = vec![shard(1, vec![span(0, 0, 0, 1)])];
    m.validation.accepted = 1;
    m.validation.framed = 1;
    let row = span(0, 0, 0, 1);
    spec.shard_plan.max_elements += 1;
    assert_eq!(
        m.check_shards(&spec, &SchemaKind::Text, [accepted(&row)]),
        Err(ShardPlanMismatch)
    );
    spec.shard_plan = ShardPlan {
        representation: Representation::U16,
        max_elements: 1,
        parquet_profile: None,
    };
    m.shard_plan = spec.shard_plan.clone();
    m.shards[0].representation = Representation::U16;
    let check = |shape: &[u64]| m.check_shards(&spec, &numeric("u16", shape), [accepted(&row)]);
    assert_eq!(check(&[]), Ok(()));
    assert_eq!(check(&[1, 1]), Ok(()));
    assert_eq!(check(&[2]), Err(TokenCountMismatch));
    assert_eq!(check(&[u64::MAX, u64::MAX]), Err(TokenCountMismatch));
    m.shards = vec![Shard {
        representation: Representation::U16,
        ..shard(0, vec![span(0, 0, 0, 0)])
    }];
    assert_eq!(
        m.check_shards(
            &spec,
            &numeric("u16", &[u64::MAX, 2, 0]),
            [accepted(&span(0, 0, 0, 0))]
        ),
        Ok(())
    );
}

#[test]
fn check_each_span_and_cut_on_write_and_at_use() {
    let (spec, m) = manifest();
    for (reason, change) in [
        (ShardRepresentationMismatch, 0),
        (ShardWithoutSpans, 1),
        (WrongShardCut, 2),
        (WrongShardCut, 3),
        (WrongShardCut, 4),
        (WrongShardCut, 5),
        (ShardSizeMismatch, 6),
        (ShardOffsetMismatch, 7),
        (RecordOffsetMismatch, 8),
        (WrongRawRange, 9),
        (WrongRawRange, 10),
        (EmptyRowSplit, 11),
        (RepeatedRow, 12),
        (AcceptedCountMismatch, 13),
        (ShardOffsetMismatch, 14),
        (RecordOffsetMismatch, 15),
        (RecordOffsetMismatch, 16),
    ] {
        let mut bad = m.clone();
        let s = &mut bad.shards;
        match change {
            0 => s[0].representation = Representation::U32,
            1 => s[0].spans.clear(),
            2 => {
                s[0].elements = 1;
                s[0].spans[1].length = 1;
            }
            3 => s[0].spans[1].length = 3,
            4 => s[0].spans.push(span(3, 0, 2, 0)),
            5 => s[0].spans = vec![span(2, 0, 0, 1), span(2, 1, 1, 1)],
            6 => s[1].elements = 1,
            7 => s[1].spans[0].shard_offset = 1,
            8 => s[1].spans[0].record_offset = 1,
            9 => s[1].spans[1].raw_start = 17,
            10 => s[1].spans[0].raw_end += 1,
            11 => s[1].spans[0].length = 0,
            12 => s[1].spans[1] = span(0, 0, 1, 1),
            13 => {
                bad.validation.accepted = 2;
                bad.validation.framed = 2;
            }
            14 => s[1].spans[1].length = u64::MAX,
            15 => {
                bad.shard_plan.max_elements = u64::MAX;
                s[0] = shard(u64::MAX, vec![span(2, 0, 0, u64::MAX)]);
                s[1].spans[0].record_offset = u64::MAX;
            }
            _ => s[1].spans[1].record_offset = 1,
        }
        assert_eq!(bad.encode(4096, 32), Err(reason), "{change}");
        let mut matched = spec.clone();
        matched.shard_plan = bad.shard_plan.clone();
        let rows = [span(0, 0, 0, 0), span(2, 0, 0, 3), span(1, 0, 0, 1)];
        assert_eq!(
            bad.check_shards(&matched, &SchemaKind::Text, rows.iter().map(accepted)),
            Err(reason),
            "{change}"
        );
    }
}

#[test]
fn changing_both_plans_does_not_move_the_cuts() {
    let (mut spec, mut m) = manifest();
    let raw = m.encode(4096, 32).unwrap();
    let old = spec.shard_plan.encode(128, 8).unwrap();
    assert!(raw.ends_with(&old));

    // The declarations now agree but the first shard ends too soon.
    spec.shard_plan.max_elements = 3;
    m.shard_plan = spec.shard_plan.clone();
    assert_eq!(m.encode(4096, 32), Err(WrongShardCut));
    let rows = [span(0, 0, 0, 0), span(2, 0, 0, 3), span(1, 0, 0, 1)];
    assert_eq!(
        m.check_shards(&spec, &SchemaKind::Text, rows.iter().map(accepted)),
        Err(WrongShardCut)
    );
    let mut changed = raw[..raw.len() - old.len()].to_vec();
    changed.extend(spec.shard_plan.encode(128, 8).unwrap());
    assert_eq!(DataManifest::decode(&changed, 4096, 32), Err(WrongShardCut));
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(
        DataManifest::decode(&changed, 4096, 32),
        Err(WrongParquetProfile)
    );
}

#[test]
fn a_row_can_cross_several_cuts() {
    let (mut spec, mut m) = manifest();
    spec.shard_plan.max_elements = 1;
    m.shard_plan = spec.shard_plan.clone();
    m.shards = vec![
        shard(1, vec![span(0, 0, 0, 0), span(2, 0, 0, 1)]),
        shard(1, vec![span(2, 1, 0, 1)]),
        shard(1, vec![span(2, 2, 0, 1)]),
        shard(0, vec![span(1, 0, 0, 0)]),
    ];
    let rows = [span(0, 0, 0, 0), span(2, 0, 0, 3), span(1, 0, 0, 0)];
    assert_eq!(
        m.check_shards(&spec, &SchemaKind::Text, rows.iter().map(accepted)),
        Ok(())
    );
}
