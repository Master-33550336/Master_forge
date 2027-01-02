use super::*;
use serde_json::Value as Json;
use std::collections::BTreeMap;

const DEPTH: usize = 64;
const LIMIT: usize = 4096;

fn bytes(value: &Json) -> Vec<u8> {
    let hex = value.as_str().unwrap();
    assert!(hex.is_ascii() && hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn id(value: &Json) -> [u8; 32] {
    bytes(&Json::from(
        value.as_str().unwrap().strip_prefix("0x").unwrap(),
    ))
    .try_into()
    .unwrap()
}

fn directory(input: &Json, expected: &Json) -> Result<(), AdoptionError> {
    use DirectoryObservation::*;
    let os = &input["observed"];
    let seen = match input["handle"].as_str() {
        None | Some("path") => Missing,
        Some("file") => Other,
        Some("directory") if os.is_null() => Unavailable,
        Some("directory") => Directory(match os["platform"].as_str().unwrap() {
            "Unix" => DirectoryIdentity {
                platform: DirectoryPlatform::Unix,
                device: os["st_dev"].as_u64().unwrap(),
                file: os["st_ino"].as_u64().unwrap(),
            },
            "Windows" => DirectoryIdentity {
                platform: DirectoryPlatform::Windows,
                device: os["volume_serial"].as_u64().unwrap(),
                file: (os["file_index_high"].as_u64().unwrap() << 32)
                    | os["file_index_low"].as_u64().unwrap(),
            },
            _ => panic!("unrecognized platform"),
        }),
        _ => panic!("unrecognized handle"),
    };
    let identity = seen.check(
        input["peer_approved"].as_bool().unwrap_or(true),
        input.get("retained_id").map(id),
        LIMIT,
        DEPTH,
    )?;
    let raw = bytes(&expected["identity_hex"]);
    assert_eq!(identity.encode(raw.len(), DEPTH).unwrap(), raw);
    assert_eq!(
        identity.object_id(raw.len(), DEPTH).unwrap(),
        id(&expected["object_id"])
    );
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Snapshot {
    preview: PreviewRecord,
    consent: ConsentRecord,
    binding: Binding,
    approved_id: [u8; 32],
}

impl Snapshot {
    fn read(input: &Json) -> Self {
        Self {
            preview: PreviewRecord::decode(&bytes(&input["preview_hex"]), LIMIT, DEPTH).unwrap(),
            consent: ConsentRecord::decode(&bytes(&input["consent_hex"]), LIMIT, DEPTH).unwrap(),
            binding: Binding::decode(&bytes(&input["binding_hex"]), LIMIT, DEPTH).unwrap(),
            approved_id: id(&input["approved_id"]),
        }
    }
}

fn single_change(baseline: &Json, input: &Json, field: &Json) {
    assert_eq!(input["identity_hex"], baseline["identity_hex"]);
    assert_eq!(input["live_directory_hex"], baseline["live_directory_hex"]);
    let mut old = Snapshot::read(baseline);
    let new = Snapshot::read(input);
    if !field.is_null() {
        assert_ne!(new, old);
        match field.as_str().unwrap() {
            "consent.preview" => old.consent.preview = new.consent.preview,
            "preview.changes" => old.preview.changes.clone_from(&new.preview.changes),
            "preview.directory.identity" => {
                old.preview.directory.identity = new.preview.directory.identity
            }
            "preview.directory.grant" => old.preview.directory.grant = new.preview.directory.grant,
            "preview.directory.site" => old.preview.directory.site = new.preview.directory.site,
            "consent.grants" => old.consent.grants.clone_from(&new.consent.grants),
            "consent.create_manifest" => old.consent.create_manifest = new.consent.create_manifest,
            "approved_id" => old.approved_id = new.approved_id,
            "binding.consent" => old.binding.consent = new.binding.consent,
            "binding.directory.identity" => {
                old.binding.directory.identity = new.binding.directory.identity
            }
            "binding.directory.grant" => old.binding.directory.grant = new.binding.directory.grant,
            "binding.directory.site" => old.binding.directory.site = new.binding.directory.site,
            "binding.project.catalog_id" => {
                old.binding.project.catalog_id = new.binding.project.catalog_id
            }
            "binding.project.uuid" => old.binding.project.uuid = new.binding.project.uuid,
            _ => panic!("unknown change {field}"),
        }
    }
    assert_eq!(new, old, "{field}");
}

fn approval(
    input: &Json,
    expected: &Json,
    manifest: &ProjectManifest,
    create: bool,
) -> Result<(), AdoptionError> {
    let limit = LIMIT;
    let observed = DirectoryIdentity::decode(&bytes(&input["identity_hex"]), limit, DEPTH).unwrap();
    let live = DirectoryGrant::read(&bytes(&input["live_directory_hex"]), DEPTH).unwrap();
    let p = PreviewRecord::decode(&bytes(&input["preview_hex"]), limit, DEPTH).unwrap();
    let c = ConsentRecord::decode(&bytes(&input["consent_hex"]), limit, DEPTH).unwrap();
    let approved = id(&input["approved_id"]);
    assert_eq!(
        p.object_id(limit, DEPTH).unwrap(),
        id(&expected["preview_id"])
    );
    assert_eq!(
        c.object_id(limit, DEPTH).unwrap(),
        id(&expected["consent_id"])
    );
    c.check_approval(&p, &observed, &live, &approved, limit, DEPTH)?;
    if create {
        assert_eq!(p.manifest, None);
        assert_eq!(p.changes, [".masterforge/", ".masterforge/project"]);
        c.check_creation()
    } else {
        assert_eq!(p.manifest, Some(manifest.object_id(limit, DEPTH).unwrap()));
        let b = Binding::decode(&bytes(&input["binding_hex"]), limit, DEPTH).unwrap();
        b.check_references(&p, &approved, manifest, limit, DEPTH)
    }
}

fn file(input: &Json, expected: &Json) -> Result<(), AdoptionError> {
    let raw = bytes(&input["file_hex"]);
    let result = ProjectManifest::decode_file(&raw, raw.len(), DEPTH);
    assert_eq!(expected["read_only_recovery"], result.is_err());
    let m = result?;
    assert_eq!(
        m.object_id(raw.len(), DEPTH).unwrap(),
        id(&expected["object_id"])
    );
    assert_eq!(
        m.encode(raw.len(), DEPTH).unwrap(),
        bytes(&expected["export_hex"])
    );
    assert_eq!(bytes(&expected["export_hex"]), raw);
    Ok(())
}

#[test]
fn adoption_dispositions_and_object_ids() {
    let rows = include_str!("../../../../schemas/contracts/vectors/adoption-admission.jsonl");
    let mut cases = BTreeMap::new();
    for line in rows.lines() {
        let row: Json = serde_json::from_str(line).unwrap();
        let name = row["case"].as_str().unwrap().to_owned();
        assert!(cases.insert(name, row).is_none());
    }
    assert_eq!(cases.len(), 29);
    let raw = bytes(&cases["exact_file"]["inputs"]["file_hex"]);
    assert_eq!(
        bytes(&cases["one_byte_short"]["inputs"]["file_hex"]),
        raw[..raw.len() - 1]
    );
    let extra = bytes(&cases["trailing_byte"]["inputs"]["file_hex"]);
    assert_eq!(extra.len(), raw.len() + 1);
    assert!(extra.starts_with(&raw));
    let manifest = ProjectManifest::decode_file(&raw, raw.len(), DEPTH).unwrap();
    for (name, row) in &cases {
        let input = &row["inputs"];
        let expected = &row["expected"];
        let result = match row["check"].as_str().unwrap() {
            "directory" => directory(input, expected),
            "binding" => {
                single_change(&cases["unchanged"]["inputs"], input, &expected["changed"]);
                approval(input, expected, &manifest, false)
            }
            "create" => approval(input, expected, &manifest, true),
            "manifest" => file(input, expected),
            _ => panic!("unrecognized check for {name}"),
        };
        let got = match result {
            Ok(()) => "Accepted".to_owned(),
            Err(e) => format!("{e:?}"),
        };
        assert_eq!(row["disposition"], got, "{name}");
    }
}
