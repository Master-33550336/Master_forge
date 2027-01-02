use super::*;
use mf_types::segment::{SealRequest, SegmentStore, examples::*};
use rusqlite::Connection;
use std::collections::BTreeSet;

fn count(db: &Connection, table: &str) -> i64 {
    db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

fn inspect(root: &Fixture) -> Connection {
    let db = Connection::open(root.0.join("catalog.sqlite")).unwrap();
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "ok"
    );
    assert_eq!(count(&db, "pragma_foreign_key_check"), 0);
    db
}

fn sides(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .flat_map(|name| [format!("before {name}"), format!("after {name}")])
        .collect()
}

pub(super) fn child(root: &Path, action: &str) {
    let mut store = Store::open(root, Grant::fixed(DOMAIN), config()).unwrap();
    match action {
        "open" => (),
        "record" => {
            let first = store.snapshot().unwrap().head(PROJECT).unwrap();
            let parent = store
                .snapshot()
                .unwrap()
                .revision(PROJECT, first.revision.unwrap())
                .unwrap()
                .0
                .id();
            submit(&mut store, first, Some(parent));
        }
        "stream" => {
            drop(store);
            let cfg = Config::new(
                Some(2.),
                Bytes::new(64),
                Bytes::new(1 << 20),
                Bytes::new(1 << 30),
                Bytes::new(1 << 20),
            )
            .unwrap();
            store = Store::open(root, Grant::fixed(DOMAIN), cfg).unwrap();
            let data = vec![17; 131_072];
            let kind = ObjectType::BLOB;
            let length = Bytes::new(data.len() as u64);
            let spec = ObjectSpec {
                kind,
                length,
                expected: kind.id_of(&data),
            };
            store.put(spec, &data[..], length).unwrap();
        }
        "project" => store.create_project(PROJECT).unwrap(),
        "revision" => {
            advance(&mut store);
        }
        "metadata" => {
            let tx = store.db.transaction().unwrap();
            for &(name, statement) in METADATA {
                assert_eq!(commit::write(&tx, name, statement, []).unwrap(), 1);
            }
            commit::finish(tx).unwrap();
        }
        "seal" => {
            store.seal(request()).unwrap();
        }
        "release" => {
            let h = store.seal(request()).unwrap();
            SegmentStore::release(&mut store, h).unwrap();
        }
        "pin" | "unpin" | "gc" => {
            let o = put(&mut store);
            let p = store.pin(o).unwrap();
            if action != "pin" {
                store.release(p).unwrap();
            }
            if action == "gc" {
                store.gc(3).unwrap();
            }
        }
        _ => panic!("unexpected writer"),
    }
}

#[test]
fn scope_writes() {
    require_local_store!();
    for (action, table) in [("open", "domain"), ("project", "project")] {
        for point in sides(&[table]) {
            let root = Fixture::new();
            kill_at(&root.0, action, &point);
            assert_eq!(
                count(&inspect(&root), table),
                i64::from(point.starts_with("after"))
            );
        }
    }
}

const REVISION: &[&str] = &[
    "object",
    "artifact",
    "air_identity",
    "identity_decision",
    "revision",
    "execution_index",
    "revision_object",
    "edge",
    "head",
    "event",
    "outbox",
    "receipt",
];

// Tables whose higher-level writers are outside the store. Exercise real rows
// under the same FK constraints, transaction and crash barriers as revisions.
const METADATA: &[(&str, &str)] = &[
    ("binding", "INSERT INTO binding VALUES(1,'fixture')"),
    (
        "membership",
        "INSERT INTO membership VALUES(1,'fixture','owner')",
    ),
    ("run", "INSERT INTO run VALUES(1,'run',1,1,1,1,1,'active')"),
    ("tag", "INSERT INTO tag VALUES(1,'run','fixture')"),
    (
        "reservation",
        "INSERT INTO reservation VALUES(1,'budget',NULL,100,1,0,'unit')",
    ),
    (
        "attempt",
        "INSERT INTO attempt VALUES(1,'run',1,'req','local',NULL,5,'succeeded','budget',1,1)",
    ),
    (
        "observation_batch",
        "INSERT INTO observation_batch VALUES(1,'run',1,1,zeroblob(32))",
    ),
    (
        "scalar",
        "INSERT INTO scalar VALUES(1,'run',1,1,'loss',1,1.25,'nats')",
    ),
    (
        "run_output",
        "INSERT INTO run_output VALUES(1,'run',1,1,'metric',1)",
    ),
    (
        "charge",
        "INSERT INTO charge VALUES(1,'local','receipt','run',1,1,'unit',1)",
    ),
    (
        "replica",
        "INSERT INTO replica SELECT domain,digest,'local',1,'verified' FROM object",
    ),
    (
        "proof_record",
        "INSERT INTO proof_record SELECT project,1,id,id,id,1,'unknown' FROM artifact",
    ),
    (
        "knowledge_record",
        "INSERT INTO knowledge_record VALUES(1,1,'fixture',1,zeroblob(32),'all','fixture')",
    ),
    (
        "model_state",
        "INSERT INTO model_state SELECT project,1,1,id,id,1 FROM artifact",
    ),
    (
        "grant_record",
        "INSERT INTO grant_record SELECT project,'grant',id,'fixture','read',0,1,10,0 FROM artifact",
    ),
    ("sync_cursor", "INSERT INTO sync_cursor VALUES(1,'local',1)"),
];

