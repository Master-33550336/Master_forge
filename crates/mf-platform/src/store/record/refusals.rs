use super::*;
use tests::{EXAMPLES, chain, unhex};

fn id(s: &str) -> ObjectId {
    ObjectId::from_bytes(unhex(s).try_into().unwrap())
}
fn altered(
    mut a: Archive,
    mut root: ObjectId,
    target: ObjectId,
    bytes: Data,
) -> (Archive, ObjectId) {
    // Rebuild the parents too, so that a corrupt body is tested at its own
    // field and is not rejected earlier for a stale enclosing digest.
    let mut changed = vec![(target, bytes)];
    while let Some((old, data)) = changed.pop() {
        let new = a.put(a.objects[&old].0, data).unwrap();
        assert_ne!(new, old);
        if old == root {
            root = new;
            break;
        }
        for (&key, (_, value)) in &a.objects {
            if let Some(at) = value.windows(32).position(|w| w == old.as_bytes()) {
                let mut b = value.clone();
                b[at..at + 32].copy_from_slice(new.as_bytes());
                changed.push((key, b));
            }
        }
    }
    (a, root)
}
fn read(a: &Archive, root: ObjectId) -> Error {
    a.unpack(root, &mut Uses::default(), &AddFixture)
        .unwrap_err()
}

#[test]
fn replaced_objects() {
    let mut tested = 0;
    for case in EXAMPLES.split("refused record: ").skip(1) {
        let mut lines = case.lines();
        if case.starts_with("a dependency that is the body")
            || case.starts_with("a list with one entry above")
        {
            continue;
        }
        let line = lines.next().unwrap();
        let Some(from) = lines.next().unwrap().strip_prefix("  from record ") else {
            continue;
        };
        let Some((base, place)) = from.split_once(" object ") else {
            continue;
        };
        let mut pair = lines.skip(2);
        let Some(bytes) = pair.next().and_then(|l| l.strip_prefix("  bytes ")) else {
            continue;
        };
        let mut fixture = None;
        for (size, shares) in [(16, 0), (300, 8)] {
            let (mut a, r) = chain(size, shares);
            let root = a.pack(&r, Summary::default()).unwrap();
            if root.to_hex() == base {
                fixture = Some((a, root));
                break;
            }
        }
        let Some((a, root)) = fixture else { continue };
        let (title, e) = line.split_once(" answer ").unwrap();
        let (a, root) = altered(a, root, id(place.split_once(' ').unwrap().1), unhex(bytes));
        assert_eq!(
            root.to_hex(),
            title.split_whitespace().last().unwrap(),
            "{line}"
        );
        assert_eq!(read(&a, root).to_string(), e, "{line}");
        tested += 1;
    }
    assert!(tested >= 16);
}

#[test]
fn empty_tree_consumes_one_byte_even_with_the_high_bit_set() {
    let (mut a, r) = chain(16, 0);
    let root = a.pack(&r, Summary::default()).unwrap();
    let mut bytes = a.objects[&root].1.clone();
    // The summary ID immediately follows the empty gap tree.
    let at = bytes.len() - 33;
    assert_eq!(bytes[at], 0);
    for marker in [1, 127, 128, 255] {
        bytes[at] = marker;
        let bad = a.put(ObjectType::AIR_REGION, bytes.clone()).unwrap();
        assert_eq!(read(&a, bad), TREE, "marker {marker}");
    }
}

#[test]
fn two_faults_in_walk_order() {
    let (mut a, r) = chain(16, 0);
    let root = a.pack(&r, Summary::default()).unwrap();
    let row = a.objects().find(|v| v.1 == ObjectType::AIR_ROWS).unwrap().0;
    let removed = a.objects.remove(&row).unwrap();
    assert_eq!(read(&a, root), Error::Missing);
    a.objects.insert(row, removed);
    a.objects.get_mut(&row).unwrap().1.push(1);
    assert_eq!(read(&a, root), Error::Object);
    a.objects.remove(&profile());
    assert_eq!(read(&a, root), Error::Missing);
    let mut wrong = a.objects[&root].1.clone();
    wrong[6] = 4;
    wrong.push(1);
    let root = a.put(ObjectType::AIR_REGION, wrong).unwrap();
    assert_eq!(read(&a, root), Error::Header);
    let root = a.put(ObjectType::BLOB, vec![]).unwrap();
    assert_eq!(read(&a, root), Error::Kind);
}
#[test]
fn summary_is_rebuilt() {
    let (mut a, r) = chain(16, 0);
    let id = a
        .pack(
            &r,
            Summary {
                can_stop: true,
                nondeterministic: false,
            },
        )
        .unwrap();
    assert_eq!(read(&a, id), Error::Canonical("summary"));
}
#[test]
fn layout_bad_digits() {
    let mut count = 0;
    for (line, next) in EXAMPLES.lines().zip(EXAMPLES.lines().skip(1)) {
        if !line.starts_with("layout ") {
            continue;
        }
        let data = unhex(line.split_once("stored ").unwrap().1);
        let mut record = unhex(next.trim().strip_prefix("bytes ").unwrap());
        let off = record.len() - 64;
        let mut failures = BTreeSet::new();
        for byte in 0..=255 {
            let mut b = data.clone();
            *b.last_mut().unwrap() = byte;
            record[off..off + 32].copy_from_slice(blake3::hash(&b).as_bytes());
            if let Err(Error::Layout(reason)) = check_layout(&record, &b) {
                failures.insert(reason);
            }
        }
        if failures.contains("word") {
            count += 1;
        }
        if failures.contains("filling") {
            count += 1;
        }
    }
    assert!(count >= 2);
}

