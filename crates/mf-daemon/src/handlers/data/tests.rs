//! The fixture stands in for a single authorized connector call. No paths,
//! project credentials or source bytes cross the handler interface.
use super::{Access, SourceError, register_source};
use mf_types::records::{DataSource, Set};

fn source() -> DataSource {
    DataSource {
        revision: [1; 32],
        split: "train".into(),
        content: [2; 32],
        licence: Some([3; 32]),
        purposes: Set(vec!["training".into()]),
        locality: [4; 32],
    }
}

#[test]
fn registration_is_not_approval_for_use() {
    let mut current = source();
    let mut registered = register_source(current.clone(), &current).unwrap();
    let permission = Access {
        purpose_id: 1,
        purpose: "training",
        locality: [4; 32],
    };
    assert_eq!(registered.check(&current, &permission), Ok(()));
    current.licence = None;
    assert_eq!(
        registered.check(&current, &permission),
        Err(SourceError::Changed)
    );
    registered = register_source(current.clone(), &current).unwrap();
    assert_eq!(registered.descriptor(), &current);
    assert_eq!(
        registered.check(&current, &permission),
        Err(SourceError::Licence)
    );
    current = source();
    current.purposes.0.clear();
    let without_purpose = register_source(current.clone(), &current).unwrap();
    assert_eq!(
        without_purpose.check(&current, &permission),
        Err(SourceError::Purpose)
    );
}

#[test]
fn purpose_and_placement_are_exact_and_current() {
    let current = source();
    let registered = register_source(current.clone(), &current).unwrap();
    for purpose_id in [0, 2, u64::MAX] {
        assert_eq!(
            registered.check(
                &current,
                &Access {
                    purpose_id,
                    purpose: "training",
                    locality: current.locality
                }
            ),
            Err(SourceError::Purpose)
        );
    }
    for purpose in ["other", "Training", "training ", ""] {
        assert_eq!(
            registered.check(
                &current,
                &Access {
                    purpose_id: 1,
                    purpose,
                    locality: [4; 32]
                }
            ),
            Err(SourceError::Purpose)
        );
    }
    assert_eq!(
        registered.check(
            &current,
            &Access {
                purpose_id: 1,
                purpose: "training",
                locality: [5; 32]
            }
        ),
        Err(SourceError::Locality)
    );
}

#[test]
fn every_frozen_field_is_bound_again_at_use() {
    let original = source();
    let registered = register_source(original.clone(), &original).unwrap();
    let permission = Access {
        purpose_id: 1,
        purpose: "training",
        locality: [4; 32],
    };
    for changed in [
        DataSource {
            split: "dev".into(),
            ..source()
        },
        DataSource {
            revision: [11; 32],
            ..source()
        },
        DataSource {
            content: [12; 32],
            ..source()
        },
        DataSource {
            licence: Some([13; 32]),
            ..source()
        },
        DataSource {
            purposes: Set(vec!["training".into(), "evaluation".into()]),
            ..source()
        },
        DataSource {
            locality: [14; 32],
            ..source()
        },
    ] {
        assert!(matches!(
            register_source(original.clone(), &changed),
            Err(SourceError::Changed)
        ));
        assert_eq!(
            registered.check(&changed, &permission),
            Err(SourceError::Changed)
        );
        let next = register_source(changed.clone(), &changed).unwrap();
        assert_ne!(next.descriptor(), registered.descriptor());
        assert_eq!(registered.descriptor(), &original);
    }
}

mod publication {
    mod contamination;
    mod staging;
    use super::super::{
        ManifestSpec, MaterialiseEvidence, PublicationError, check_publishable, check_spec,
    };
    use mf_types::records::{
        Completeness, DataManifest, Dedup, Disposition, Fraction, NonEmpty, Occurrence,
        OrderedSchema, ParquetProfile, Quarantine, ReasonCount, RecordSpan, Representation,
        SchemaKind, Set, Shard, ShardPlan, Transform, Validation,
    };