fn tables(db: &Connection) -> BTreeSet<String> {
    db.prepare("SELECT name FROM sqlite_schema WHERE type='table'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn schema_cut_inventory() {
    require_local_store!();
    let reference = Fixture::new();
    let store = open(&reference);
    let mut inventory: BTreeSet<_> = REVISION
        .iter()
        .copied()
        .chain(METADATA.iter().map(|p| p.0))
        .chain(["domain", "project", "pin", "segment_request", "part"])
        .map(str::to_owned)
        .collect();
    assert_eq!(inventory, tables(&store.db));
    // Chunk ingestion is off. Only creation of its relation is legal.
    assert_eq!(count(&store.db, "part"), 0);
    let schema = store
        .db
        .prepare("SELECT name FROM sqlite_schema WHERE sql IS NOT NULL")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<String>>>()
        .unwrap();
    let mut points = vec![
        "migration begin".to_owned(),
        "before validation".into(),
        "after validation".into(),
        "migration published".into(),
    ];
    for name in schema {
        points.extend(sides(&[&format!("create {name}")]));
    }
    for version in 1..=migration::STEPS.len() {
        points.extend(sides(&[&format!("version {version}")]));
    }
    points.extend(sides(&["legacy quota", "backfill decisions"]));
    for table in ["domain", "artifact", "revision", "grant_record"] {
        for step in [
            "before rebuild",
            "after drop",
            "before copy",
            "after rebuild",
        ] {
            points.push(format!("{step} {table}"));
        }
    }
    for point in &points {
        let root = Fixture::new();
        kill_at(&root.0, "open", point);
        let db = inspect(&root);
        let published = point == "migration published";
        assert_eq!(
            count(&db, "sqlite_schema"),
            if published {
                count(&store.db, "sqlite_schema")
            } else {
                0
            },
            "{point}"
        );
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            if published {
                migration::LATEST as i64
            } else {
                0
            }
        );
        if let Some(name) = point.strip_prefix("after create ") {
            inventory.remove(name);
        }
        drop(db);
        assert_eq!(tables(&open(&root).db), tables(&store.db));
    }
    assert!(inventory.is_empty());
    eprintln!("{} schema cuts for {:?}", points.len(), tables(&store.db));
}

fn first(root: &Fixture) {
    let mut store = seeded(root);
    let body = put(&mut store);
    store
        .commit(PROJECT, Some(Head::EMPTY), change(body, 1))
        .unwrap();
}

#[test]
fn migration_publication() {
    require_local_store!();
    for point in [
        "migration begin",
        "after version 2",
        "after version 3",
        "after drop domain",
        "before copy artifact",
        "after rebuild revision",
        "after version 4",
        "before backfill decisions",
        "after backfill decisions",
        "after version 5",
        "before validation",
        "after validation",
        "migration published",
    ] {
        let root = Fixture::new();
        first(&root);
        downgrade_fixture(&root);
        kill_at(&root.0, "open", point);
        let db = inspect(&root);
        let published = point == "migration published";
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            if published { 8 } else { 1 }
        );
        assert_eq!(tables(&db).contains("execution_index"), published);
        drop(db);
        let mut store = open(&root);
        assert_eq!(
            store.snapshot().unwrap().head(PROJECT).unwrap().generation,
            1
        );
        assert_eq!(store.gc(2).unwrap(), 0);
    }
}

fn advance(store: &mut Store) -> Head {
    let data = b"second revision";
    let kind = ObjectType::BLOB;
    let length = Bytes::new(data.len() as u64);
    let body = store
        .put(
            ObjectSpec {
                kind,
                length,
                expected: kind.id_of(data),
            },
            &data[..],
            length,
        )
        .unwrap();
    let dep = put(store);
    let expected = Head {
        revision: Some(RevisionId::from_raw(1)),
        generation: 1,
    };
    store
        .commit(
            PROJECT,
            Some(expected),
            Change {
                request: RequestId::from_raw(2),
                revision_type: RevisionType::Architecture,
                license_id: "fixture",
                body,
                dependencies: &[dep],
                air: Some(AirIdentity {
                    ordered_root: SemDigest::from_bytes([9; 32]),
                }),
                discovery: Some(Discovery {
                    execution: [1; 32],
                    subject: [2; 32],
                    workload: [3; 32],
                }),
            },
        )
        .unwrap()
}

#[test]
fn revision_writes() {
    require_local_store!();
    let mut points = sides(REVISION);
    points.extend(sides(&["begin", "commit"]));
    points.extend(["after guard".to_owned(), "before reply".to_owned()]);
    for point in points {
        let root = Fixture::new();
        first(&root);
        kill_at(&root.0, "revision", &point);
        let published = matches!(point.as_str(), "after commit" | "before reply");
        let db = inspect(&root);
        for &table in REVISION {
            let old = i64::from(matches!(
                table,
                "object"
                    | "identity_decision"
                    | "artifact"
                    | "revision"
                    | "event"
                    | "outbox"
                    | "receipt"
                    | "head"
            ));
            let increment = i64::from(published && table != "head");
            assert_eq!(count(&db, table), old + increment, "{point} {table}");
        }
        drop(db);
        let mut store = open(&root);
        let snapshot = store.snapshot().unwrap();
        let head = snapshot.head(PROJECT).unwrap();
        assert_eq!(head.generation, if published { 2 } else { 1 }, "{point}");
        let (body, _) = snapshot.revision(PROJECT, head.revision.unwrap()).unwrap();
        store.files.verified(body).unwrap();
        assert_eq!(store.gc(3).unwrap(), u64::from(!published));
        // Re-delivery after a lost reply must not produce a second effect.
        assert_eq!(advance(&mut store).generation, 2);
        assert_eq!(count(&store.db, "outbox"), 2);
    }
}

#[test]
fn related_metadata_writes() {
    require_local_store!();
    let mut points = sides(&["commit"]);
    for &(name, _) in METADATA {
        points.extend(sides(&[name]));
    }
    for point in points {
        let root = Fixture::new();
        first(&root);
        kill_at(&root.0, "metadata", &point);
        let db = inspect(&root);
        for &(table, _) in METADATA {
            assert_eq!(
                count(&db, table),
                i64::from(point == "after commit"),
                "{point} {table}"
            );
        }
        assert_eq!(
            count(&db, "final_scalar"),
            i64::from(point == "after commit")
        );
        assert_eq!(
            count(&db, "final_run_output"),
            i64::from(point == "after commit")
        );
    }
}

pub(super) fn request() -> SealRequest<'static> {
    SealRequest {
        request: R1,
        bytes: SEGMENT,
        expected: segment_id(),
    }
}

