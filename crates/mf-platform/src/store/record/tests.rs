use super::*;

pub(super) const EXAMPLES: &str =
    include_str!("../../../../../schemas/air-storage/examples-v1.txt");

pub(super) fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn numbers_and_page_cuts() {
    for line in EXAMPLES.lines() {
        if let Some(value) = line.strip_prefix("number ") {
            let (num, bytes) = value.rsplit_once(" bytes ").unwrap();
            let value = num.parse().unwrap();
            let mut out = Vec::new();
            number(&mut out, value);
            assert_eq!(out, unhex(bytes));
            let mut r = Cursor(&out);
            assert_eq!(r.n(), Ok(value));
            assert_eq!(r.end(), Ok(()));
        } else if line.starts_with("refused number:") {
            let (b, answer) = line
                .rsplit_once(" bytes ")
                .unwrap()
                .1
                .split_once(" answer ")
                .unwrap();
            assert_eq!(Cursor(&unhex(b)).n().unwrap_err().to_string(), answer);
        } else if line.starts_with("cut ") {
            let (n, tail) = line
                .split_once(", count ")
                .unwrap()
                .1
                .split_once(", bytes ")
                .unwrap();
            let (bytes, expected) = tail.split_once(" answer ").unwrap();
            let mut data = vec![1; n.parse().unwrap()];
            if bytes != "all 01" {
                for pair in bytes.split(", ") {
                    let (i, b) = pair.split_once('=').unwrap();
                    data[i.parse::<usize>().unwrap() - 1] = u8::from_str_radix(b, 16).unwrap();
                }
            }
            let actual = cuts(&data, line.starts_with("cut list"));
            assert_eq!(
                actual,
                expected
                    .split_whitespace()
                    .map(|i| i.parse::<usize>().unwrap())
                    .collect::<Vec<_>>(),
                "{line}"
            );
        }
    }
}

#[test]
fn packed_vectors() {
    let mut vectors = 0;
    let mut lines = EXAMPLES.lines();
    while let Some(line) = lines.next() {
        if !line.starts_with("layout ") {
            continue;
        }
        let data = unhex(line.split_once("stored ").unwrap().1);
        let bytes = unhex(lines.next().unwrap().trim().strip_prefix("bytes ").unwrap());
        assert_eq!(check_layout(&bytes, &data), Ok(()));
        assert_eq!(
            check_layout(&bytes[1..], &data),
            Err(Error::Layout("record"))
        );
        assert_eq!(check_layout(&bytes, &data[1..]), Err(Error::Layout("size")));
        let mut bad = data.clone();
        bad[0] ^= 1;
        assert_eq!(check_layout(&bytes, &bad), Err(Error::Layout("digest")));
        let mut bad = bytes.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(check_layout(&bad, &data), Err(Error::Layout("digest")));
        vectors += 1;
    }
    assert_eq!(vectors, 3);
}

#[test]
fn frozen_profile_matches_stored_ids() {
    let all = EXAMPLES.lines().collect::<Vec<_>>();
    let storage_profile = all
        .windows(3)
        .find(|w| w[1] == "  is the storage profile")
        .unwrap();
    assert_eq!(
        storage_profile[0],
        format!("object blob {}", profile().to_hex())
    );
    assert_eq!(
        PROFILE.1,
        unhex(storage_profile[2].trim().strip_prefix("bytes ").unwrap())
    );
    let mut count = 0;
    for pair in all.windows(3) {
        if let Some(line) = pair[0].strip_prefix("object ") {
            let (kind, want) = line.split_once(' ').unwrap();
            let k = ObjectType::ALL
                .into_iter()
                .find(|k| k.name() == kind)
                .unwrap();
            let bytes = unhex(pair[2].trim().strip_prefix("bytes ").unwrap());
            assert_eq!(k.id_of(&bytes).to_hex(), want);
            count += 1;
        }
    }
    assert!(count >= 16);
}

#[test]
fn malformed_pairs() {
    assert_eq!(Cursor(&[0x80; 10]).n(), Err(Error::Malformed("number")));
    assert_eq!(Cursor(&[2]).flag(), Err(Error::Malformed("flag")));
    assert_eq!(Cursor(&[1]).blob(), Err(Error::Malformed("short")));
    assert_eq!(Cursor(&[1]).end(), Err(Error::Malformed("surplus")));
    let mut bytes = b"MF-REV\x01".to_vec();
    bytes.push(17);
    assert_eq!(Manifest::parse(&bytes), Err(Error::Limit));
    bytes[6] = 2;
    assert_eq!(Manifest::parse(&bytes), Err(Error::Header));
}

#[test]
fn frozen_manifest_refusals() {
    let mut n = 0;
    for tri in EXAMPLES.lines().collect::<Vec<_>>().windows(3) {
        if tri[0].starts_with("refused manifest:") && !tri[0].contains("(1)") {
            let answer = tri[0].split_once("answer ").unwrap().1;
            let data = unhex(tri[2].trim().strip_prefix("bytes ").unwrap());
            if answer == "DigestMismatch: root" {
                let m = Manifest::parse(&data).unwrap();
                let chain = EXAMPLES
                    .lines()
                    .find(|l| l.starts_with("chain(16,"))
                    .unwrap();
                let expected = unhex(chain.split_whitespace().nth(3).unwrap());
                assert_eq!(
                    m.check_root(SemDigest::from_bytes(expected.try_into().unwrap())),
                    Err(Error::Root)
                );
            } else {
                assert_eq!(Manifest::parse(&data).unwrap_err().to_string(), answer);
            }
            n += 1;
        }
    }
    assert_eq!(n, 6);
}