    fn report() -> Validation {
        Validation {
            framed: 6,
            accepted: 3,
            rejected: 2,
            quarantined: 1,
            reasons: Set(vec![
                ReasonCount {
                    disposition: Disposition::Rejected,
                    reason: "shape".into(),
                    count: 2,
                },
                ReasonCount {
                    disposition: Disposition::Quarantined,
                    reason: "invalid_layout".into(),
                    count: 1,
                },
            ]),
            quarantine: Some(Quarantine { shard: [7; 32] }),
            completeness: Completeness::Complete,
            tolerance: Fraction {
                numerator: 1,
                denominator: 6,
            },
            report: [9; 32],
        }
    }

    #[test]
    fn exact_tolerance_counts_only_quarantined_rows() {
        let mut v = report();
        assert_eq!(check_publishable(&v, 3), Ok(()));
        v.tolerance.denominator = 7;
        assert_eq!(check_publishable(&v, 3), Err(PublicationError::Tolerance));
        v.tolerance = Fraction {
            numerator: 0,
            denominator: 1,
        };
        assert_eq!(check_publishable(&v, 3), Err(PublicationError::Tolerance));
        v.framed = u64::MAX;
        v.accepted = u64::MAX - 3;
        v.tolerance = Fraction {
            numerator: 1,
            denominator: u64::MAX,
        };
        assert_eq!(check_publishable(&v, 3), Ok(()));
        v.framed -= 1;
        v.accepted -= 1;
        assert_eq!(check_publishable(&v, 3), Err(PublicationError::Tolerance));
    }

    #[test]
    fn completed_input_and_eligible_accepted_records_are_required() {
        let mut v = report();
        v.completeness = Completeness::Incomplete;
        assert_eq!(check_publishable(&v, 3), Err(PublicationError::Incomplete));
        let mut v = report();
        assert_eq!(check_publishable(&v, 0), Err(PublicationError::Eligibility));
        assert_eq!(check_publishable(&v, 4), Err(PublicationError::Eligibility));
        v.accepted = 0;
        v.framed = 3;
        v.tolerance.denominator = 1;
        assert_eq!(check_publishable(&v, 0), Err(PublicationError::Eligibility));
        v.framed = 0;
        v.rejected = 0;
        v.quarantined = 0;
        v.quarantine = None;
        v.reasons.0.clear();
        assert_eq!(check_publishable(&v, 0), Err(PublicationError::Eligibility));
    }

    #[test]
    fn cross_products_may_exceed_a_machine_word() {
        let mut v = report();
        v.framed = u64::MAX;
        v.accepted = u64::MAX - 4;
        v.quarantined = 2;
        v.reasons.0[1].count = 2;
        v.tolerance = Fraction {
            numerator: 2,
            denominator: u64::MAX,
        };
        assert_eq!(check_publishable(&v, 1), Ok(()));
        v.tolerance.numerator = 1;
        assert_eq!(check_publishable(&v, 1), Err(PublicationError::Tolerance));
    }

    fn evidence(m: &DataManifest) -> Vec<u8> {
        let v = &m.validation;
        mf_types::records::ValidationReport {
            ordered_schema: m.ordered_schema,
            framed: v.framed,
            accepted: v.accepted,
            rejected: v.rejected,
            quarantined: v.quarantined,
            reasons: v.reasons.clone(),
            input_complete: v.completeness == Completeness::Complete,
        }
        .encode(4096, 32)
        .unwrap()
    }

    fn schema_bytes() -> Vec<u8> {
        OrderedSchema {
            kind: SchemaKind::Text,
        }
        .encode(4096, 32)
        .unwrap()
    }

    fn occurrence(ordinal: u64) -> Occurrence {
        Occurrence {
            revision: [1; 32],
            split: "train".into(),
            ordinal,
        }
    }