#[test]
fn pins_and_releases() {
    require_local_store!();
    for (action, steps) in [
        (
            "seal",
            &[
                "object",
                "identity_decision",
                "pin",
                "segment_request",
                "commit",
            ][..],
        ),
        (
            "release",
            &["release segment", "drop segment pin", "commit"][..],
        ),
        ("pin", &["object", "identity_decision", "pin", "commit"][..]),
        ("unpin", &["release"][..]),
    ] {
        for point in sides(steps) {
            let root = Fixture::new();
            let old = if action == "release" {
                Some(open(&root).seal(request()).unwrap())
            } else {
                None
            };
            kill_at(&root.0, action, &point);
            let db = inspect(&root);
            let done = point == "after commit" || point == "after release";
            let releasing = matches!(action, "release" | "unpin");
            assert_eq!(
                count(&db, "pin"),
                i64::from(releasing != done),
                "{action} {point}"
            );
            assert_eq!(count(&db, "object"), i64::from(releasing || done));
            assert_eq!(
                count(&db, "identity_decision"),
                i64::from(releasing || done)
            );
            assert_eq!(
                count(&db, "segment_request"),
                i64::from(action == "release" || action == "seal" && done)
            );
            drop(db);
            let mut store = open(&root);
            if let Some(h) = old {
                assert_eq!(SegmentStore::read(&store, &h).is_err(), done);
            } else if action == "seal" {
                let h = store.seal(request()).unwrap();
                assert_eq!(SegmentStore::read(&store, &h).unwrap(), SEGMENT);
                assert_eq!(count(&store.db, "pin"), 1);
            }
        }
    }
}

#[test]
fn orphan_collection() {
    require_local_store!();
    for point in sides(&["unregister", "tombstone"]) {
        let root = Fixture::new();
        kill_at(&root.0, "gc", &point);
        let db = inspect(&root);
        assert_eq!(count(&db, "pin"), 0);
        assert_eq!(
            count(&db, "object"),
            i64::from(point == "before unregister")
        );
        drop(db);
        let mut store = open(&root);
        let live = store.files.path(blob().expected);
        assert_eq!(count(&store.db, "identity_decision"), 1);
        let trash = root.0.join("domains/1/trash/3").join(BLOB_ID);
        assert_ne!(live.exists(), trash.exists());
        assert_eq!(store.gc(3).unwrap(), u64::from(point != "after tombstone"));
        assert_eq!(fs::read(trash).unwrap(), b"abc");
    }
}

