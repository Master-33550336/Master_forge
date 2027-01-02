//! Identity controls for a single prepared structured row. Only the declared
//! fields enter the prepared source. The other digest references are held
//! constant here, without asserting that their evidence has been resolved.
use mf_data::records::{Decoder, FieldSchema, duplicate_key, scan};
use mf_types::{
    ObjectId, ObjectType,
    records::{
        Completeness, DataManifest, DataSource, Dedup, Fraction, NonEmpty, Occurrence,
        ParquetProfile, RecordSpan, Representation, Set, Shard, ShardPlan, Transform, Validation,
    },
};

fn subject(metadata: &[(&str, &[u8])], column: &str) -> ([u8; 32], DataManifest) {
    let id = ObjectType::BLOB.id_of(column.as_bytes());
    let schema = FieldSchema::new(column.as_bytes(), 1);
    let value = metadata
        .iter()
        .find(|(name, _)| *name == column)
        .map(|(_, v)| *v);
    let bytes = schema.encode(id, &[value], 256).unwrap();
    let mut key = None;
    let report = scan(bytes.as_slice(), Decoder::Structured(&schema), 256, |row| {
        key = Some(duplicate_key(row.normalized?));
        Ok(())
    })
    .unwrap();
    let totals = report.totals;
    let content = *ObjectType::BLOB.id_of(&bytes).as_bytes();
    let manifest = DataManifest {
        sources: NonEmpty(vec![DataSource {
            revision: [1; 32],
            split: "train".into(),
            content,
            licence: Some([2; 32]),
            purposes: Set(vec!["fixture".into()]),
            locality: [3; 32],
        }]),
        transforms: vec![Transform {
            implementation: [4; 32],
            version: "1".into(),
            settings: [5; 32],
            tokenizer_or_encoder: Some([6; 32]),
        }],
        shard_plan: ShardPlan {
            representation: Representation::Parquet,
            max_elements: 1024,
            parquet_profile: Some(ParquetProfile::id_v1().unwrap()),
        },
        shards: vec![Shard {
            content: *ObjectType::BLOB
                .id_of(&mf_data::shards::write_parquet(&[&bytes], 4096).unwrap())
                .as_bytes(),
            representation: Representation::Parquet,
            elements: bytes.len() as u64,
            spans: vec![RecordSpan {
                occurrence: Occurrence {
                    revision: [1; 32],
                    split: "train".into(),
                    ordinal: 0,
                },
                raw_start: 0,
                raw_end: bytes.len() as u64,
                record_offset: 0,
                shard_offset: 0,
                length: bytes.len() as u64,
            }],
        }],
        licence_set: Set(vec![[2; 32]]),
        dedup: Dedup {
            parameters: [7; 32],
            normalized_keys: [8; 32],
            statistics: [9; 32],
        },
        validation: Validation {
            framed: totals.framed,
            accepted: totals.accepted,
            rejected: totals.rejected,
            quarantined: totals.quarantined,
            reasons: totals.reasons,
            quarantine: None,
            completeness: report.completeness,
            tolerance: Fraction {
                numerator: 0,
                denominator: 1,
            },
            report: [10; 32],
        },
        framing: [11; 32],
        ordered_schema: *id.as_bytes(),
        normalization: [12; 32],
        supplied_order: [13; 32],
        scored_bytes: None,
        bytes_per_unit: None,
    };
    (key.unwrap(), manifest)
}

fn id(manifest: &DataManifest) -> ObjectId {
    ObjectType::BLOB.id_of(&manifest.encode(4096, 32).unwrap())
}

#[test]
fn sidecar_metadata_stays_out_and_declared_bytes_stay_in() {
    let (key, original) = subject(&[("x", b"a"), ("y", b"b")], "x");
    let (outside, same) = subject(&[("x", b"a"), ("y", b"c")], "x");
    assert_eq!(key, outside);
    assert_eq!(id(&original), id(&same));
    for (inside, other) in [
        subject(&[("x", b"c"), ("y", b"b")], "x"),
        subject(&[("x", b"a"), ("y", b"a")], "y"),
        subject(&[("y", b"b")], "x"),
    ] {
        assert_ne!(inside, key);
        assert_ne!(id(&original), id(&other));
    }
}

#[test]
fn rights_decoder_validation_and_order_are_in_manifest_identity() {
    let (_, original) = subject(&[("x", b"a")], "x");
    let changes: &[fn(&mut DataManifest)] = &[
        |m| m.sources.0[0].revision[0] ^= 1,
        |m| m.sources.0[0].split = "dev".into(),
        |m| m.sources.0[0].licence = Some([42; 32]),
        |m| m.sources.0[0].purposes.0.clear(),
        |m| m.sources.0[0].locality[0] ^= 1,
        |m| m.transforms[0].version.push('2'),
        |m| m.transforms[0].tokenizer_or_encoder = None,
        |m| m.transforms[0].settings[0] ^= 1,
        |m| m.validation.tolerance.numerator = 1,
        |m| m.validation.completeness = Completeness::Incomplete,
        |m| m.validation.report[0] ^= 1,
        |m| m.ordered_schema[0] ^= 1,
        |m| m.normalization[0] ^= 1,
        |m| m.framing[0] ^= 1,
        |m| m.supplied_order[0] ^= 1,
        |m| m.shard_plan.max_elements += 1,
    ];
    for change in changes {
        let mut changed = original.clone();
        change(&mut changed);
        assert_ne!(id(&changed), id(&original));
    }
}