#[test]
fn equal_digest_distinct_records() {
    let (mut a, mut r) = chain(2, 0);
    let port = r.rows[0].results[0].clone();
    let mut ty = 2u32.to_le_bytes().to_vec();
    ty.extend(tuple(&[&[0; 12]]));
    let token = tuple(&[&ty, &[0; 12], &[0; 12]]);
    let [scope, states, starts, resets, _, _] = fixed(&r.boundary).unwrap();
    let interface = tuple(&[&tuple(&[&[0; 12], &[0; 12]]), &[0; 8]]);
    r.boundary = tuple(&[
        scope,
        states,
        starts,
        resets,
        &interface,
        &tuple(&[&port, &token]),
    ]);
    r.parameters = vec![port.clone(), port, token];
    r.rows[0].inputs[1] = Link::Parameter(1);
    r.rows[1].inputs[1] = Link::Result(0, 0);
    r.exits.push(Link::Parameter(2));
    let again = a.pack(&r, Summary::default()).unwrap();
    r.rows.insert(1, r.rows[0].clone());
    r.rows[2].inputs[1] = Link::Result(1, 0);
    r.exits[0] = Link::Result(2, 0);
    let twice = a.pack(&r, Summary::default()).unwrap();
    let mut uses = Uses::default();
    let x = a.unpack(again, &mut uses, &AddFixture).unwrap();
    let y = a.unpack(twice, &mut uses, &AddFixture).unwrap();
    assert_ne!(again, twice);
    assert_eq!(x.root, y.root);
    assert_ne!(
        x.uses[&Link::Result(0, 0)].consumers,
        y.uses[&Link::Result(0, 0)].consumers
    );
    assert!(Arc::ptr_eq(
        &x.uses[&Link::Parameter(2)],
        &y.uses[&Link::Parameter(2)]
    ));
    for (name, record) in [("again", again), ("twice", twice)] {
        let line = EXAMPLES
            .lines()
            .find(|l| l.starts_with(&format!("child {name} ")))
            .unwrap();
        assert!(line.ends_with(&format!(
            "root {} record {}",
            x.root.to_hex(),
            record.to_hex()
        )));
    }
    r.exits[1] = Link::Parameter(0);
    assert_eq!(a.pack(&r, Summary::default()), Err(STRICT));
}

#[test]
fn range_after_word_and_filling() {
    let mut data = vec![0x9c, 0x00];
    let mut record = tests::frozen_error("layout three values");
    let end = record.len() - 64;
    let high = record[..end]
        .windows(4)
        .position(|v| v == [0, 1, 2, 1])
        .unwrap()
        + 2;
    record[high] = 1;
    // The first word already has an out-of-range digit.
    for (last, expected) in [(243, "word"), (3, "filling"), (0, "range")] {
        data[1] = last;
        record[end..end + 32].copy_from_slice(blake3::hash(&data).as_bytes());
        assert_eq!(check_layout(&record, &data), Err(Error::Layout(expected)));
    }
}

#[test]
fn bounded_expansion() {
    let (mut a, r) = chain(300, 8);
    let id = a.pack(&r, Summary::default()).unwrap();
    assert_eq!(a.measure(id, 0), Err(Error::Limit));
    assert!(a.measure(id, MAX_OBJECT).is_ok());
}