    fn measured(eligible: u64, report: Vec<u8>) -> MaterialiseEvidence<'static> {
        // The fixture's own measurements must survive mutations to the candidate.
        static ROWS: std::sync::OnceLock<[Occurrence; 3]> = std::sync::OnceLock::new();
        let rows = ROWS.get_or_init(|| [occurrence(0), occurrence(1), occurrence(2)]);
        MaterialiseEvidence {
            eligible,
            report,
            ordered_schema: schema_bytes(),
            accepted: rows
                .iter()
                .map(|occurrence| {
                    let start = occurrence.ordinal * 2;
                    mf_types::records::AcceptedRow {
                        occurrence,
                        raw_start: start,
                        raw_end: start + 2,
                        elements: 1,
                    }
                })
                .collect(),
        }
    }

    #[test]
    fn candidate_needs_a_resolved_matching_schema_and_full_row_inventory() {
        use super::super::read_candidate;
        let (spec, m) = example();
        let raw = m.encode(4096, 32).unwrap();
        for change in [
            (|e: &mut MaterialiseEvidence<'_>| e.ordered_schema[0] ^= 1)
                as fn(&mut MaterialiseEvidence<'_>),
            |e| {
                e.accepted.pop();
            },
            |e| e.accepted.swap(0, 1),
            |e| e.accepted[0].elements += 1,
        ] {
            let mut observed = measured(3, evidence(&m));
            change(&mut observed);
            assert_eq!(
                read_candidate(&spec, &raw, |_| Ok(observed), 4096, 32),
                Err(PublicationError::Evidence)
            );
        }
    }

    fn example() -> (ManifestSpec, DataManifest) {
        let spec = ManifestSpec {
            sources: NonEmpty(vec![super::source()]),
            transforms: vec![Transform {
                implementation: [21; 32],
                version: "1".into(),
                settings: [22; 32],
                tokenizer_or_encoder: Some([23; 32]),
            }],
            framing: [24; 32],
            ordered_schema: *mf_types::ObjectType::BLOB.id_of(&schema_bytes()).as_bytes(),
            shard_plan: ShardPlan {
                representation: Representation::Parquet,
                max_elements: 8,
                parquet_profile: Some(ParquetProfile::id_v1().unwrap()),
            },
            normalization: [26; 32],
            supplied_order: [27; 32],
            tolerance: report().tolerance,
        };
        let mut manifest = DataManifest {
            sources: spec.sources.clone(),
            transforms: spec.transforms.clone(),
            shard_plan: spec.shard_plan.clone(),
            shards: vec![Shard {
                content: [18; 32],
                representation: Representation::Parquet,
                elements: 3,
                spans: (0..3)
                    .map(|n| RecordSpan {
                        occurrence: occurrence(n),
                        raw_start: 2 * n,
                        raw_end: 2 * n + 2,
                        record_offset: 0,
                        shard_offset: n,
                        length: 1,
                    })
                    .collect(),
            }],
            licence_set: Set(vec![[3; 32]]),
            dedup: Dedup {
                parameters: [31; 32],
                normalized_keys: [32; 32],
                statistics: [33; 32],
            },
            validation: report(),
            bytes_per_unit: None,
            scored_bytes: None,
            framing: spec.framing,
            ordered_schema: spec.ordered_schema,
            normalization: spec.normalization,
            supplied_order: spec.supplied_order,
        };
        manifest.validation.report = *mf_types::ObjectType::BLOB
            .id_of(&evidence(&manifest))
            .as_bytes();
        (spec, manifest)
    }

    #[test]
    fn approval_binds_every_input_including_the_exact_fraction() {
        let (spec, manifest) = example();
        assert_eq!(check_spec(&spec, &manifest), Ok(()));
        let mutations: &[fn(&mut DataManifest)] = &[
            |m| m.sources.0[0].content[0] ^= 1,
            |m| m.sources.0[0].licence = None,
            |m| m.transforms[0].implementation[0] ^= 1,
            |m| m.transforms[0].version.push('0'),
            |m| m.transforms[0].settings[0] ^= 1,
            |m| m.transforms[0].tokenizer_or_encoder = None,
            |m| m.framing[0] ^= 1,
            |m| m.ordered_schema[0] ^= 1,
            |m| m.normalization[0] ^= 1,
            |m| m.supplied_order[0] ^= 1,
            |m| m.shard_plan.max_elements += 1,
            |m| {
                m.validation.tolerance = Fraction {
                    numerator: 2,
                    denominator: 12,
                }
            },
        ];
        for mutate in mutations {
            let mut changed = manifest.clone();
            mutate(&mut changed);
            assert_eq!(check_spec(&spec, &changed), Err(PublicationError::Spec));
        }
    }

    #[test]
    fn every_source_contributes_its_licence() {
        let (mut spec, mut manifest) = example();
        let mut additional = super::source();
        additional.revision = [21; 32];
        additional.licence = Some([8; 32]);
        spec.sources.0.push(additional);
        manifest.sources = spec.sources.clone();
        assert_eq!(check_spec(&spec, &manifest), Err(PublicationError::Licence));
        manifest.licence_set.0.push([8; 32]);
        assert_eq!(check_spec(&spec, &manifest), Ok(()));
        spec.sources.0[0].licence = None;
        manifest.sources = spec.sources.clone();
        assert_eq!(check_spec(&spec, &manifest), Err(PublicationError::Licence));
    }

    #[test]
    fn unversioned_transform_cannot_be_replayed() {
        let (mut spec, mut manifest) = example();
        spec.transforms[0].version.clear();
        manifest.transforms = spec.transforms.clone();
        assert_eq!(check_spec(&spec, &manifest), Err(PublicationError::Version));
    }

    #[test]
    fn canonical_decoder_guards_the_candidate_before_policy_checks() {
        use super::super::read_candidate;
        let (spec, manifest) = example();
        let bytes = manifest.encode(4096, 32).unwrap();
        let read = |data: &[u8]| {
            read_candidate(
                &spec,
                data,
                |m| Ok(measured(1, evidence(m))),
                bytes.len(),
                32,
            )
        };
        assert_eq!(read(&bytes), Ok(manifest.clone()));
        assert_eq!(
            read(&bytes[..bytes.len() - 1]),
            Err(PublicationError::Malformed)
        );
        assert_eq!(
            read_candidate(
                &spec,
                &bytes,
                |m| Ok(measured(1, evidence(m))),
                bytes.len() - 1,
                32
            ),
            Err(PublicationError::Malformed)
        );
        assert_eq!(
            read_candidate(
                &spec,
                &bytes,
                |m| Ok(measured(1, evidence(m))),
                bytes.len(),
                1
            ),
            Err(PublicationError::Malformed)
        );

        let mut changed = manifest.clone();
        changed.validation.completeness = Completeness::Incomplete;
        assert_eq!(
            read(&changed.encode(4096, 32).unwrap()),
            Err(PublicationError::Incomplete)
        );
        let mut changed = manifest.clone();
        changed.transforms[0].settings[0] ^= 1;
        assert_eq!(
            read(&changed.encode(4096, 32).unwrap()),
            Err(PublicationError::Spec)
        );
        for mutate in [
            (|v: &mut Validation| v.framed -= 1) as fn(&mut Validation),
            |v| v.accepted = u64::MAX,
            |v| v.quarantine = None,
            |v| v.reasons.0[0].count -= 1,
            |v| v.tolerance.denominator = 0,
            |v| v.tolerance.numerator = 7,
        ] {
            let mut changed = manifest.clone();
            mutate(&mut changed.validation);
            assert!(changed.encode(4096, 32).is_err());
        }
    }

    #[test]
    fn plausible_spans_must_match_the_independent_accepted_rows() {
        use super::super::read_candidate;
        let (spec, m) = example();
        for change in [
            (|s: &mut [RecordSpan]| s[0].raw_end -= 1) as fn(&mut [RecordSpan]),
            |s| {
                s[0].occurrence = occurrence(1);
                s[1].occurrence = occurrence(0);
            },
            |s| {
                s[0].length = 2;
                s[1].shard_offset = 2;
                s[1].length = 0;
            },
        ] {
            let mut changed = m.clone();
            change(&mut changed.shards[0].spans);
            let bytes = changed.encode(4096, 32).unwrap();
            assert_eq!(
                read_candidate(&spec, &bytes, |_| Ok(measured(3, evidence(&m))), 4096, 32),
                Err(PublicationError::Evidence)
            );
        }
    }

    #[test]
    fn candidate_requires_the_exact_report_object() {
        use super::super::read_candidate;
        let (spec, mut m) = example();
        let report = evidence(&m);
        m.validation.report[0] ^= 1;
        let bytes = m.encode(4096, 32).unwrap();
        assert_eq!(
            read_candidate(&spec, &bytes, |_| Ok(measured(3, report)), 4096, 32),
            Err(PublicationError::Evidence)
        );
    }

    #[test]
    fn candidate_checks_eligibility_after_matching_evidence() {
        use super::super::read_candidate;
        let (spec, m) = example();
        let bytes = m.encode(4096, 32).unwrap();
        let read = |eligible| {
            read_candidate(
                &spec,
                &bytes,
                |_| Ok(measured(eligible, evidence(&m))),
                4096,
                32,
            )
        };
        assert_eq!(read(3), Ok(m.clone()));
        for eligible in [0, 4] {
            assert_eq!(read(eligible), Err(PublicationError::Eligibility));
        }
    }

    #[test]
    fn candidate_checks_approved_tolerance_after_matching_evidence() {
        use super::super::read_candidate;
        let (mut spec, mut m) = example();
        spec.tolerance.denominator = 7;
        m.validation.tolerance.denominator = 7;
        let bytes = m.encode(4096, 32).unwrap();
        assert_eq!(
            read_candidate(&spec, &bytes, |_| Ok(measured(3, evidence(&m))), 4096, 32),
            Err(PublicationError::Tolerance)
        );
    }

    #[test]
    fn validation_evidence_is_bound_to_the_same_schema_and_counts() {
        use super::super::read_candidate;
        let (spec, mut m) = example();
        let bytes = evidence(&m);
        let mut wrong = m.clone();
        wrong.ordered_schema[0] ^= 1;
        let mut counts = m.clone();
        counts.validation.accepted += 1;
        counts.validation.framed += 1;
        let mut incomplete = m.clone();
        incomplete.validation.completeness = Completeness::Incomplete;
        let mut reason = m.clone();
        reason.validation.reasons.0[0].reason = "dtype".into();
        for other in [wrong, counts, incomplete, reason] {
            let report = evidence(&other);
            for id in [&bytes, &report] {
                m.validation.report = *mf_types::ObjectType::BLOB.id_of(id).as_bytes();
                assert_eq!(
                    read_candidate(
                        &spec,
                        &m.encode(4096, 32).unwrap(),
                        |_| Ok(measured(1, report.clone())),
                        4096,
                        32
                    ),
                    Err(PublicationError::Evidence)
                );
            }
        }
    }

    // This exercises the order of the handler calls. Only the composition
    // root can supply a real grant or publish bytes to a project.
    mod materialisation {
        use super::super::super::{Access, MaterialiseCommand, SourceError, materialise};
        use super::*;
        use mf_platform::broker;
        use mf_types::{ObjectId, ObjectType, records::DataSource};

        use mf_platform::supervisor::Output;
        use mf_types::records::{
            DedupParams, DedupStats, DuplicateKeys, QuarantineShard, ValidationReport,
        };
        use mf_wire::record::NamedObject;

        // This fixture exercises installation from verified staging. The
        // independent worker tests check the contents of each record.
        fn example() -> (ManifestSpec, DataManifest) {
            let (spec, mut m) = super::example();
            let id = |b: &[u8]| *ObjectType::BLOB.id_of(b).as_bytes();
            m.dedup.parameters = id(b"params");
            m.dedup.statistics = id(b"stats");
            m.dedup.normalized_keys = id(b"keys");
            m.shards[0].content = id(b"shard");
            m.validation.quarantine.as_mut().unwrap().shard = id(b"private");
            (spec, m)
        }

        #[derive(Default)]
        struct Calls {
            deny: Option<&'static str>,
            seen: Vec<&'static str>,
            changed: bool,
            wrong_object: bool,
            candidate: Vec<u8>,
            wrong_file: bool,
            change_during_install: bool,
            live: Option<(broker::Broker, mf_platform::authority::Call)>,
            installed: Vec<(String, bool)>,
        }

        impl Calls {
            fn step(&mut self, name: &'static str) -> broker::Result<()> {
                self.seen.push(name);
                if self.deny == Some(name) {
                    return Err(broker::Error::NotFound);
                }
                Ok(())
            }
        }

        impl MaterialiseCommand for Calls {
            fn observe(&mut self, source: &DataSource) -> broker::Result<(DataSource, Access<'_>)> {
                let before = self.seen.is_empty();
                self.step(if before {
                    "start"
                } else if self.installed.is_empty() {
                    "recheck"
                } else {
                    "release"
                })?;
                let mut current = source.clone();
                if self.changed && !before {
                    current.content[0] ^= 1;
                }
                Ok((
                    current,
                    Access {
                        purpose_id: 1,
                        purpose: "training",
                        locality: [4; 32],
                    },
                ))
            }
            fn prepare(&mut self, _: &ManifestSpec) -> broker::Result<Vec<u8>> {
                self.step("prepare")?;
                Ok(self.candidate.clone())
            }
            fn verify_evidence(
                &mut self,
                manifest: &DataManifest,
            ) -> broker::Result<MaterialiseEvidence<'_>> {
                self.step("evidence")?;
                Ok(measured(1, evidence(manifest)))
            }
            fn take_output(&mut self) -> broker::Result<(u64, Output)> {
                self.step("outputs")?;
                let (_, m) = example();
                let report = evidence(&m);
                let name = ObjectId::from_bytes(m.shards[0].content).to_hex();
                let staged = staging::staged(&[
                    (DataManifest::NAME, &self.candidate),
                    (ValidationReport::NAME, &report),
                    (QuarantineShard::NAME, b"private"),
                    (DedupParams::NAME, b"params"),
                    (DedupStats::NAME, b"stats"),
                    (DuplicateKeys::NAME, b"keys"),
                    (&name, if self.wrong_file { b"other" } else { b"shard" }),
                ]);
                Ok((1, staged))
            }
            fn install_output(
                &mut self,
                out: &mut Output,
                item: &NamedObject,
                restricted: bool,
            ) -> broker::Result<ObjectId> {
                if self.installed.is_empty() {
                    self.step("install")?;
                }
                self.installed.push((item.name().into(), restricted));
                self.changed |= self.change_during_install;
                if let Some((broker, call)) = &mut self.live {
                    return broker.install_output(*call, out, item, restricted, "fixture");
                }
                let (key, _) = out.staged(item.name()).unwrap();
                assert_eq!(item.object(), key.as_bytes());
                Ok(key)
            }
            fn publish(&mut self, bytes: &[u8]) -> broker::Result<ObjectId> {
                self.step("publish")?;
                assert_eq!(bytes, self.candidate);
                Ok(ObjectType::BLOB.id_of(if self.wrong_object { b"other" } else { bytes }))
            }
        }

        #[test]
        fn a_lost_grant_stops_before_any_later_operation() {
            let (spec, candidate) = example();
            let bytes = candidate.encode(4096, 32).unwrap();
            let path = [
                "start", "prepare", "evidence", "recheck", "outputs", "install", "release",
                "publish",
            ];
            for (i, &name) in path.iter().enumerate() {
                let mut calls = Calls {
                    deny: Some(name),
                    candidate: bytes.clone(),
                    ..Calls::default()
                };
                assert_eq!(
                    materialise(&spec, &mut calls, 4096, 32),
                    Err(PublicationError::Broker(broker::Error::NotFound))
                );
                assert_eq!(calls.seen, &path[..=i]);
            }
            let mut calls = Calls {
                candidate: bytes.clone(),
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Ok(ObjectType::BLOB.id_of(&bytes))
            );
            assert_eq!(calls.seen, path);
            assert_eq!(calls.installed.len(), 7);
            assert_eq!(calls.installed.last().unwrap().0, DataManifest::NAME);
            for (name, restricted) in calls.installed {
                assert_eq!(restricted, name == QuarantineShard::NAME);
            }
        }

        #[test]
        fn a_source_change_during_install_stops_publication() {
            let (spec, candidate) = example();
            let mut calls = Calls {
                candidate: candidate.encode(4096, 32).unwrap(),
                change_during_install: true,
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Source(SourceError::Changed))
            );
            assert_eq!(calls.seen.last(), Some(&"release"));
        }

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        #[test]
        fn all_checked_objects_reach_the_store_before_publication() {
            let (_root, broker, call) = staging::live::store("manifest");
            let (spec, candidate) = example();
            let bytes = candidate.encode(4096, 32).unwrap();
            let mut calls = Calls {
                candidate: bytes.clone(),
                live: Some((broker, call)),
                ..Calls::default()
            };
            let id = materialise(&spec, &mut calls, 4096, 32).unwrap();
            assert_eq!(calls.installed.len(), 7);
            assert_eq!(calls.seen.last(), Some(&"publish"));
            let (mut broker, call) = calls.live.unwrap();
            assert_eq!(broker.read(call, id, 0..bytes.len() as u64).unwrap(), bytes);
            assert_eq!(
                broker.read(
                    call,
                    ObjectId::from_bytes(candidate.validation.quarantine.unwrap().shard),
                    0..1
                ),
                Err(broker::Error::NotFound)
            );
        }

        #[test]
        fn a_changed_shard_stops_before_the_first_install() {
            let (spec, candidate) = example();
            let mut calls = Calls {
                candidate: candidate.encode(4096, 32).unwrap(),
                wrong_file: true,
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Evidence)
            );
            assert!(calls.installed.is_empty());
            assert_eq!(calls.seen.last(), Some(&"outputs"));
        }

        #[test]
        fn a_changed_source_or_invalid_result_never_reaches_publish() {
            let (spec, mut candidate) = example();
            let mut calls = Calls {
                changed: true,
                candidate: candidate.encode(4096, 32).unwrap(),
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Source(SourceError::Changed))
            );
            assert_eq!(calls.seen, ["start", "prepare", "evidence", "recheck"]);
            candidate.validation.completeness = Completeness::Incomplete;
            let mut calls = Calls {
                candidate: candidate.encode(4096, 32).unwrap(),
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Incomplete)
            );
            assert!(!calls.seen.contains(&"publish"));
            let mut calls = Calls::default();
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Malformed)
            );
            assert_eq!(calls.seen, ["start", "prepare"]);
        }

        #[test]
        fn a_receipt_for_different_bytes_never_returns_a_manifest_id() {
            let (spec, candidate) = example();
            let mut calls = Calls {
                wrong_object: true,
                candidate: candidate.encode(4096, 32).unwrap(),
                ..Calls::default()
            };
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::WrongObject)
            );
            assert_eq!(calls.seen.last(), Some(&"publish"));
        }

        #[test]
        fn source_without_a_licence_stops_before_the_job() {
            let (mut spec, _) = example();
            spec.sources.0[0].licence = None;
            let mut calls = Calls::default();
            assert_eq!(
                materialise(&spec, &mut calls, 4096, 32),
                Err(PublicationError::Source(SourceError::Licence))
            );
            assert_eq!(calls.seen, ["start"]);
        }
    }
}

#[test]
fn unknown_declared_purposes_cannot_grant_access() {
    for purposes in [
        vec!["other".into()],
        vec!["training".into(), "other".into()],
    ] {
        let current = DataSource {
            purposes: Set(purposes),
            ..source()
        };
        let registered = register_source(current.clone(), &current).unwrap();
        let access = Access {
            purpose_id: 1,
            purpose: &current.purposes.0[0],
            locality: current.locality,
        };
        assert_eq!(
            registered.check(&current, &access),
            Err(SourceError::Purpose)
        );
    }
}
