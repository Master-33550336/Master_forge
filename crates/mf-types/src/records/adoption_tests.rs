use super::*;

#[test]
fn only_standalone_wire_names_negotiate() {
    let schema = DirectoryIdentity::SCHEMA;
    for name in ["DirectoryIdentity", "Preview", "Consent"] {
        assert_eq!(Record::schema(&format!("{name}@1")), Some(schema), "{name}");
        assert_eq!(Record::schema(&format!("{name}@2")), None);
    }
    assert_eq!(Record::schema("PreviewRecord@1"), None);
    assert_eq!(Record::schema("ConsentRecord@1"), None);
    assert_ne!(schema, Adopt::SCHEMA);
}

#[test]
fn adoption_schema_pins_its_readme() {
    let readme = include_bytes!("../../../../schemas/contracts/adoption/README.md");
    let mut hash = blake3::Hasher::new_derive_key("w1 contracts/1 schema");
    hash.update(&1u64.to_le_bytes());
    hash.update(&(readme.len() as u64).to_le_bytes());
    hash.update(readme);
    let pin = format!("# README digest = {}", hash.finalize().to_hex());
    assert!(
        include_str!("../../../../schemas/contracts/adoption.toml")
            .lines()
            .any(|s| s == pin)
    );
}

const LIMIT: usize = 4096;
const DEPTH: usize = 16;

fn standalone(tuple: &impl Value, name: &str) -> Vec<u8> {
    let bytes = encode(tuple, LIMIT, DEPTH).unwrap();
    let mut fields = Vec::<Box<[u8]>>::read(&bytes, DEPTH).unwrap();
    fields.insert(0, name.as_bytes().into());
    encode(&fields, LIMIT, DEPTH).unwrap()
}

#[test]
fn standalone_fields_match_the_unversioned_tuples() {
    let p = Preview {
        directory: DirectoryGrant {
            grant: [5; 16],
            identity: [1; 32],
            site: Some([2; 32]),
        },
        manifest: Some([3; 32]),
        proposed: Project {
            catalog_id: 4,
            uuid: [6; 16],
        },
        changes: vec![".masterforge/".into(), ".masterforge/project".into()],
        collisions: vec!["data".into()],
    };
    let c = Consent {
        preview: [4; 32],
        grants: Set(vec![[1; 16], [2; 16]]),
        create_manifest: true,
    };
    let preview = standalone(&p, "Preview@1");
    let consent = standalone(&c, "Consent@1");
    assert_eq!(PreviewRecord::from(p).encode(LIMIT, DEPTH), Ok(preview));
    assert_eq!(ConsentRecord::from(c).encode(LIMIT, DEPTH), Ok(consent));
}

#[test]
fn rehashing_modified_records_cannot_reuse_approval() {
    use AdoptionError::*;
    let id = DirectoryIdentity {
        platform: DirectoryPlatform::Unix,
        device: 9,
        file: 10,
    };
    let live = DirectoryGrant {
        grant: [3; 16],
        identity: id.object_id(LIMIT, DEPTH).unwrap(),
        site: None,
    };
    let mut p = PreviewRecord {
        directory: live.clone(),
        manifest: None,
        proposed: Project {
            catalog_id: 1,
            uuid: [9; 16],
        },
        changes: vec![".masterforge/".into(), ".masterforge/project".into()],
        collisions: vec![],
    };
    let mut c = ConsentRecord {
        preview: p.object_id(LIMIT, DEPTH).unwrap(),
        grants: Set(vec![live.grant]),
        create_manifest: true,
    };
    let approved = c.object_id(LIMIT, DEPTH).unwrap();
    let check = |p: &PreviewRecord, c: &ConsentRecord, live: &DirectoryGrant| {
        c.check_approval(p, &id, live, &approved, LIMIT, DEPTH)
    };
    assert_eq!(check(&p, &c, &live), Ok(()));
    let mut replaced = live.clone();
    replaced.identity[0] ^= 1;
    assert_eq!(check(&p, &c, &replaced), Err(DirectoryChanged));
    p.directory.identity = replaced.identity;
    // Even matching client and cached IDs must agree with the fresh observation.
    assert_eq!(check(&p, &c, &replaced), Err(DirectoryChanged));
    assert_eq!(check(&p, &c, &live), Err(DirectoryChanged));
    p.directory = live.clone();
    p.directory.site = Some([7; 32]);
    assert_eq!(check(&p, &c, &live), Err(GrantChanged));
    p.directory = live.clone();
    p.directory.grant[0] ^= 1;
    assert_eq!(check(&p, &c, &live), Err(GrantChanged));
    assert_eq!(check(&p, &c, &p.directory), Err(PreviewChanged));
    c.preview = p.object_id(LIMIT, DEPTH).unwrap();
    assert_eq!(check(&p, &c, &p.directory), Err(ConsentChanged));
    assert_eq!(
        c.check_approval(&p, &id, &p.directory, &approved, 1, DEPTH),
        Err(Codec(Reason::Size))
    );
    assert_eq!(
        c.check_approval(&p, &id, &p.directory, &approved, LIMIT, 0),
        Err(Codec(Reason::Depth))
    );
}

#[test]
fn binding_checks_the_project_grant_revision_and_exact_file() {
    use AdoptionError::*;
    let manifest = ProjectManifest {
        uuid: [1; 16],
        revision: 2,
        features: Set(vec![]),
        references: vec![],
        environment: [3; 32],
    };
    let preview = PreviewRecord {
        directory: DirectoryGrant {
            grant: [4; 16],
            identity: [5; 32],
            site: None,
        },
        manifest: None,
        proposed: Project {
            catalog_id: 1,
            uuid: manifest.uuid,
        },
        changes: vec![],
        collisions: vec![],
    };
    let binding = Binding {
        project: preview.proposed.clone(),
        directory: preview.directory.clone(),
        revision: manifest.revision,
        manifest: manifest.object_id(LIMIT, DEPTH).unwrap(),
        consent: [6; 32],
    };
    let check = |b: &Binding, m: &ProjectManifest| {
        b.check_references(&preview, &binding.consent, m, LIMIT, DEPTH)
    };
    assert_eq!(check(&binding, &manifest), Ok(()));
    let mut stale = preview.clone();
    stale.manifest = Some([0; 32]);
    assert_eq!(
        binding.check_references(&stale, &binding.consent, &manifest, LIMIT, DEPTH),
        Err(BindingChanged)
    );
    for i in 0..6 {
        let mut b = binding.clone();
        let mut m = manifest.clone();
        match i {
            0 => b.project.catalog_id += 1,
            1 => b.directory.grant[0] ^= 1,
            2 => b.revision += 1,
            3 => b.manifest[0] ^= 1,
            4 => {
                m.uuid[0] ^= 1;
                b.manifest = m.object_id(LIMIT, DEPTH).unwrap();
            }
            _ => b.consent[0] ^= 1,
        }
        let expected = if i == 5 {
            ConsentChanged
        } else {
            BindingChanged
        };
        assert_eq!(check(&b, &m), Err(expected), "{i}");
    }
    let mut bytes = manifest.encode(LIMIT, DEPTH).unwrap();
    assert_eq!(
        ProjectManifest::decode_file(&bytes, LIMIT, DEPTH),
        Ok(manifest)
    );
    assert_eq!(
        ProjectManifest::decode_file(&bytes, bytes.len() - 1, DEPTH),
        Err(InvalidManifest)
    );
    bytes[16 + ProjectManifest::NAME.len() - 1] = b'2';
    assert_eq!(
        ProjectManifest::decode_file(&bytes, LIMIT, DEPTH),
        Err(UnsupportedManifest)
    );
}