#[test]
fn strict_before_port_link() {
    let mut a = Archive::new();
    for line in include_str!("../../../../../schemas/air-se3/vectors/objects.jsonl").lines() {
        let mut fields = line.split('"');
        let bytes = fields.nth(3).unwrap();
        let key = fields.nth(3).unwrap();
        let kind = fields.nth(3).unwrap();
        let ty = ObjectType::ALL
            .into_iter()
            .find(|t| t.name() == kind)
            .unwrap();
        assert_eq!(a.put(ty, unhex(bytes)).unwrap(), id(key));
    }

    // The two single faults and their pair from the storage refusal vectors.
    // Key 11, port 1 names the last strict result even with an i32 label.
    let strict = id("282efe8dc430553ef44af941d84359d412538ba0347e722eb38fd6c2e0e0e09f");
    let port = id("8c85320400de37b133a892cf7ddcd98eeca03883382ac6b2904369e7b169de8e");
    let both = id("9ec0f3268effc90603af400d710c61c6b851dbf1bb88b6034aa958d35151b64e");
    assert_eq!(read(&a, strict), STRICT);
    assert_eq!(read(&a, port), LINK);
    assert_eq!(read(&a, both), STRICT);
}

fn revision_pair(
    pool: &Archive,
    parent: ObjectId,
    child: ObjectId,
    record: ObjectId,
    root: ObjectId,
) {
    let load = |id| {
        let (ty, data) = &pool.objects[&id];
        assert_eq!(*ty, ObjectType::MANIFEST);
        let m = Manifest::parse(data).unwrap();
        assert_eq!(m.encode().unwrap(), *data);
        assert_eq!(m.record, record);
        assert_eq!(m.root.as_bytes(), root.as_bytes());
        m
    };
    let blob_id = |data: &[u8]| {
        let key = ObjectType::BLOB.id_of(data);
        let (ty, bytes) = &pool.objects[&key];
        assert_eq!(*ty, ObjectType::BLOB);
        assert_eq!(bytes, data);
        key
    };
    let first = load(parent);
    first.check_generation(|_| unreachable!()).unwrap();
    let next = load(child);
    assert_eq!(next.parents, [parent]);
    next.check_generation(|p| Ok(load(p).generation)).unwrap();
    assert_eq!(first.source, None);
    assert_eq!(next.source, Some(blob_id(b"fixture")));
    for (m, name) in [(first, b"x"), (next, b"y")] {
        assert_eq!(m.lock, blob_id(b"fixture registry"));
        assert_eq!(
            m.attachments,
            [(0, blob_id(name)), (1, blob_id(b"fixture provenance"))]
        );
    }
}