#[test]
fn interrupted_stream_never_publishes_a_prefix() {
    require_local_store!();
    let root = Fixture::new();
    kill_at(&root.0, "stream", "partial stream");
    let stage = fs::read_dir(root.0.join("domains/1/incoming"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("pending");
    let partial = fs::metadata(&stage).unwrap().len();
    assert!(partial > 0 && partial < 131_072);
    let mut store = open(&root);
    assert!(!stage.exists());
    assert_eq!(store.gc(1).unwrap(), 0);
}

#[test]
fn packed_object_upgrade_preserves_every_backing() {
    require_local_store!();
    for point in [
        "migration begin",
        "before rebuild object",
        "after drop object",
        "before copy object",
        "after rebuild object",
        "before version 8",
        "after version 8",
        "before validation",
        "after validation",
        "migration published",
    ] {
        let root = Fixture::new();
        let mut store = seeded(&root);
        let body = put(&mut store);
        let head = store
            .commit(PROJECT, Some(Head::EMPTY), change(body, 1))
            .unwrap();
        let handle = store.seal(request()).unwrap();
        let objects = |db: &Connection| {
            db.prepare("SELECT digest,kind,bytes,born,backing FROM object ORDER BY digest")
                .unwrap()
                .query_map([], |r| {
                    Ok((
                        r.get::<_, Vec<u8>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, i64>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                    ))
                })
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let original = objects(&store.db);
        assert_eq!(original.len(), 2);
        drop(store);
        let db = inspect(&root);
        db.execute_batch("PRAGMA foreign_keys=OFF; BEGIN").unwrap();
        let old = migration::definitions(migration::STEPS[0])
            .find(|d| d.starts_with("CREATE TABLE object ("))
            .unwrap();
        migration::rebuild(&db, &old).unwrap();
        db.execute_batch("PRAGMA user_version=5; COMMIT").unwrap();
        drop(db);
        kill_at(&root.0, "open", point);
        let db = inspect(&root);
        let version = db
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap();
        assert_eq!(version, if point == "migration published" { 8 } else { 5 });
        assert_eq!(objects(&db), original);
        drop(db);
        for _ in 0..2 {
            let mut store = open(&root);
            assert_eq!(store.snapshot().unwrap().head(PROJECT).unwrap(), head);
            assert_eq!(objects(&store.db), original);
            assert_eq!(
                SegmentStore::read(&store, &handle).unwrap(),
                request().bytes
            );
            assert_eq!(
                store
                    .db
                    .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                8
            );
        }
    }
}

#[test]
fn typed_air_cannot_enter_as_raw_bytes() {
    require_local_store!();
    let root = Fixture::new();
    let mut store = open(&root);
    for name in [
        "air-region",
        "air-parameters",
        "air-list",
        "air-rows",
        "air-gaps",
        "air-meaning",
        "manifest",
    ] {
        let kind = ObjectType::ALL
            .into_iter()
            .find(|k| k.name() == name)
            .unwrap();
        let spec = ObjectSpec::new(name, Bytes::new(3), kind.id_of(b"abc")).unwrap();
        assert!(store.put(spec, &b"abc"[..], spec.length).is_err());
        assert!(!store.files.path(spec.expected).exists());
    }
}

fn candidate(generation: u64, parent: Option<ObjectId>) -> (record::Archive, record::Manifest) {
    let (mut archive, region) = record::tests::chain(300, 6 + generation as usize);
    let id = archive.pack(&region, record::Summary::default()).unwrap();
    let root = archive
        .unpack(id, &mut record::Uses::default(), &record::AddFixture)
        .unwrap()
        .root;
    let lock = archive.put(ObjectType::BLOB, b"registry".to_vec()).unwrap();
    let source = archive
        .put(ObjectType::BLOB, vec![generation as u8; 65537])
        .unwrap();
    let provenance = archive.put(ObjectType::BLOB, b"example".to_vec()).unwrap();
    (
        archive,
        record::Manifest {
            parents: parent.into_iter().collect(),
            generation,
            record: id,
            root,
            lock,
            source: Some(source),
            attachments: vec![(1, provenance)],
        },
    )
}
fn submit(store: &mut Store, prior: Head, parent: Option<ObjectId>) -> Head {
    let (a, m) = candidate(prior.generation, parent);
    store
        .publish_record(
            record::Publication {
                project: PROJECT,
                expected: prior,
                request: RequestId::from_raw(71 + u128::from(prior.generation)),
                license: "fixture",
                manifest: &m,
            },
            &a,
            &record::AddFixture,
        )
        .unwrap()
}
fn check_record(store: &mut Store, generation: u64) {
    let head = store.snapshot().unwrap().head(PROJECT).unwrap();
    assert_eq!(head.generation, generation);
    let mut parent = None;
    for n in 0..generation {
        let id = RevisionId::from_raw(n + 1);
        let mut uses = record::Uses::default();
        let revision = store
            .load_record(PROJECT, id, &mut uses, &record::AddFixture)
            .unwrap();
        let (a, m) = candidate(n, parent);
        assert_eq!(revision.manifest, m);
        let expected = a.unpack(m.record, &mut uses, &record::AddFixture).unwrap();
        let root = &revision.regions[&m.record];
        assert_eq!(root.region, expected.region);
        assert_eq!(*root.uses, *expected.uses);
        assert_eq!(revision.regions.len(), 3);
        for region in revision.regions.values() {
            assert!(region.uses.validate(&region.region));
        }
        parent = Some(ObjectType::MANIFEST.id_of(&m.encode().unwrap()));
        let (body, old) = store.snapshot().unwrap().revision(PROJECT, id).unwrap();
        assert_eq!(Some(body.id()), parent);
        assert!(old.is_none());
    }
    assert_eq!(count(&store.db, "receipt"), generation as i64);
    assert_eq!(count(&store.db, "outbox"), generation as i64);
}

#[test]
fn record_reader_process() {
    require_local_store!();
    if let Ok(g) = std::env::var("MF_RECORD_TEST_GENERATION") {
        let dir = std::env::current_dir().unwrap();
        assert_eq!(
            dir.parent().unwrap(),
            fs::canonicalize(std::env::temp_dir()).unwrap()
        );
        assert!(
            dir.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("store-")
        );
        let mut store = Store::open(&dir, Grant::fixed(DOMAIN), config()).unwrap();
        check_record(&mut store, g.parse().unwrap());
    }
}

#[test]
fn record_across_writer_cuts() {
    require_local_store!();
    let mut points = sides(&["begin", "commit"]);
    points.extend(sides(
        &REVISION
            .iter()
            .copied()
            .filter(|n| *n != "execution_index")
            .collect::<Vec<_>>(),
    ));
    points.extend(
        [
            "before stage",
            "after stage",
            "partial stream",
            "after write",
            "after sync",
            "before rename",
            "after rename",
            "after directory sync",
            "after guard",
            "before reply",
        ]
        .map(String::from),
    );
    for point in &points {
        let root = Fixture::new();
        let mut store = seeded(&root);
        let first = submit(&mut store, Head::EMPTY, None);
        let parent = store
            .snapshot()
            .unwrap()
            .revision(PROJECT, first.revision.unwrap())
            .unwrap()
            .0
            .id();
        drop(store);
        kill_at(&root.0, "record", point);
        let after = matches!(point.as_str(), "after commit" | "before reply");
        let output = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "store::tests::crash::record_reader_process"])
            .current_dir(&root.0)
            .env("MF_RECORD_TEST_GENERATION", if after { "2" } else { "1" })
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{point}: {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let mut store = open(&root);
        // Reordered and repeated deliveries return their original heads.
        assert_eq!(submit(&mut store, first, Some(parent)).generation, 2);
        assert_eq!(submit(&mut store, Head::EMPTY, None), first);
        check_record(&mut store, 2);
    }
}

#[test]
fn record_scope_and_generation() {
    require_local_store!();
    let root = Fixture::new();
    let mut store = seeded(&root);
    let head = submit(&mut store, Head::EMPTY, None);
    let id = head.revision.unwrap();
    let other = ProjectId::from_raw(12);
    store.create_project(other).unwrap();
    assert!(
        store
            .load_record(other, id, &mut record::Uses::default(), &record::AddFixture)
            .is_err()
    );
    let parent = store
        .snapshot()
        .unwrap()
        .revision(PROJECT, id)
        .unwrap()
        .0
        .id();
    let (a, mut m) = candidate(1, Some(parent));
    let publish = |s: &mut Store, project, expected, m: &record::Manifest| {
        s.publish_record(
            record::Publication {
                project,
                expected,
                request: RequestId::from_raw(72),
                license: "fixture",
                manifest: m,
            },
            &a,
            &record::AddFixture,
        )
    };
    assert!(publish(&mut store, other, Head::EMPTY, &m).is_err());
    m.generation = 2;
    assert!(publish(&mut store, PROJECT, head, &m).is_err());
    m.generation = 1;
    let correct = m.root;
    m.root = SemDigest::from_bytes([0; 32]);
    assert!(publish(&mut store, PROJECT, head, &m).is_err());
    m.root = correct;
    m.source = Some(ObjectType::BLOB.id_of(b"absent"));
    assert!(publish(&mut store, PROJECT, head, &m).is_err());
    check_record(&mut store, 1);
    let old = candidate(0, None).1;
    fs::write(store.files.path(old.record), b"damaged").unwrap();
    assert!(
        store
            .load_record(
                PROJECT,
                id,
                &mut record::Uses::default(),
                &record::AddFixture
            )
            .is_err()
    );
}

#[test]
fn first_parent_is_verified_on_reopen() {
    require_local_store!();
    let root = Fixture::new();
    let mut store = seeded(&root);
    let other = ProjectId::from_raw(12);
    store.create_project(other).unwrap();
    let mut prior = Head::EMPTY;
    let mut revisions = Vec::new();
    let mut manifests = Vec::new();
    let mut ids = Vec::new();
    for generation in 0..3 {
        let (mut a, mut m) = candidate(generation, ids.last().copied());
        if generation == 1 {
            let names = a.put(ObjectType::BLOB, b"parent names".to_vec()).unwrap();
            m.attachments.insert(0, (0, names));
        }
        if generation == 2 {
            // First parent has the names. The other parent and the child do not.
            m.parents.push(ids[0]);
        }
        prior = store
            .publish_record(
                record::Publication {
                    project: PROJECT,
                    expected: prior,
                    request: RequestId::from_raw(71 + u128::from(generation)),
                    license: "fixture",
                    manifest: &m,
                },
                &a,
                &record::AddFixture,
            )
            .unwrap();
        revisions.push(prior.revision.unwrap());
        ids.push(ObjectType::MANIFEST.id_of(&m.encode().unwrap()));
        manifests.push(m);
    }
    drop(store);
    let store = open(&root);
    let read = |project, revision| {
        store.load_first_parent(
            project,
            revision,
            &mut record::Uses::default(),
            &record::AddFixture,
        )
    };
    assert!(read(PROJECT, revisions[0]).unwrap().is_none());
    assert!(read(other, revisions[2]).is_err());
    for i in [2, 1] {
        let parent = read(PROJECT, revisions[i]).unwrap().unwrap();
        assert_eq!(parent.manifest, manifests[i - 1]);
        assert_eq!(
            parent.regions[&parent.manifest.record].root,
            parent.manifest.root
        );
    }
    let names = store.files.path(manifests[1].attachments[0].1);
    let backup = root.0.join("saved-names");
    fs::rename(&names, &backup).unwrap();
    assert!(read(PROJECT, revisions[2]).is_err());
    fs::rename(&backup, &names).unwrap();
    assert!(read(PROJECT, revisions[2]).unwrap().is_some());
    fs::remove_file(store.files.path(ids[1])).unwrap();
    assert!(read(PROJECT, revisions[2]).is_err());
}

fn publish_candidate(
    store: &mut Store,
    prior: Head,
    request: u128,
    license: &str,
    candidate: &(record::Archive, record::Manifest),
) -> Result<Head> {
    store.publish_record(
        record::Publication {
            project: PROJECT,
            expected: prior,
            request: RequestId::from_raw(request),
            license,
            manifest: &candidate.1,
        },
        &candidate.0,
        &record::AddFixture,
    )
}
fn recorded_parent(m: &record::Manifest) -> ObjectId {
    ObjectType::MANIFEST.id_of(&m.encode().unwrap())
}
fn assert_unchanged(store: &mut Store, head: Head, usage: u64) {
    assert_eq!(store.snapshot().unwrap().head(PROJECT).unwrap(), head);
    assert_eq!(store.files.measure().unwrap(), usage);
    assert_eq!(count(&store.db, "receipt"), head.generation as i64);
}
#[test]
fn record_merge_keeps_and_checks_both_edges() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let first = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    let b = candidate(1, Some(recorded_parent(&a.1)));
    let second = publish_candidate(&mut s, first, 72, "fixture", &b).unwrap();
    let mut c = candidate(2, Some(recorded_parent(&b.1)));
    c.1.parents.push(recorded_parent(&a.1));
    let third = publish_candidate(&mut s, second, 73, "fixture", &c).unwrap();
    drop(s);
    let mut s = open(&root);
    let ids = [first, second, third].map(|h| h.revision.unwrap());
    assert_eq!(
        s.snapshot()
            .unwrap()
            .children(PROJECT, ids[0], None, 10)
            .unwrap(),
        ids[1..]
    );
    assert_eq!(
        s.snapshot()
            .unwrap()
            .children(PROJECT, ids[1], None, 10)
            .unwrap(),
        ids[2..]
    );
    let load = || {
        s.load_record(
            PROJECT,
            ids[2],
            &mut record::Uses::default(),
            &record::AddFixture,
        )
    };
    assert_eq!(load().unwrap().manifest, c.1);
    s.db.execute(
        "DELETE FROM edge WHERE parent=? AND child=?",
        [ids[0].raw() as i64, ids[2].raw() as i64],
    )
    .unwrap();
    assert!(load().is_err());
}

#[test]
fn record_damaged_parent_source_blocks_publication() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    fs::remove_file(s.files.path(a.1.source.unwrap())).unwrap();
    let before = s.files.measure().unwrap();
    let b = candidate(1, Some(recorded_parent(&a.1)));
    publication::reset_events();
    assert!(publish_candidate(&mut s, head, 72, "fixture", &b).is_err());
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, head, before);
}

