use super::*;
use mf_types::ObjectId;

fn prepare(
    spec: &ManifestSpec,
    files: &BTreeMap<String, Vec<u8>>,
    limit: usize,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut worker = DataWorker::materialiser(limit, 32);
    worker.load(&spec.encode(65536, 32).unwrap())?;
    let answer = worker.run_with_budget(
        &Call {
            repeats: Some(1),
            ..Default::default()
        },
        0,
        &|name, expected, free| {
            let b = files
                .get(name)
                .filter(|b| id(b) == *expected.as_bytes())
                .ok_or(io::ErrorKind::PermissionDenied)?;
            if b.len() > free.unwrap() {
                return Err(io::ErrorKind::FileTooLarge.into());
            }
            Ok(b.clone())
        },
    )?;
    let n = answer.blobs.len();
    let data = answer.blobs.into_iter().collect::<BTreeMap<_, _>>();
    assert_eq!(data.len(), n);
    Ok(data)
}

#[test]
fn materialised_candidates_match_independent_reports_keys_and_counts() {
    let mut checked = 0;
    for v in cases().filter(|v| v["check"] == "source" && v["disposition"] != "Refused") {
        let (spec, files) = job(&v);
        let out = prepare(&spec, &files, 65536).unwrap_or_else(|e| panic!("{} {e}", v["case"]));
        let m = DataManifest::decode(&out[DataManifest::NAME], 65536, 32).unwrap();
        let e = &v["expected"];
        assert_eq!(out[ValidationReport::NAME], bytes(&e["report_hex"]));
        assert_eq!(out[DuplicateKeys::NAME], bytes(&e["duplicate_keys_hex"]));
        assert_eq!(m.dedup.normalized_keys, id(&out[DuplicateKeys::NAME]));
        assert_eq!(m.dedup.parameters, id(&out[DedupParams::NAME]));
        assert_eq!(m.dedup.statistics, id(&out[DedupStats::NAME]));
        assert_eq!(m.supplied_order, spec.supplied_order);
        assert_eq!(m.licence_set.0, vec![[1; 32]]);
        assert_eq!(m.transforms, spec.transforms);
        let validation = m.validation;
        assert_eq!(validation.report, id(&out[ValidationReport::NAME]));
        assert_eq!(
            validation.framed,
            validation.accepted + validation.rejected + validation.quarantined
        );
        assert_eq!(
            validation.completeness == Completeness::Complete,
            v["disposition"] == "Complete"
        );
        assert_eq!(validation.tolerance, spec.tolerance);
        if let Some(raw) = e.get("quarantine_hex") {
            assert_eq!(out[QuarantineShard::NAME], bytes(raw));
            assert_eq!(validation.quarantine.unwrap().shard, id(&bytes(raw)));
        } else {
            assert!(validation.quarantine.is_none());
        }
        for shard in m.shards {
            assert_eq!(
                id(&out[&ObjectId::from_bytes(shard.content).to_hex()]),
                shard.content
            );
        }
        checked += 1;
    }
    assert_eq!(checked, 21);
}

#[test]
fn token_files_keep_raw_words_and_duplicates_use_the_full_tuple_in_supplied_order() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    for (representation, dtype, width) in [
        (Representation::U16, "u16", 2),
        (Representation::U32, "u32", 4),
    ] {
        let (mut spec, mut files) = job(&v);
        let layout = Box::new(NumericLayout {
            dtype: dtype.into(),
            shape: vec![2],
        });
        let framing = Framing {
            kind: FrameKind::Numeric(layout.clone()),
        }
        .encode(4096, 32)
        .unwrap();
        let schema = OrderedSchema {
            kind: SchemaKind::Numeric(layout),
        }
        .encode(4096, 32)
        .unwrap();
        spec.shard_plan = ShardPlan {
            representation,
            max_elements: 1,
            parquet_profile: None,
        };
        let s = &mut spec.sources.0[0];
        let order = SuppliedOrder {
            occurrences: [1, 0, 2]
                .map(|ordinal| Occurrence {
                    revision: s.revision,
                    split: s.split.clone(),
                    ordinal,
                })
                .to_vec(),
        }
        .encode(4096, 32)
        .unwrap();
        let source = [vec![1; 2 * width], vec![2; 2 * width], vec![1; 2 * width]].concat();
        s.content = id(&source);
        spec.supplied_order = id(&order);
        spec.ordered_schema = id(&schema);
        spec.framing = id(&framing);
        for (name, b) in [
            ("framing", framing),
            ("ordered_schema", schema),
            ("source.0", source),
            ("supplied_order", order),
        ] {
            files.insert(name.into(), b);
        }
        let out = prepare(&spec, &files, 65536).unwrap();
        let m = DataManifest::decode(&out[DataManifest::NAME], 65536, 32).unwrap();
        let stats = DedupStats::decode(&out[DedupStats::NAME], 65536, 32).unwrap();
        assert_eq!((stats.accepted, stats.unique, stats.repeats), (3, 2, 1));
        assert_eq!(m.shards.len(), 6);
        let keys = DuplicateKeys::decode(&out[DuplicateKeys::NAME], 65536, 32).unwrap();
        let number = if width == 2 {
            mf_data::records::Number::U16
        } else {
            mf_data::records::Number::U32
        };
        for (i, ordinal) in [1, 0, 2].into_iter().enumerate() {
            let b = if ordinal == 1 { 2 } else { 1 };
            let bytes = number
                .encode(&[2], &vec![b; 2 * width], false, 4096)
                .unwrap();
            assert_eq!(keys.keys[i], mf_data::records::duplicate_key(&bytes));
            for j in 0..2 {
                let shard = &m.shards[2 * i + j];
                assert_eq!(
                    out[&ObjectId::from_bytes(shard.content).to_hex()],
                    vec![b; width]
                );
                let span = &shard.spans[0];
                assert_eq!(span.occurrence.ordinal, ordinal);
                assert_eq!(span.record_offset, j as u64);
                assert_eq!(span.raw_start, ordinal * 2 * width as u64);
            }
        }
        assert!(prepare(&spec, &files, 1024).is_err());
    }
}