// Run with the object corpus on stdin. Only a unit test can supply
// different bytes under an existing ID without changing Archive::put.
#[test]
fn stored_corpus() {
    if std::env::var_os("MF_STORED_CORPUS").is_none() {
        return;
    }
    fn replay(a: &Archive, key: ObjectId, asked: &str) -> Result<()> {
        let mut uses = Uses::default();
        let load = |id| {
            let (ty, bytes) = a.objects.get(&id).ok_or(Error::Missing)?;
            assert_eq!(*ty, ObjectType::MANIFEST);
            Manifest::parse(bytes)
        };
        if asked == "-" {
            let m = load(key)?;
            m.check_generation(|parent| Ok(load(parent)?.generation))?;
            return m.check_root(a.unpack(m.record, &mut uses, &AddFixture)?.root);
        }
        let loaded = a.unpack(key, &mut uses, &AddFixture)?;
        assert!(loaded.uses.validate(&loaded.region));
        if loaded.root.as_bytes() != id(asked).as_bytes() {
            return Err(Error::Root);
        }
        // Repacking must recover the same head, including ordered sites.
        assert_eq!(a.clone().pack(&loaded.region, loaded.summary)?, key);
        Ok(())
    }
    let mut pool = Archive::new();
    let mut additional = 0;
    let mut checks = 0;
    let mut failures = 0;
    for line in std::io::stdin().lines() {
        let line = line.unwrap();
        let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
        match fields.as_slice() {
            ["bound", field, limit, count, data, within] => {
                // A count at the isolated bound need not be a valid page.
                let n = count.parse().unwrap();
                let b = if matches!(*field, "air-region.expanded_parameters" | "air-gaps.gaps") {
                    // The sum across leaves and the gap count have no
                    // prefix on the wire. Check the numeric bound alone.
                    assert_eq!(*data, "None");
                    let mut isolated = Vec::new();
                    number(&mut isolated, n);
                    isolated
                } else {
                    unhex(data)
                };
                let mut cursor = Cursor(&b);
                assert_eq!(cursor.n().unwrap(), n);
                assert!(cursor.0.is_empty());
                let actual = Cursor(&b).count(limit.parse().unwrap());
                let expected = if *within == "1" {
                    Ok(n as usize)
                } else {
                    Err(Error::Limit)
                };
                assert_eq!(actual, expected, "{field}");
                additional += 1;
            }
            ["size", name, count, byte, within] => {
                let ty = ObjectType::ALL
                    .into_iter()
                    .find(|t| t.name() == *name)
                    .unwrap();
                let b = vec![u8::from_str_radix(byte, 16).unwrap(); count.parse().unwrap()];
                let actual = Archive::new().put(ty, b).map(|_| ());
                let expected = if *within == "1" {
                    Ok(())
                } else {
                    Err(Error::Limit)
                };
                assert_eq!(actual, expected, "{name} {count}");
                additional += 1;
            }
            ["revision", parent, child, record, root] => {
                revision_pair(&pool, id(parent), id(child), id(record), id(root));
                additional += 1;
            }
            ["number", answer, data] => {
                let b = unhex(data);
                let mut cursor = Cursor(&b);
                match cursor.n() {
                    Ok(n) => {
                        assert!(cursor.0.is_empty());
                        assert_eq!(n.to_string(), *answer);
                        let mut encoded = vec![];
                        number(&mut encoded, n);
                        assert_eq!(encoded, b);
                    }
                    Err(e) => assert_eq!(e.to_string().replace(": ", "/"), *answer),
                }
                additional += 1;
            }
            ["change", ty, field, original, changed] => {
                let kind = ObjectType::ALL
                    .into_iter()
                    .find(|t| t.name() == *ty)
                    .unwrap();
                assert_ne!(
                    kind.id_of(&unhex(original)),
                    kind.id_of(&unhex(changed)),
                    "{ty} {field}"
                );
                additional += 1;
            }
            ["cuts", kind, data, ends @ ..] => {
                assert!(matches!(*kind, "list" | "rows" | "gaps"));
                let ends = ends
                    .iter()
                    .map(|s| s.parse::<usize>().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(cuts(&unhex(data), *kind == "list"), ends);
                additional += 1;
            }
            ["layout", name, answer, record, stored] => {
                let actual = check_layout(&unhex(record), &unhex(stored)).map_or_else(
                    |e| e.to_string().replace(": ", "/"),
                    |()| "accept".to_owned(),
                );
                assert_eq!(actual, *answer, "{name}");
                additional += 1;
            }
            ["aux", name, answer, data] => {
                // Replace the summary, the final ID of the region, so the
                // reader visits the reserved kind under its correct ID.
                let (mut a, r) = chain(16, 0);
                let root = a.pack(&r, Summary::default()).unwrap();
                a.unpack(root, &mut Uses::default(), &AddFixture).unwrap();
                let head = &a.objects[&root].1;
                let summary = ObjectId::from_bytes(head[head.len() - 32..].try_into().unwrap());
                let (a, root) = altered(a, root, summary, unhex(data));
                assert_eq!(
                    read(&a, root).to_string().replace(": ", "/"),
                    *answer,
                    "{name}"
                );
                additional += 1;
            }
            ["object", key, name, data] => {
                let ty = ObjectType::ALL
                    .into_iter()
                    .find(|t| t.name() == *name)
                    .unwrap();
                assert_eq!(pool.put(ty, unhex(data)).unwrap(), id(key));
            }
            ["check", name, expected, key, root, objects @ ..] => {
                // Archive::new supplies the profile, even to a missing-object test.
                let mut archive = Archive {
                    objects: BTreeMap::new(),
                };
                for s in objects {
                    if let Some((k, b)) = s.split_once('=') {
                        let old = &mut archive.objects.get_mut(&id(k)).unwrap().1;
                        assert_ne!(*old, unhex(b));
                        *old = unhex(b);
                    } else {
                        let k = id(s);
                        assert!(
                            archive
                                .objects
                                .insert(k, pool.objects[&k].clone())
                                .is_none()
                        );
                    }
                }
                let answer = replay(&archive, id(key), root).map_or_else(
                    |e| e.to_string().replace(": ", "/"),
                    |()| "accept".to_owned(),
                );
                println!("{name}\t{expected}\t{answer}");
                failures += usize::from(answer != *expected);
                checks += 1;
            }
            _ => panic!("expected an object or a storage check"),
        }
    }
    println!("{additional} field, layout, cut and auxiliary checks");
    assert!(checks > 0);
    assert_eq!(failures, 0, "{checks} storage checks");
}
