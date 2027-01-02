use super::*;

fn bytes(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    assert!(
        hex.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    );
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
fn digest(hex: &str) -> Digest {
    bytes(hex).try_into().unwrap()
}

#[test]
fn independent_state_and_link_vectors() {
    let mut roots = BTreeMap::new();
    let mut counts = [0; 4];
    for line in include_str!("../state_vectors.txt")
        .lines()
        .filter(|s| !s.starts_with('#'))
    {
        let fields: Vec<_> = line.split('|').collect();
        match fields.as_slice() {
            ["empty", height, expected] => {
                assert_eq!(DEFAULTS[height.parse::<usize>().unwrap()], digest(expected));
                counts[0] += 1;
            }
            ["path", table, id, expected] => {
                assert_eq!(path(table, id.parse().unwrap()), digest(expected));
                counts[1] += 1;
            }
            ["state", name, expected, rows @ ..] => {
                let mut tree = Tree::default();
                for row in rows {
                    let fields: Vec<_> = row.split(',').collect();
                    let [table, id, data] = fields.as_slice() else {
                        panic!("bad row {row}")
                    };
                    let encoded = bytes(data);
                    assert_eq!(encoded.first(), Some(&b'R'));
                    tree.set(table, id.parse().unwrap(), Some(&encoded));
                }
                assert_eq!(tree.root(), digest(expected), "{name}");
                assert!(roots.insert(*name, tree.root()).is_none());
                counts[2] += 1;
            }
            [
                "link",
                name,
                previous,
                sequence,
                request,
                body,
                outcome,
                result,
                root,
                expected,
            ] => {
                let answer = Answered {
                    outcome: String::from_utf8(bytes(outcome)).unwrap(),
                    result: bytes(result),
                };
                assert_eq!(roots[*name], digest(root));
                assert_eq!(
                    link(
                        LINK,
                        digest(previous),
                        sequence.parse().unwrap(),
                        &bytes(request),
                        &bytes(body),
                        &answer,
                        digest(root)
                    ),
                    digest(expected),
                    "{name}"
                );
                counts[3] += 1;
            }
            _ => panic!("bad vector {line}"),
        }
    }
    assert_eq!(counts, [3, 2, 13, 3]);
    // Exercise real SQLite storage classes, replacement, deletion and row moves.
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE items(v TEXT UNIQUE); CREATE TABLE ids(id INTEGER PRIMARY KEY,v TEXT); CREATE TABLE valueset(a,b,c,d,e);").unwrap();
    track(&db).unwrap();
    let mut tree = Tree::default();
    for (name, sql) in [
        ("one", "INSERT INTO items VALUES('a')"),
        ("replace", "UPDATE items SET v='b'"),
        (
            "order_ab",
            "UPDATE items SET v='a'; INSERT INTO items VALUES('b')",
        ),
        ("delete", "DELETE FROM items WHERE rowid=2"),
        ("changed_key", "UPDATE items SET rowid=-7"),
        (
            "large_rowid",
            "INSERT OR REPLACE INTO items(rowid,v) VALUES(9223372036854775807,'a')",
        ),
        (
            "integer_pk",
            "DELETE FROM items; INSERT INTO ids VALUES(42,'x')",
        ),
        (
            "types",
            "DELETE FROM ids; INSERT INTO valueset VALUES(NULL,-123,-3.25,'é',x'00ff'); UPDATE valueset SET rowid=3",
        ),
        ("empty", "DELETE FROM valueset"),
    ] {
        db.execute_batch(sql).unwrap();
        assert_eq!(tree.apply(&db).unwrap(), roots[name], "{name}");
        assert_eq!(scan(&db).unwrap().tree.root(), roots[name], "{name}");
    }
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE valueset(a,b); INSERT INTO valueset(rowid,a,b) VALUES(4,'',x'')",
    )
    .unwrap();
    assert_eq!(scan(&db).unwrap().tree.root(), roots["empty_fields"]);
}

#[test]
fn changes_follow_savepoints_and_cascades() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "PRAGMA foreign_keys=ON;CREATE TABLE parent(id INTEGER PRIMARY KEY);
        CREATE TABLE child(p REFERENCES parent(id) ON DELETE CASCADE);
        INSERT INTO parent VALUES(1); INSERT INTO child VALUES(1)",
    )
    .unwrap();
    track(&db).unwrap();
    let mut tree = scan(&db).unwrap().tree;
    let before = tree.root();
    db.execute_batch("SAVEPOINT effect; DELETE FROM parent; ROLLBACK TO effect; RELEASE effect")
        .unwrap();
    assert_eq!(tree.apply(&db).unwrap(), before);
    db.execute_batch("DELETE FROM parent").unwrap();
    assert_eq!(tree.apply(&db).unwrap(), DEFAULTS[256]);
}
