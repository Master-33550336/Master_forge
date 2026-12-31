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
fn two_faults_in_walk_order() {
    let (mut a, r) = chain(16, 0);
    let root = a.pack(&r, Summary::default()).unwrap();
    let row = a.objects().find(|v| v.1 == ObjectType::AIR_ROWS).unwrap().0;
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