#[test]
fn record_missing_registered_object_is_not_restored() {
    require_local_store!();
    for manifest in [false, true] {
        let root = Fixture::new();
        let mut s = seeded(&root);
        let a = candidate(0, None);
        let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
        let path = s.files.path(if manifest {
            recorded_parent(&a.1)
        } else {
            a.1.lock
        });
        fs::remove_file(&path).unwrap();
        let before = s.files.measure().unwrap();
        assert!(publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).is_err());
        assert!(!path.exists());
        assert_unchanged(&mut s, head, before);
    }
}

fn restrict_room(s: &mut Store, available: u64) {
    let read = |q| s.db.query_row(q, [], |r| r.get::<_, i64>(0)).unwrap() as u64;
    let used =
        (read("PRAGMA page_count") - read("PRAGMA freelist_count")) * read("PRAGMA page_size");
    let reserve = Config::LEAST_CLOSING_SPACE;
    s.config.room = Room::new(Bytes::new(used + available + reserve), Bytes::new(reserve)).unwrap();
}

#[test]
fn record_license_reserved_before_staging() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let before = s.files.measure().unwrap();
    let mut growth = Growth::new(&s.db).unwrap();
    growth.objects(a.0.objects().count() as u64 + 1).unwrap();
    let available = growth.bytes();
    restrict_room(&mut s, available);
    publication::reset_events();
    let e = publish_candidate(&mut s, Head::EMPTY, 71, &"x".repeat(65536), &a).unwrap_err();
    assert_eq!(e.code.get(), 6017);
    assert_unchanged(&mut s, Head::EMPTY, before);
    publication::assert_sync_count(Path::new("before stage"), 0);
}

