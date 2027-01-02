//! Exercise the worker with the contract authors' byte vectors.
use mf_data::DataWorker;
use mf_types::{ObjectType, records::*};
use mf_worker::{Call, Worker};
use serde_json::Value;
use std::{collections::BTreeMap, io};

fn bytes(value: &Value) -> Vec<u8> {
    let s = value.as_str().unwrap().trim_start_matches("0x");
    (0..s.len())
        .step_by(2)
        .map(|n| u8::from_str_radix(&s[n..n + 2], 16).unwrap())
        .collect()
}
fn id(bytes: &[u8]) -> [u8; 32] {
    *ObjectType::BLOB.id_of(bytes).as_bytes()
}
fn cases() -> impl Iterator<Item = Value> {
    include_str!("../../../schemas/contracts/vectors/recipe-admission.jsonl")
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
}
fn job(v: &Value) -> (ManifestSpec, BTreeMap<String, Vec<u8>>) {
    let i = &v["inputs"];
    let e = &v["expected"];
    let mut files = BTreeMap::new();
    for name in ["framing", "ordered_schema", "normalization"] {
        files.insert(name.to_owned(), bytes(&i[format!("{name}_hex")]));
    }
    let order = if e["supplied_order_hex"].is_string() {
        bytes(&e["supplied_order_hex"])
    } else {
        SuppliedOrder {
            occurrences: vec![],
        }
        .encode(4096, 32)
        .unwrap()
    };
    files.insert("supplied_order".into(), order);
    let data = if i["source_hex"].is_string() {
        bytes(&i["source_hex"])
    } else {
        vec![]
    };
    let source = DataSource {
        revision: if i["revision"].is_string() {
            bytes(&i["revision"]).try_into().unwrap()
        } else {
            [0; 32]
        },
        split: i["split"].as_str().unwrap_or("train").into(),
        content: id(&data),
        licence: Some([1; 32]),
        purposes: Set(vec!["training".into()]),
        locality: [2; 32],
    };
    files.insert("source.0".into(), data);
    let spec = ManifestSpec {
        shard_plan: ShardPlan {
            representation: Representation::Parquet,
            max_elements: 1024,
            parquet_profile: Some(ParquetProfile::id_v1().unwrap()),
        },
        sources: NonEmpty(vec![source]),
        transforms: i["transform"]
            .as_str()
            .map(|t| Transform {
                version: t.into(),
                implementation: [3; 32],
                settings: [4; 32],
                tokenizer_or_encoder: None,
            })
            .into_iter()
            .collect(),
        framing: id(&files["framing"]),
        ordered_schema: id(&files["ordered_schema"]),
        normalization: id(&files["normalization"]),
        supplied_order: id(&files["supplied_order"]),
        tolerance: Fraction {
            numerator: 0,
            denominator: 1,
        },
    };
    (spec, files)
}

fn run(
    spec: &ManifestSpec,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut worker = DataWorker::new(65536, 32);
    let input = spec.encode(65536, 32).unwrap();
    assert!(worker.load(&input)?.is_empty());
    let result = worker.run_with_inputs(
        &Call {
            repeats: Some(1),
            ..Default::default()
        },
        0,
        &|name, expected| {
            files
                .get(name)
                .filter(|b| id(b) == *expected.as_bytes())
                .cloned()
                .ok_or_else(|| io::ErrorKind::PermissionDenied.into())
        },
    )?;
    worker.unload();
    Ok(result.blobs.into_iter().collect())
}

