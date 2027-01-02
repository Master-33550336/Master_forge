use super::*;

pub(super) fn digest(expected: [u8; 32], files: &[&[u8]]) {
    let mut h = blake3::Hasher::new_derive_key("w1 contracts/1 schema");
    h.update(&(files.len() as u64).to_le_bytes());
    for bytes in files {
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(bytes);
    }
    assert_eq!(h.finalize().as_bytes(), &expected);
}

#[test]
fn primitives_reject_alternate_spellings() {
    assert!(bool::read(&[2], 1).is_err());
    assert!(False::read(&[1], 1).is_err());
    assert!(String::read(&[0xff], 1).is_err());
    assert!(u32::read(&[0; 3], 1).is_err());
    assert!(<[u8; 32]>::read(&[0; 31], 1).is_err());
    for value in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN] {
        assert!(encode(&value, 8, 1).is_err());
        assert!(f64::read(&value.to_le_bytes(), 1).is_err());
    }
    assert_eq!(encode(&-0.0f64, 8, 1).unwrap(), (-0.0f64).to_le_bytes());
    assert!(NonEmpty::<u64>::read(&[0; 8], 1).is_err());
    assert!(encode(&NonEmpty(Vec::<u64>::new()), 8, 1).is_err());
    assert!(ProofScope::read(b"float32", 1).is_err());
    let mut option = encode(&Some(7u64), 64, 1).unwrap();
    assert_eq!(Option::<u64>::read(&option, 1), Ok(Some(7)));
    option[0] = 2;
    assert_eq!(Option::<u64>::read(&option, 1), Err(Reason::UnknownEnum));
    option[0] = 0;
    assert!(Option::<u64>::read(&option, 1).is_err());
}

#[test]
fn data_source_requires_split_after_revision() {
    let source = DataSource {
        revision: [1; 32],
        split: "train".into(),
        content: [2; 32],
        licence: None,
        purposes: Set(vec![]),
        locality: [3; 32],
    };
    let bytes = encode(&source, 256, 32).unwrap();
    assert_eq!(DataSource::read(&bytes, 32).unwrap(), source);

    let mut fields = Vec::<Box<[u8]>>::read(&bytes, 32).unwrap();
    assert_eq!(fields[0].as_ref(), source.revision);
    assert_eq!(fields.remove(1).as_ref(), b"train");
    let old = encode(&fields, 256, 32).unwrap();
    assert_eq!(DataSource::read(&old, 32), Err(Reason::Count));
}

#[test]
fn local_data_bounds_are_symmetric() {
    let mut v = Validation {
        framed: 3,
        accepted: 1,
        rejected: 1,
        quarantined: 1,
        reasons: Set(vec![
            ReasonCount {
                disposition: Disposition::Rejected,
                reason: "r".into(),
                count: 1,
            },
            ReasonCount {
                disposition: Disposition::Quarantined,
                reason: "q".into(),
                count: 1,
            },
        ]),
        quarantine: Some(Quarantine { shard: [1; 32] }),
        completeness: Completeness::Complete,
        tolerance: Fraction {
            numerator: 0,
            denominator: 1,
        },
        report: [3; 32],
    };
    let mut extra = encode(v.quarantine.as_ref().unwrap(), 128, 32).unwrap();
    assert_eq!(extra.len(), 8 + 8 + 32);
    extra[0] = 2;
    extra.extend_from_slice(&32u64.to_le_bytes());
    extra.extend_from_slice(&[2; 32]);
    assert_eq!(Quarantine::read(&extra, 32), Err(Reason::Count));

    let mut bytes = encode(&v, 4096, 32).unwrap();
    assert_eq!(Validation::read(&bytes, 32).unwrap(), v);
    bytes[16] = 4;
    assert!(Validation::read(&bytes, 32).is_err());
    for change in 0..6 {
        let mut invalid = v.clone();
        match change {
            0 => invalid.accepted = u64::MAX,
            1 => invalid.quarantine = None,
            2 => invalid.reasons.0[0].count = 0,
            3 => invalid.tolerance.denominator = 0,
            4 => invalid.tolerance.numerator = 2,
            _ => invalid.reasons.0.push(invalid.reasons.0[1].clone()),
        }
        assert!(encode(&invalid, 4096, 32).is_err());
    }
    v.reasons.0.reverse();
    assert!(encode(&v, 4096, 32).is_err());
    let slice = InputSlice {
        manifest: [0; 32],
        record: 0,
        start: 2,
        end: 2,
    };
    assert!(encode(&slice, 256, 4).is_err());
}

#[test]
fn policy_identity_binds_raw_bytes_and_domain() {
    let raw = [0, 200];
    let id = policy_id(&raw);
    assert_ne!(id, policy_id(&[0, 201]));
    assert_ne!(id, policy_id("\0\u{c8}".as_bytes()));
    assert_ne!(id, identity("w1 program/1", POLICY_SCHEMA, &raw));
}

#[test]
fn recipe_family_negotiates_only_version_one() {
    let schema = Record::schema("ManifestSpec@1").expect("missing manifest spec");
    for name in [
        "Purpose",
        "ManifestSpec",
        "Framing",
        "OrderedSchema",
        "Normalization",
        "ValidationReport",
        "Quarantine",
        "DedupParams",
        "DedupStats",
        "DuplicateKeys",
        "SuppliedOrder",
    ] {
        assert_eq!(Record::schema(&format!("{name}@1")), Some(schema), "{name}");
        assert_eq!(Record::schema(&format!("{name}@2")), None);
    }
    assert_ne!(schema, DataManifest::SCHEMA);
}

#[test]
fn recipe_schema_pins_its_readme() {
    check_readme(
        include_bytes!("../../../../schemas/contracts/recipe/README.md"),
        include_str!("../../../../schemas/contracts/recipe.toml"),
    );
}

#[test]
fn shard_plan_uses_the_data_schema_and_pins_its_rules() {
    assert_eq!(Record::schema("ShardPlan@1"), Some(DataManifest::SCHEMA));
    assert_eq!(Record::schema("ShardPlan@2"), None);
    check_readme(
        include_bytes!("../../../../schemas/contracts/data/README.md"),
        include_str!("../../../../schemas/contracts/data.toml"),
    );
}

fn check_readme(readme: &[u8], family: &str) {
    let mut hash = blake3::Hasher::new_derive_key("w1 contracts/1 schema");
    hash.update(&1u64.to_le_bytes());
    hash.update(&(readme.len() as u64).to_le_bytes());
    hash.update(readme);
    let pin = format!("# README digest = {}", hash.finalize().to_hex());
    assert!(family.lines().any(|s| s == pin));
}

#[test]
fn shard_profile_is_negotiated_and_pins_its_rules() {
    let schema = Record::schema("ParquetProfile@1").expect("missing shard profile");
    assert_ne!(schema, DataManifest::SCHEMA);
    assert_eq!(Record::schema("ParquetProfile@2"), None);
    let rules = include_bytes!("../../../../schemas/contracts/shards/README.md");
    let mut hash = blake3::Hasher::new_derive_key("w1 contracts/1 schema");
    hash.update(&1u64.to_le_bytes());
    hash.update(&(rules.len() as u64).to_le_bytes());
    hash.update(rules);
    let pin = format!("# README digest = {}", hash.finalize().to_hex());
    assert!(
        include_str!("../../../../schemas/contracts/shards.toml")
            .lines()
            .any(|s| s == pin)
    );
}