#[test]
fn record_stale_head_never_stages() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let mut a = candidate(0, None);
    let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    let before = s.files.measure().unwrap();
    a.1.source = Some(a.0.put(ObjectType::BLOB, vec![9; 65537]).unwrap());
    publication::reset_events();
    assert!(publish_candidate(&mut s, Head::EMPTY, 72, "fixture", &a).is_err());
    assert_unchanged(&mut s, head, before);
    publication::assert_sync_count(Path::new("before stage"), 0);
}

#[test]
fn record_rollback_removes_only_new_objects() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    let b = candidate(1, Some(recorded_parent(&a.1)));
    let before = s.files.measure().unwrap();
    s.db.execute_batch("PRAGMA query_only=ON").unwrap();
    assert!(publish_candidate(&mut s, head, 72, "fixture", &b).is_err());
    s.db.execute_batch("PRAGMA query_only=OFF").unwrap();
    assert_unchanged(&mut s, head, before);
    check_record(&mut s, 1);
}

#[test]
fn record_replay_needs_no_new_room() {
    require_local_store!();
    let root = Fixture::new();
    let a = candidate(0, None);
    let head = publish_candidate(&mut seeded(&root), Head::EMPTY, 71, "fixture", &a).unwrap();
    let mut s = open(&root);
    let before = s.files.measure().unwrap();
    // Reusing the request is the sole conflict. The next revision has
    // the current head and would fit with a fresh request.
    let b = candidate(1, Some(recorded_parent(&a.1)));
    assert_eq!(
        publish_candidate(&mut s, head, 71, "fixture", &b)
            .unwrap_err()
            .code
            .get(),
        6022
    );
    assert_unchanged(&mut s, head, before);
    restrict_room(&mut s, 4096);
    assert_eq!(
        publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap(),
        head
    );
    assert_unchanged(&mut s, head, before);
}

#[test]
fn record_growth_counts_every_index_for_the_whole_batch() {
    require_local_store!();
    let root = Fixture::new();
    let s = seeded(&root);
    for table in ["artifact", "event"] {
        let mut batch = Growth::new(&s.db).unwrap();
        let mut singles = Growth::new(&s.db).unwrap();
        for count in [0, 1, 73] {
            batch.long_rows(table, count, 65536).unwrap();
            for _ in 0..count {
                singles.long_rows(table, 1, 65536).unwrap();
            }
            assert_eq!(batch.bytes(), singles.bytes());
        }
    }
}

#[cfg(unix)]
#[test]
fn record_sync_failure_removes_earlier_uploads() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let before = s.files.measure().unwrap();
    publication::reset_events();
    publication::fail_nth_sync(Path::new("incoming"), 2);
    assert!(publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).is_err());
    publication::assert_sync_count(Path::new("injected sync fault"), 1);
    publication::assert_sync_count(Path::new("after rename"), 2);
    assert_unchanged(&mut s, Head::EMPTY, before);
}

#[test]
fn record_missing_pinned_lock_blocks_new_request() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let spec = ObjectSpec {
        kind: ObjectType::BLOB,
        length: Bytes::new(8),
        expected: a.1.lock,
    };
    let lock = s.put(spec, &b"registry"[..], spec.length).unwrap();
    let _pin = s.pin(lock).unwrap();
    let path = s.files.path(a.1.lock);
    fs::remove_file(&path).unwrap();
    let before = s.files.measure().unwrap();
    publication::reset_events();
    assert!(publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).is_err());
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert!(!path.exists());
    assert_unchanged(&mut s, Head::EMPTY, before);
}

#[test]
fn record_license_length_decides_admission() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let before = s.files.measure().unwrap();
    restrict_room(&mut s, 16 << 20);
    publication::reset_events();
    let err = publish_candidate(&mut s, Head::EMPTY, 71, &"x".repeat(65536), &a).unwrap_err();
    assert_eq!(err.code.get(), 6017);
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, Head::EMPTY, before);
    publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    check_record(&mut s, 1);
}

// The fixture contains only the manifest's closure. Count every missing
// upload in volume units, with space for its four directory updates.
fn record_reservation(s: &Store, a: &(record::Archive, record::Manifest)) -> u64 {
    let unit = mf_os::storage_unit(&s.files.objects).unwrap();
    let body = a.1.encode().unwrap();
    a.0.objects()
        .map(|(id, _, data)| (id, data.len()))
        .chain([(recorded_parent(&a.1), body.len())])
        .filter(|(id, _)| !s.files.path(*id).exists())
        .map(|(_, length)| (length as u64).next_multiple_of(unit) + 4 * unit)
        .sum()
}

#[test]
fn record_reserves_all_uploads_before_staging() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let before = s.files.measure().unwrap();
    let limit = before + record_reservation(&s, &a);
    s.db.execute("UPDATE domain SET quota_bytes=?", [limit as i64 - 1])
        .unwrap();
    publication::reset_events();
    let err = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap_err();
    assert_eq!(err.code.get(), 6008);
    assert!(err.message.contains("domain quota"));
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, Head::EMPTY, before);
    s.db.execute("UPDATE domain SET quota_bytes=?", [limit as i64])
        .unwrap();
    publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    assert!(s.files.measure().unwrap() <= limit);
}