#[test]
fn canonical_validation_and_restricted_quarantine_match_every_source() {
    let mut checked = 0;
    let mut refused = 0;
    for v in cases().filter(|v| v["check"] == "source") {
        let case = &v["case"];
        let (spec, files) = job(&v);
        let answer = run(&spec, &files);
        if v["disposition"] == "Refused" {
            assert!(answer.unwrap_err().contains("header"), "{case}");
            refused += 1;
            continue;
        }
        let mut outputs = answer.unwrap_or_else(|why| panic!("{case}: {why}"));
        let expected = &v["expected"];
        let report = outputs.remove(ValidationReport::NAME).unwrap();
        assert_eq!(report, bytes(&expected["report_hex"]), "{case}");
        let validation = ValidationReport::decode(&report, report.len(), 32).unwrap();
        assert_eq!(
            validation.framed,
            validation.accepted + validation.rejected + validation.quarantined
        );
        assert_eq!(validation.input_complete, v["disposition"] == "Complete");
        if let Some(raw) = expected.get("quarantine_hex") {
            assert_eq!(
                outputs.remove(QuarantineShard::NAME).unwrap(),
                bytes(raw),
                "{case}"
            );
        }
        assert!(outputs.is_empty(), "{case}");
        checked += 1;
    }
    assert_eq!((checked, refused), (21, 3));
}
#[test]
fn all_disallowed_framing_and_decoded_schema_pairs_refuse_before_source() {
    let mut checked = 0;
    for v in cases().filter(|v| v["check"] == "pair" && v["disposition"] == "Refused") {
        let (spec, mut files) = job(&v);
        files.remove("source.0");
        let reason = run(&spec, &files).unwrap_err();
        assert!(
            reason.contains("recipe") || reason.contains("layout"),
            "{}: {reason}",
            v["case"]
        );
        checked += 1;
    }
    assert_eq!(checked, 22);
}
#[test]
fn frozen_inputs_cannot_be_changed_omitted_or_replaced() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (spec, files) = job(&v);
    assert!(run(&spec, &files).is_ok());
    for name in files.keys() {
        let mut changed = files.clone();
        changed.get_mut(name).unwrap().push(0);
        assert!(run(&spec, &changed).is_err(), "{name}");
        changed.remove(name);
        assert!(run(&spec, &changed).is_err(), "{name}");
    }
    let mut changed = spec.clone();
    changed.sources.0[0].split = "dev".into();
    assert!(run(&changed, &files).unwrap_err().contains("split"));
    let mut altered = files.clone();
    let order = SuppliedOrder {
        occurrences: vec![],
    }
    .encode(4096, 32)
    .unwrap();
    changed = spec.clone();
    changed.supplied_order = id(&order);
    altered.insert("supplied_order".into(), order);
    assert!(
        run(&changed, &altered)
            .unwrap_err()
            .contains("Incomplete order")
    );
}

#[test]
fn assignment_loop_stages_the_exact_report_and_a_separate_restricted_object() {
    assignment("complete");
}

#[test]
fn assignment_refuses_a_spec_one_byte_over_memory_before_running() {
    assignment("oversized");
}

#[test]
fn assignment_without_memory_cannot_load_the_spec() {
    assignment("missing");
}

#[test]
fn assignment_bounds_quarantine_even_if_the_launcher_limit_is_higher() {
    assignment("rows");
}

#[test]
fn assignment_counts_source_frame_and_retained_row_together() {
    assignment("overlap");
}

#[test]
fn assignment_counts_a_clean_frame_while_its_source_is_live() {
    assignment("frame");
}

#[test]
fn assignment_counts_the_serialized_output_while_rows_are_live() {
    assignment("output");
}

#[test]
fn order_budget_includes_decode_and_uniqueness_before_reporting() {
    assignment("order");
}

#[test]
fn assignment_stages_the_manifest_and_every_referenced_output() {
    assignment("materialise");
}

