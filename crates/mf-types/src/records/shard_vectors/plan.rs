use super::*;
use std::collections::BTreeMap;

fn check_manifest(i: &Json, stage: &str) -> Result<(), Reason> {
    let spec_bytes = bytes(&i["spec_hex"]);
    let manifest_bytes = bytes(&i["manifest_hex"]);
    let schema_bytes = bytes(&i["ordered_schema_hex"]);
    let spec = ManifestSpec::decode(&spec_bytes, LIMIT, DEPTH);
    let manifest = DataManifest::decode(&manifest_bytes, LIMIT, DEPTH);
    let schema = OrderedSchema::decode(&schema_bytes, LIMIT, DEPTH).unwrap();
    assert_eq!(schema.encode(LIMIT, DEPTH).unwrap(), schema_bytes);
    if let Ok(value) = &spec {
        assert_eq!(value.encode(LIMIT, DEPTH).unwrap(), spec_bytes);
        assert_eq!(value.ordered_schema, blob(&schema_bytes));
    }
    if let Ok(value) = &manifest {
        assert_eq!(value.encode(LIMIT, DEPTH).unwrap(), manifest_bytes);
        assert_eq!(value.ordered_schema, blob(&schema_bytes));
    }
    assert_eq!(
        stage,
        if spec.is_err() || manifest.is_err() {
            "decode"
        } else {
            "admission"
        }
    );
    let spec = spec?;
    let manifest = manifest?;
    let rows = list(&i["rows"]);
    let occurrences: Vec<_> = rows.iter().map(occurrence).collect();
    let accepted = rows
        .iter()
        .zip(&occurrences)
        .map(|(row, occurrence)| AcceptedRow {
            occurrence,
            raw_start: n(&row["raw_start"]),
            raw_end: n(&row["raw_end"]),
            elements: n(&row["length"]),
        });
    manifest.check_shards(&spec, &schema.kind, accepted)
}

fn check_profile(i: &Json, profiles: &BTreeMap<String, Vec<u8>>) -> Result<(), Reason> {
    let altered = &profiles[i["profile_source"].as_str().unwrap()];
    assert!(ParquetProfile::decode(altered, LIMIT, DEPTH).is_err());
    let plan = bytes(&i["plan_hex"]);
    let mut fields = Fields::exact(&plan, 4).unwrap();
    assert_eq!(fields.take().unwrap(), ShardPlan::NAME.as_bytes());
    assert_eq!(
        fields.field::<Representation>(DEPTH).unwrap(),
        Representation::Parquet
    );
    let limit = fields.field::<u64>(DEPTH).unwrap();
    assert!(limit > 0);
    assert_eq!(
        fields.field::<Option<[u8; 32]>>(DEPTH).unwrap(),
        Some(blob(altered))
    );
    fields.end().unwrap();
    ShardPlan::decode(&plan, LIMIT, DEPTH).map(|_| ())
}

#[test]
fn independent_shard_plans() {
    let profiles: BTreeMap<_, _> =
        include_str!("../../../../../schemas/contracts/vectors/negative.jsonl")
            .lines()
            .map(|line| serde_json::from_str::<Json>(line).unwrap())
            .filter(|row| row["record"] == "ParquetProfile")
            .map(|row| (row["id"].as_str().unwrap().to_owned(), bytes(&row["hex"])))
            .collect();
    let mut cases = BTreeSet::new();
    let mut changed_profiles = BTreeSet::new();
    let mut accepted = 0;
    for line in
        include_str!("../../../../../schemas/contracts/vectors/shard-plan-admission.jsonl").lines()
    {
        let row: Json = serde_json::from_str(line).unwrap();
        let case = row["case"].as_str().unwrap();
        assert!(cases.insert(case.to_owned()));
        let i = &row["inputs"];
        let expected = &row["expected"];
        let result = match row["check"].as_str().unwrap() {
            "bare_shard" => {
                let raw = bytes(&i["shard_hex"]);
                let shard = Shard::read(&raw, DEPTH).unwrap();
                let e = &expected["shard"];
                assert_eq!(shard.content.as_slice(), bytes(&e["content"]));
                assert_eq!(shard.elements, n(&e["elements"]));
                assert_eq!(
                    e["representation"][0],
                    format!("{:?}", shard.representation)
                );
                assert!(shard.spans.is_empty() && list(&e["spans"]).is_empty());
                assert_eq!(encode(&shard, LIMIT, DEPTH).unwrap(), raw);
                Ok(())
            }
            "profile" => {
                assert!(changed_profiles.insert(i["profile_source"].as_str().unwrap().to_owned()));
                check_profile(i, &profiles)
            }
            "shard_plan" => check_manifest(i, expected["stage"].as_str().unwrap()),
            _ => panic!("unknown check {case}"),
        };
        let disposition = match result {
            Ok(()) => {
                accepted += 1;
                "Accepted".to_string()
            }
            Err(reason) => format!("{reason:?}"),
        };
        assert_eq!(disposition, row["disposition"], "{case}");
    }
    assert_eq!(
        (cases.len(), changed_profiles.len(), accepted),
        (57, 21, 10)
    );
}