#[test]
fn record_occupied_bucket_at_rollback() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap();
    let b = candidate(1, Some(recorded_parent(&a.1)));
    let source = s.files.path(b.1.source.unwrap());
    let bucket = source.parent().unwrap();
    // A 57th name can split an existing directory block. Populate the
    // directory with valid objects that must survive either refusal.
    for i in 0u64.. {
        let bytes = i.to_le_bytes();
        let id = ObjectType::BLOB.id_of(&bytes);
        let path = s.files.path(id);
        if path.parent() != Some(bucket) || path.exists() {
            continue;
        }
        let spec = ObjectSpec {
            kind: ObjectType::BLOB,
            length: Bytes::new(8),
            expected: id,
        };
        s.put(spec, &bytes[..], spec.length).unwrap();
        if fs::read_dir(bucket).unwrap().count() >= 56 {
            break;
        }
    }
    let names = || {
        fs::read_dir(bucket)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect::<BTreeSet<_>>()
    };
    let entries = names();
    assert_eq!(entries.len(), 56);
    let before = s.files.measure().unwrap();
    let reservation = record_reservation(&s, &b);
    s.db.execute(
        "UPDATE domain SET quota_bytes=?",
        [(before + reservation) as i64],
    )
    .unwrap();

    publication::reset_events();
    let err = publish_candidate(&mut s, head, 72, "other", &b).unwrap_err();
    assert_eq!(err.code.get(), 6028);
    assert_eq!(names(), entries);
    assert_unchanged(&mut s, head, before);
    publication::assert_sync_count(Path::new("before stage"), 0);

    publication::reset_events();
    s.db.execute_batch("PRAGMA query_only=ON").unwrap();
    let err = publish_candidate(&mut s, head, 72, "fixture", &b).unwrap_err();
    s.db.execute_batch("PRAGMA query_only=OFF").unwrap();
    assert_eq!(err.code.get(), 6011);
    publication::assert_aborted_at("object");
    assert_eq!(names(), entries);
    assert!(!source.exists());
    let charged = s.files.measure().unwrap();
    eprintln!("occupied bucket: {before} + {reservation} reserved, {charged} charged");
    assert!(charged <= before + reservation);
    assert_unchanged(&mut s, head, charged);
    assert_eq!(count(&s.db, "revision"), 1);
    drop(s);
    let mut reopened = open(&root);
    assert_unchanged(&mut reopened, head, charged);
    check_record(&mut reopened, 1);
}

#[test]
fn record_blank_license_does_not_stage() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let before = s.files.measure().unwrap();
    publication::reset_events();
    let err = publish_candidate(&mut s, Head::EMPTY, 71, " ", &a).unwrap_err();
    assert_eq!(err.code.get(), 6027);
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, Head::EMPTY, before);
}

#[test]
fn record_registered_identity_checked_before_staging() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    // A pin has already fixed the absence of a semantic root for this body.
    let bytes = a.1.encode().unwrap();
    let spec = ObjectSpec {
        kind: ObjectType::MANIFEST,
        length: Bytes::new(bytes.len() as u64),
        expected: recorded_parent(&a.1),
    };
    s.files.reserve(spec, s.quota().unwrap()).unwrap();
    let body = s
        .files
        .put_checked(spec, bytes.as_slice(), spec.length)
        .unwrap();
    let _pin = s.pin(body).unwrap();
    let before = s.files.measure().unwrap();
    publication::reset_events();
    let err = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap_err();
    assert_eq!(err.code.get(), 6025);
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, Head::EMPTY, before);
}

#[test]
fn record_registered_size_checked_before_staging() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let a = candidate(0, None);
    let spec = ObjectSpec {
        kind: ObjectType::BLOB,
        length: Bytes::new(8),
        expected: a.1.lock,
    };
    let lock = s.put(spec, &b"registry"[..], spec.length).unwrap();
    let _pin = s.pin(lock).unwrap();
    s.db.execute(
        "UPDATE object SET bytes=bytes+1 WHERE digest=?",
        [a.1.lock.as_bytes()],
    )
    .unwrap();
    let before = s.files.measure().unwrap();
    publication::reset_events();
    let err = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &a).unwrap_err();
    assert_eq!(err.code.get(), 6011);
    publication::assert_sync_count(Path::new("before stage"), 0);
    assert_unchanged(&mut s, Head::EMPTY, before);
}

#[test]
fn record_upload_reservation_stops_growth_with_spare_quota() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let mut b = candidate(0, None);
    let head = publish_candidate(&mut s, Head::EMPTY, 71, "fixture", &b).unwrap();
    // The child reuses all dependencies. Only its manifest needs an upload.
    b.1.parents.push(recorded_parent(&b.1));
    b.1.generation = 1;
    let path = s.files.path(recorded_parent(&b.1));
    let before = s.files.measure().unwrap();
    let unit = mf_os::storage_unit(&root.0).unwrap();
    let reservation = record_reservation(&s, &b);
    assert_eq!(reservation, 5 * unit);
    // Some volumes charge no blocks for directories. On those, include
    // the open upload directory in the simulated allocation too.
    let extra = if mf_os::allocated(&fs::metadata(&s.files.objects).unwrap()).unwrap() == 0 {
        5 * unit
    } else {
        4 * unit
    };
    assert!(before + reservation + extra < s.quota().unwrap());
    let err = publication::with_rename_growth(path.parent().unwrap(), extra, || {
        publish_candidate(&mut s, head, 72, "fixture", &b)
    })
    .unwrap_err();
    assert!(!path.exists());
    assert_unchanged(&mut s, head, before);
    check_record(&mut s, 1);
    assert_eq!(err.code.get(), 6053);
    assert_eq!(
        err.message,
        "The upload exceeded its storage reservation. The published store is unchanged. Reserve more space for the upload."
    );
}

#[test]
fn record_reservation_checks_each_remaining_upload() {
    require_local_store!();
    let root = Fixture::new();
    let mut s = seeded(&root);
    let before = s.files.measure().unwrap();
    let unit = mf_os::storage_unit(&root.0).unwrap();
    // Earlier parts left one byte less than the last upload needs.
    let ceiling = before + 5 * unit - 1;
    assert!(ceiling < s.quota().unwrap());
    let err = s.files.reserve_part(blob(), ceiling).unwrap_err();
    assert_eq!(err.code.get(), 6053);
    assert_unchanged(&mut s, Head::EMPTY, before);
    s.files.reserve_part(blob(), ceiling + 1).unwrap();
}