fn assignment(mode: &str) {
    use mf_types::RequestId;
    use mf_wire::{
        Codec, Frame, Message,
        record::{Assignment, CallKind, Charge, Meter, NamedObject, Outcome},
    };
    let name = if mode == "complete" {
        "wine_mixed"
    } else {
        "crlf"
    };
    let case = cases().find(|v| v["case"] == name).unwrap();
    let (mut spec, mut files) = job(&case);
    if mode == "rows" {
        let source = b"\r\r\n".repeat(20);
        spec.sources.0[0].content = id(&source);
        files.insert("source.0".into(), source);
    }
    if matches!(mode, "overlap" | "frame" | "output" | "order") {
        let (data, rows) = match mode {
            "order" => {
                spec.sources.0[0].split = "train".into();
                (b"x\n".repeat(330), 330)
            }
            "overlap" => {
                let mut source = b"valid\n".to_vec();
                source.extend(std::iter::repeat_n(b'x', 24 * 1024));
                source.push(b'\r');
                (source, 2)
            }
            "frame" => (vec![b'x'; 34 * 1024], 1),
            _ => {
                spec.sources.0[0].split = "s".repeat(60);
                (b"\xff\n".repeat(180), 180)
            }
        };
        let source = &mut spec.sources.0[0];
        source.content = id(&data);
        files.insert("source.0".into(), data);
        let order = SuppliedOrder {
            occurrences: (0..rows)
                .map(|ordinal| Occurrence {
                    ordinal,
                    revision: source.revision,
                    split: source.split.clone(),
                })
                .collect(),
        }
        .encode(65536, 32)
        .unwrap();
        spec.supplied_order = id(&order);
        files.insert("supplied_order".into(), order);
        spec.tolerance = Fraction {
            numerator: 1,
            denominator: 1,
        };
    }
    let design = spec.encode(65536, 32).unwrap();
    let artifact = id(&design);
    let memory = match mode {
        "oversized" => design.len() as u64 - 1,
        "rows" => 2048,
        _ => 65536,
    };
    files.insert(ManifestSpec::NAME.into(), design);
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("data-{mode}-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let inputs = files
        .iter()
        .map(|(name, bytes)| {
            let object = ObjectType::BLOB.id_of(bytes);
            std::fs::write(dir.join(object.to_hex()), bytes).unwrap();
            NamedObject {
                name: Some(name.clone()),
                object: Some(object.as_bytes().to_vec()),
                length: Some(bytes.len() as u64),
            }
        })
        .collect();
    let assignment = Assignment {
        attempt: Some(41),
        epoch: Some(3),
        lease: Some(12),
        grant: Some(vec![1; 16]),
        program: Some(vec![2; 32]),
        inputs,
        deadline_ms: Some(u64::MAX),
        limits: if mode == "missing" {
            vec![]
        } else {
            vec![Charge {
                meter: Some(Meter::MemoryBytes as i32),
                amount: Some(memory),
            }]
        },
        ..Default::default()
    };
    let codec = Codec::new(mf_wire::MAX_BYTES, mf_wire::MAX_DEPTH, &[mf_wire::JOBS]).unwrap();
    let mut input = vec![];
    for body in [
        Message::Assignment(assignment),
        Message::Call(Call {
            attempt: Some(41),
            sequence: Some(1),
            kind: Some(CallKind::Load as i32),
            artifact: Some(artifact.to_vec()),
            ..Default::default()
        }),
        Message::Call(Call {
            attempt: Some(41),
            sequence: Some(2),
            kind: Some(CallKind::Run as i32),
            seed: Some(8),
            repeats: Some(1),
            ..Default::default()
        }),
    ] {
        codec
            .send(
                &mut input,
                Frame {
                    request: RequestId::from_raw(1),
                    body,
                },
            )
            .unwrap();
    }
    let mut output = vec![];
    let mut worker = if mode == "materialise" {
        DataWorker::materialiser(65536, 32)
    } else {
        DataWorker::new(65536, 32)
    };
    mf_worker::serve(&mut input.as_slice(), &mut output, &dir, &mut worker).unwrap();
    let mut stream = output.as_slice();
    if matches!(mode, "rows" | "overlap" | "frame" | "output" | "order") {
        std::fs::remove_dir_all(dir).unwrap();
        let Message::Capture(c) = codec.receive(&mut stream).unwrap().unwrap().body else {
            panic!("expected refusal before allocation");
        };
        assert!(c.refusal().contains("limit"), "{}", c.refusal());
        let Message::Final(result) = codec.receive(&mut stream).unwrap().unwrap().body else {
            panic!("unexpected output after refusal");
        };
        assert!(result.outputs.is_empty());
        assert!(stream.is_empty());
        return;
    }
    if !matches!(mode, "complete" | "materialise") {
        std::fs::remove_dir_all(dir).unwrap();
        let Message::Final(result) = codec.receive(&mut stream).unwrap().unwrap().body else {
            panic!("a design above the assignment memory limit reached the run");
        };
        assert_eq!(result.outcome(), Outcome::Refused);
        assert!(result.reason().contains("memory"), "{}", result.reason());
        assert!(result.outputs.is_empty());
        assert!(stream.is_empty());
        return;
    }
    let mut chunks = BTreeMap::<String, Vec<u8>>::new();
    let final_record = loop {
        match codec.receive(&mut stream).unwrap().unwrap().body {
            Message::Capture(c) => assert!(c.refusal.is_none(), "{:?}", c.refusal),
            Message::Chunk(c) => {
                let blob = chunks.entry(c.name().into()).or_default();
                assert_eq!(c.offset(), blob.len() as u64);
                blob.extend_from_slice(c.data());
            }
            Message::Final(result) => break result,
            _ => panic!("unexpected reply"),
        }
    };
    assert_eq!(final_record.outcome(), Outcome::Complete);
    if mode == "materialise" {
        assert!(stream.is_empty());
        assert_eq!(final_record.outputs.len(), 6);
        let manifest = DataManifest::decode(&chunks[DataManifest::NAME], 65536, 32).unwrap();
        assert_eq!(
            manifest.validation.report,
            id(&chunks[ValidationReport::NAME])
        );
        assert_eq!(manifest.dedup.parameters, id(&chunks[DedupParams::NAME]));
        assert_eq!(
            manifest.dedup.normalized_keys,
            id(&chunks[DuplicateKeys::NAME])
        );
        assert_eq!(manifest.dedup.statistics, id(&chunks[DedupStats::NAME]));
        assert_eq!(manifest.shards.len(), 1);
        for item in final_record.outputs {
            let object = ObjectType::BLOB.id_of(&chunks[item.name()]);
            assert_eq!(item.object(), object.as_bytes());
            assert_eq!(
                std::fs::read(dir.join(object.to_hex())).unwrap(),
                chunks[item.name()]
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
        return;
    }
    assert_eq!(final_record.outputs.len(), 2);
    assert!(stream.is_empty());
    for (name, key) in [
        (ValidationReport::NAME, "report_hex"),
        (QuarantineShard::NAME, "quarantine_hex"),
    ] {
        let raw = bytes(&case["expected"][key]);
        let object = ObjectType::BLOB.id_of(&raw);
        let entry = final_record
            .outputs
            .iter()
            .find(|v| v.name() == name)
            .unwrap();
        assert_eq!(entry.object(), object.as_bytes());
        assert_eq!(entry.length(), raw.len() as u64);
        assert_eq!(chunks[name], raw);
        assert_eq!(std::fs::read(dir.join(object.to_hex())).unwrap(), raw);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unsupported_or_incomplete_declarations_never_run() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (spec, files) = job(&v);
    let mut worker = DataWorker::new(65536, 32);
    let call = Call::default();
    let never = |_: &str, _| panic!("unloaded job read an input");
    assert!(worker.run_with_inputs(&call, 0, &never).is_err());
    assert!(worker.run(&call, 0).is_err());
    assert!(worker.load(b"not a manifest specification").is_err());
    let design = spec.encode(65536, 32).unwrap();
    worker.load(&design).unwrap();
    assert!(worker.load(&design).is_err());
    worker.unload();
    assert!(worker.run_with_inputs(&call, 0, &never).is_err());
    let mut bad = spec.clone();
    bad.sources.0[0].licence = None;
    assert!(run(&bad, &files).unwrap_err().contains("licence"));
    bad = spec.clone();
    bad.sources.0[0].purposes.0[0] = "unknown".into();
    assert!(run(&bad, &files).unwrap_err().contains("purpose"));
    bad = spec.clone();
    bad.transforms.push(Transform {
        version: "".into(),
        implementation: [0; 32],
        settings: [1; 32],
        tokenizer_or_encoder: None,
    });
    assert!(run(&bad, &files).unwrap_err().contains("version"));
    bad.transforms[0].version = "prepared outside".into();
    assert_eq!(run(&bad, &files), run(&spec, &files));
    for name in [
        "normalization",
        "framing",
        "ordered_schema",
        "supplied_order",
    ] {
        let mut changed = spec.clone();
        let mut blobs = files.clone();
        let blob = blobs.get_mut(name).unwrap();
        blob.push(0);
        let field = match name {
            "normalization" => &mut changed.normalization,
            "framing" => &mut changed.framing,
            "ordered_schema" => &mut changed.ordered_schema,
            _ => &mut changed.supplied_order,
        };
        *field = id(blob);
        assert!(run(&changed, &blobs).is_err(), "{name}");
    }
}

#[test]
fn measured_coverage_uses_each_sources_own_ordinals() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (mut spec, mut files) = job(&v);
    let source = spec.sources.0[0].clone();
    let text = b"\nmissing\r".to_vec();
    spec.sources.0.push(DataSource {
        split: "dev".into(),
        content: id(&text),
        ..source.clone()
    });
    files.insert("source.1".into(), text);
    let mut order = SuppliedOrder::decode(&files["supplied_order"], 65536, 32).unwrap();
    for ordinal in 0..2 {
        order.occurrences.insert(
            0,
            Occurrence {
                revision: source.revision,
                split: "dev".into(),
                ordinal,
            },
        );
    }
    let raw = order.encode(65536, 32).unwrap();
    spec.supplied_order = id(&raw);
    files.insert("supplied_order".into(), raw);
    let outputs = run(&spec, &files).unwrap();
    let report = ValidationReport::decode(&outputs[ValidationReport::NAME], 65536, 32).unwrap();
    assert_eq!(
        (report.framed, report.accepted, report.quarantined),
        (3, 2, 1)
    );
    let quarantine = QuarantineShard::decode(&outputs[QuarantineShard::NAME], 65536, 32).unwrap();
    assert_eq!(quarantine.rows[0].occurrence, order.occurrences[0]);
    assert_eq!(quarantine.rows[0].raw_start, 1);
    assert_eq!(quarantine.rows[0].raw_end, 9);
    spec.sources.0[1].split = source.split;
    assert!(run(&spec, &files).unwrap_err().contains("Repeated source"));
}

#[test]
fn a_repeated_split_cannot_expand_a_small_bad_source_past_the_output_limit() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (mut spec, mut files) = job(&v);
    let source = b"\r\r\n".repeat(100);
    spec.sources.0[0].content = id(&source);
    spec.sources.0[0].split = "s".repeat(2048);
    files.insert("source.0".into(), source);
    // A dishonest supplied order is small. Abort before copying the split
    // for every row, even before the final order reconciliation.
    let error = run(&spec, &files).unwrap_err();
    assert!(error.contains("limit"), "{error}");
}

#[test]
fn quarantine_charges_the_row_vector_even_for_tiny_payloads() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (mut spec, mut files) = job(&v);
    let source = b"\r\r\n".repeat(1024);
    spec.sources.0[0].content = id(&source);
    files.insert("source.0".into(), source);
    let error = run(&spec, &files).unwrap_err();
    assert!(error.contains("limit"), "{error}");
}

#[test]
fn token_storage_requires_the_declared_numeric_schema() {
    let v = cases().find(|v| v["case"] == "crlf").unwrap();
    let (mut spec, files) = job(&v);
    spec.shard_plan = ShardPlan {
        representation: Representation::U16,
        max_elements: 1,
        parquet_profile: None,
    };
    let error = run(&spec, &files).unwrap_err();
    assert_eq!(error, mf_types::Reason::RecordNeedsParquet.to_string());
}

mod materialise {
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
    fn retained_text_and_parquet_work_buffers_share_the_worker_limit() {
        let v = cases().find(|v| v["case"] == "crlf").unwrap();
        let (mut spec, mut files) = job(&v);
        spec.shard_plan.max_elements = 2 << 20;
        let source = &mut spec.sources.0[0];
        let mut row = vec![b'x'; 256 * 1024];
        row.extend_from_slice(b"\r\n");
        let data = row.repeat(4);
        source.content = id(&data);
        files.insert("source.0".into(), data);
        let order = SuppliedOrder {
            occurrences: (0..4)
                .map(|ordinal| Occurrence {
                    ordinal,
                    revision: source.revision,
                    split: source.split.clone(),
                })
                .collect(),
        }
        .encode(65536, 32)
        .unwrap();
        spec.supplied_order = id(&order);
        files.insert("supplied_order".into(), order);
        let output = prepare(&spec, &files, 16 << 20).unwrap();
        let manifest = DataManifest::decode(&output[DataManifest::NAME], 65536, 32).unwrap();
        assert_eq!(manifest.validation.accepted, 4);
        assert_eq!(manifest.shards.len(), 1);
        match prepare(&spec, &files, 2560 * 1024) {
            Ok(_) => panic!("accepted the file without room for work buffers"),
            Err(why) => assert!(why.contains("budget"), "{why}"),
        }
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
}