pub(super) fn frozen_error(title: &str) -> Vec<u8> {
    let mut lines = EXAMPLES.lines().skip_while(|l| !l.starts_with(title));
    unhex(lines.find_map(|l| l.strip_prefix("  bytes ")).unwrap())
}

pub(in crate::store) fn chain(n: usize, fanout: usize) -> (Archive, Region) {
    // Complete meaning closure of the add operation of the frozen chain.
    let mut a = Archive::new();
    for line in include_str!("add.txt").lines().skip(1) {
        let mut fields = line.split_whitespace();
        let name = fields.next().unwrap();
        let kind = ObjectType::ALL
            .into_iter()
            .find(|k| k.name() == name)
            .unwrap();
        let expected = fields.next().unwrap();
        assert_eq!(
            a.put(kind, unhex(fields.next().unwrap())).unwrap().to_hex(),
            expected
        );
    }
    let fixture = include_str!("add.txt");
    let component = ObjectId::from_bytes(
        unhex(
            fixture
                .lines()
                .next()
                .unwrap()
                .strip_prefix("component ")
                .unwrap(),
        )
        .try_into()
        .unwrap(),
    );
    let mut link = Cursor(&a.objects[&component].1);
    assert_eq!(link.blob(), Ok(AUX));
    assert_eq!(link.id(), Ok(profile()));
    assert_eq!(link.n(), Ok(0));
    let mut target = Cursor(link.blob().unwrap());
    assert_eq!(target.n(), Ok(0));
    let meaning = target.id().unwrap();
    assert_eq!(a.objects[&meaning].0, ObjectType::AIR_MEANING);
    assert_eq!(target.end(), Ok(()));
    assert_eq!(link.end(), Ok(()));
    let head = frozen_error("refused record: the byte 1 for a tree");
    let boundary = Cursor(&head[39..]).blob().unwrap().to_vec();
    let p = frozen_error("refused record: an index beyond the parameter");
    let mut cursor = Cursor(&p[1..]);
    let ty = cursor.blob().unwrap();
    assert_eq!(cursor.n(), Ok(1));
    assert_eq!(cursor.n(), Ok(1));
    let parameter = tuple(&[ty, cursor.blob().unwrap(), cursor.blob().unwrap()]);
    let value = tuple(&[ty, &[0; 12], &[0; 12]]);
    let attrs = tuple(&[&[0; 8], &[0; 12]]);
    let rows = (0..n)
        .map(|i| {
            let left = if i == 0 {
                Link::Parameter(0)
            } else {
                Link::Result(i - 1, 0)
            };
            let right = if i > 0 && i % 3 == 0 && i <= fanout * 3 {
                Link::Result(0, 0)
            } else {
                Link::Parameter(0)
            };
            Row {
                meaning,
                results: vec![value.clone()],
                attributes: attrs.clone(),
                children: vec![],
                inputs: vec![left, right],
            }
        })
        .collect();
    let r = Region {
        boundary,
        parameters: vec![parameter],
        rows,
        exits: vec![Link::Result(n - 1, 0)],
    };
    (a, r)
}

#[test]
fn frozen_chains() {
    for line in EXAMPLES.lines().filter(|l| l.starts_with("chain(")) {
        let (n, s) = line[6..]
            .split_once(')')
            .unwrap()
            .0
            .split_once(", ")
            .unwrap();
        let (mut a, r) = chain(n.parse().unwrap(), s.parse().unwrap());
        let record = a.pack(&r, Summary::default()).unwrap();
        assert_eq!(
            record.to_hex(),
            line.split_whitespace().nth(5).unwrap(),
            "{line}"
        );
        let count = a.objects.len();
        assert_eq!(a.pack(&r, Summary::default()), Ok(record));
        assert_eq!(count, a.objects.len());
        let loaded = a.unpack(record, &mut Uses::default(), &AddFixture).unwrap();
        assert_eq!(
            loaded.root.to_hex(),
            line.split_whitespace().nth(3).unwrap()
        );
        assert_eq!(loaded.region, r);
    }
}

#[test]
fn ordering_and_multiple_uses() {
    let (mut a, mut r) = chain(3, 0);
    r.rows[0].inputs[0] = Link::Result(0, 0);
    assert_eq!(
        a.pack(&r, Summary::default()),
        Err(Error::Canonical("link"))
    );
    r.rows[0].inputs[0] = Link::Parameter(0);
    r.rows[1].inputs = vec![Link::Parameter(0); 2];
    r.rows[2].inputs = vec![Link::Result(1, 0), Link::Result(0, 0)];
    assert_eq!(
        a.pack(&r, Summary::default()),
        Err(Error::Canonical("order"))
    );
    r.rows[2].inputs.reverse();
    let mut uses = Uses::default();
    let inverse = uses.rebuild(&r).unwrap();
    assert_eq!(inverse[&Link::Parameter(0)].consumers.len(), 4);
    assert_eq!(inverse[&Link::Result(2, 0)].consumers, [Use::Exit(0)]);
    assert!(inverse.validate(&r));
    let mut wrong = inverse.clone();
    wrong.remove(&Link::Parameter(0));
    assert!(!wrong.validate(&r));
}