// Run by the cross-crate reader test. Store::open and the publication
// switch remain private to this crate. Each request starts a fresh process.
#[test]
fn side_table_fixture() {
    let Ok(action) = std::env::var("MF_SIDE_FIXTURE") else {
        return;
    };
    let dir = std::env::current_dir().unwrap();
    assert_eq!(
        dir.parent().unwrap(),
        fs::canonicalize(std::env::temp_dir()).unwrap()
    );
    assert!(
        dir.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("mf-side-")
    );
    if action.starts_with("worked-") {
        // Reserving all 70 objects plus the manifest exceeds the small
        // store fixture's 1 MiB quota even with 4 KiB volume units.
        let cfg = Config::new(
            Some(2.0),
            Bytes::new(64),
            Bytes::new(16 << 20),
            Bytes::new(1 << 30),
            Bytes::new(1 << 20),
        )
        .unwrap();
        let mut store = Store::open(&dir, Grant::fixed(DOMAIN), cfg).unwrap();
        return worked_record(&mut store, &action);
    }
    let mut store = Store::open(&dir, Grant::fixed(DOMAIN), config()).unwrap();
    let mut manifests = vec![];
    let mut ids = vec![];
    let mut head = Head::EMPTY;
    if action == "write" {
        store.create_project(PROJECT).unwrap();
    }
    for generation in 0..3 {
        let (mut archive, mut m) = candidate(generation, ids.last().copied());
        if generation == 1 {
            let label = archive
                .put(ObjectType::BLOB, b"parent names".to_vec())
                .unwrap();
            m.attachments.insert(0, (0, label));
        }
        if generation == 2 {
            m.parents.push(ids[0]);
        }
        if action == "write" {
            head = store
                .publish_record(
                    record::Publication {
                        project: PROJECT,
                        expected: head,
                        request: RequestId::from_raw(71 + u128::from(generation)),
                        license: "fixture",
                        manifest: &m,
                    },
                    &archive,
                    &record::AddFixture,
                )
                .unwrap();
            assert_eq!(head.generation, generation + 1);
        }
        ids.push(recorded_parent(&m));
        manifests.push(m);
    }
    let latest = store.snapshot().unwrap().head(PROJECT).unwrap();
    assert_eq!(latest.generation, 3);
    let mut uses = record::Uses::default();
    let id = latest.revision.unwrap();
    let (index, rev) = match action.as_str() {
        "write" => return,
        "child" => (
            2,
            store
                .load_record(PROJECT, id, &mut uses, &record::AddFixture)
                .unwrap(),
        ),
        "first" => (
            1,
            store
                .load_first_parent(PROJECT, id, &mut uses, &record::AddFixture)
                .unwrap()
                .unwrap(),
        ),
        _ => panic!("unknown side table request"),
    };
    assert_eq!(rev.manifest, manifests[index]);
    let (a, m) = candidate(index as u64, Some(ids[index - 1]));
    let rebuilt = a
        .unpack(m.record, &mut record::Uses::default(), &record::AddFixture)
        .unwrap();
    let root = &rev.regions[&m.record];
    assert_eq!(root.root, m.root);
    assert_eq!(root.region, rebuilt.region);
    assert_eq!(*root.uses, *rebuilt.uses);
    assert_eq!(rev.regions.len(), 3);
    let mut summaries = fs::File::create_new(dir.join("summaries")).unwrap();
    for r in rev.regions.values() {
        assert!(r.uses.validate(&r.region));
        std::io::Write::write_all(&mut summaries, r.root.as_bytes()).unwrap();
        std::io::Write::write_all(
            &mut summaries,
            &[r.summary.can_stop as u8, r.summary.nondeterministic as u8],
        )
        .unwrap();
    }
    // Export the exact checked manifest to the caller, without user paths.
    let mut out = fs::File::create_new(dir.join("checked")).unwrap();
    std::io::Write::write_all(&mut out, &rev.manifest.encode().unwrap()).unwrap();
}

// Only the test binary can publish the private writer fixture. Read back
// every region and its actual input and exit links in a separate process.
fn worked_record(store: &mut Store, action: &str) {
    use record::Link;
    use std::io::Write;
    if action == "worked-write" {
        let mut archive = record::Archive::new();
        let mut manifest = None;
        for line in std::io::stdin().lines() {
            let line = line.unwrap();
            let [name, expected, data] = &*line.split_ascii_whitespace().collect::<Vec<_>>() else {
                panic!("supply type, ID and bytes");
            };
            let ty = ObjectType::ALL
                .into_iter()
                .find(|k| k.name() == *name)
                .unwrap();
            let data = (0..data.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap())
                .collect::<Vec<_>>();
            assert_eq!(ty.id_of(&data).to_hex(), *expected);
            if ty == ObjectType::MANIFEST {
                assert!(
                    manifest
                        .replace(record::Manifest::parse(&data).unwrap())
                        .is_none()
                );
            } else {
                archive.put(ty, data).unwrap();
            }
        }
        store.create_project(PROJECT).unwrap();
        let publication = record::Publication {
            project: PROJECT,
            expected: Head::EMPTY,
            request: RequestId::from_raw(1),
            license: "fixture",
            manifest: &manifest.unwrap(),
        };
        let head = store
            .publish_record(publication, &archive, &record::AddFixture)
            .unwrap();
        assert_eq!(head.generation, 1);
        return;
    }
    assert_eq!(action, "worked-read");
    let id = store
        .snapshot()
        .unwrap()
        .head(PROJECT)
        .unwrap()
        .revision
        .unwrap();
    let rev = store
        .load_record(
            PROJECT,
            id,
            &mut record::Uses::default(),
            &record::AddFixture,
        )
        .unwrap();
    let mut out = fs::File::create_new("checked").unwrap();
    let links = |list: &[Link]| {
        list.iter()
            .map(|l| match l {
                Link::Parameter(i) => format!("p{i}"),
                Link::Result(i, j) => format!("r{i}.{j}"),
            })
            .collect::<Vec<_>>()
            .join(",")
    };
    writeln!(out, "manifest {}", recorded_parent(&rev.manifest).to_hex()).unwrap();
    for (key, loaded) in rev.regions {
        let r = loaded.region;
        assert!(loaded.uses.validate(&r));
        writeln!(
            out,
            "region {} {} {} {} {} {}",
            key.to_hex(),
            loaded.root.to_hex(),
            r.parameters.len(),
            loaded.summary.can_stop as u8,
            loaded.summary.nondeterministic as u8,
            links(&r.exits)
        )
        .unwrap();
        for (i, row) in r.rows.iter().enumerate() {
            let kids = row
                .children
                .iter()
                .map(|k| k.to_hex())
                .collect::<Vec<_>>()
                .join(",");
            writeln!(
                out,
                "row {i} {} {} {} {}",
                row.meaning.to_hex(),
                row.results.len(),
                links(&row.inputs),
                kids
            )
            .unwrap();
        }
    }
}
