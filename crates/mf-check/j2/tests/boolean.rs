//! `bool@1` against its written rule. Every document here is framed by hand,
//! so no expected byte comes from the library under test.
use forge_decision_j2::{boolean, wire};

fn frame(tag: u8, body: &[u8]) -> Vec<u8> {
    [&[tag][..], &(body.len() as u64).to_be_bytes(), body].concat()
}
fn text(s: &str) -> Vec<u8> {
    frame(b's', s.as_bytes())
}
fn int(n: u32) -> Vec<u8> {
    let raw = n.to_be_bytes();
    let first = raw.iter().position(|&b| b != 0).unwrap_or(3);
    let mut body = raw[first..].to_vec();
    if body[0] >= 128 {
        body.insert(0, 0);
    }
    frame(b'i', &body)
}
fn shape(dims: &[u32]) -> Vec<u8> {
    frame(b'l', &dims.iter().flat_map(|&d| int(d)).collect::<Vec<_>>())
}
fn map(fields: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let body: Vec<u8> = fields
        .iter()
        .flat_map(|(k, v)| [text(k), v.clone()].concat())
        .collect();
    frame(b'm', &body)
}
fn tensor(dtype: &str, dims: &[u32], data: &[u8]) -> Vec<u8> {
    frame(
        b't',
        &[text(dtype), shape(dims), frame(b'y', data)].concat(),
    )
}
fn flags(dims: &[u32], data: &[u8]) -> Vec<u8> {
    tensor("bool", dims, data)
}
fn declaration(dims: &[u32]) -> Vec<u8> {
    map(&[("dtype", text("bool")), ("shape", shape(dims))])
}
const NULL: &[u8] = &[b'n', 0, 0, 0, 0, 0, 0, 0, 0];

const OWN: &str = "ec0324eaec964dfa10b25c9cfe21dbfaf48fb8e95c41ffc22737351519259cae";

type Seen = (&'static str, String, &'static str, Option<usize>);
fn judge(d: &[u8], records: &[&[u8]], r: &[u8], y: &[u8]) -> (Seen, String) {
    let e = boolean::evaluate(d, records, r, y);
    assert_eq!(e.own, OWN);
    let o = e.outcome;
    ((o.status, o.reason, o.scope, e.position), e.shared)
}
fn pass() -> Seen {
    ("Pass", "exact".into(), "exact", None)
}
fn fail(at: usize) -> Seen {
    ("Fail", "exact".into(), "exact", Some(at))
}
fn layout() -> Seen {
    (
        "Fail",
        "Structural(DTypeShapeMismatch)".into(),
        "structural",
        None,
    )
}
fn open(reason: &str) -> Seen {
    ("Inconclusive", reason.into(), "none", None)
}

// The fixed values of the rule: one flag, and one flag without an axis.
#[test]
fn the_two_fixed_values_have_their_digests() {
    for (dims, shared) in [
        (
            &[1][..],
            "9b923c0e95138402bbc403f6dc0c0a29a8f9298fa87445c69ec654fc9eb03b2c",
        ),
        (
            &[][..],
            "12bcfbbf5502e7ce79019f8b1775f3f1e066b99501051c81942ade216fc07401",
        ),
    ] {
        let t = flags(dims, &[1]);
        assert_eq!(
            judge(&declaration(dims), &[], &t, &t),
            (pass(), shared.into())
        );
    }
}

#[test]
fn scalar_cases_keep_their_digests() {
    let d = declaration(&[]);
    let t = flags(&[], &[1]);
    assert_eq!(
        judge(&d, &[], &t, &flags(&[], &[0])),
        (
            fail(0),
            "cd2cf168f2bbf740d6925be5071f85666b90efb9f34fad3d02bfe3b81b70bb5b".into()
        )
    );
    assert_eq!(
        judge(&d, &[], &t, &flags(&[1], &[1])),
        (
            layout(),
            "42dd61aef0d2f6e07460fd5c8888fa225c63545a6974ffb48f21b54544d5f2d2".into()
        )
    );
    // Null counts as absent, so both spellings have one identity.
    let shared = "db9d6555a80a2149b32de2060e78c203ccf52c79921a7e3f1ce259d27bb3ae6b";
    for d in [
        map(&[("dtype", text("bool")), ("shape", NULL.to_vec())]),
        map(&[("dtype", text("bool"))]),
    ] {
        assert_eq!(
            judge(&d, &[], &t, &t),
            (open("InvalidPolicy(shape)"), shared.into())
        );
    }
}

#[test]
fn declarations_outside_the_rule_are_named() {
    let t = flags(&[1], &[1]);
    let one = || shape(&[1]);
    for (d, reason) in [
        (b"junk".to_vec(), "declaration"),
        (shape(&[1]), "declaration"),
        (map(&[]), "dtype"),
        (map(&[("shape", one())]), "dtype"),
        (map(&[("dtype", NULL.to_vec()), ("shape", one())]), "dtype"),
        (map(&[("dtype", text("uint8")), ("shape", one())]), "dtype"),
        (map(&[("dtype", text("Bool")), ("shape", one())]), "dtype"),
        // No value range exists here, so its name is refused even with null.
        (
            map(&[
                ("domain", NULL.to_vec()),
                ("dtype", text("bool")),
                ("shape", one()),
            ]),
            "domain",
        ),
        // An unlisted name comes before the type, the first name first.
        (
            map(&[("b", int(1)), ("dtype", text("int8")), ("z", int(1))]),
            "b",
        ),
        (map(&[("dtype", text("bool")), ("shape", int(1))]), "shape"),
        (
            map(&[
                ("dtype", text("bool")),
                ("shape", frame(b'l', &frame(b'i', &[255]))),
            ]),
            "shape",
        ),
    ] {
        let (seen, _) = judge(&d, &[], &t, &t);
        assert_eq!(seen, open(&format!("InvalidPolicy({reason})")));
    }
}

#[test]
fn records_may_only_be_empty_maps() {
    let d = declaration(&[1]);
    let t = flags(&[1], &[1]);
    let empty = map(&[]);
    assert_eq!(judge(&d, &[], &t, &t), judge(&d, &[&empty, &empty], &t, &t));
    for (records, reason) in [
        (vec![map(&[("margin", int(1))])], "margin"),
        (vec![map(&[("allow", int(1)), ("margin", int(1))])], "allow"),
        (
            vec![map(&[("margin", int(1))]), map(&[("allow", int(1))])],
            "allow",
        ),
        (vec![map(&[("domain", NULL.to_vec())])], "domain"),
        (vec![map(&[("", int(0))])], ""),
        (vec![map(&[("allow", int(1))]), b"junk".to_vec()], "record"),
        (vec![NULL.to_vec()], "record"),
        (vec![vec![]], "record"),
    ] {
        let records: Vec<_> = records.iter().map(Vec::as_slice).collect();
        // A bad record also stops a bad reference and a wrong candidate.
        for (r, y) in [(&t, &t), (&b"x".to_vec(), &flags(&[1], &[0]))] {
            let (seen, _) = judge(&d, &records, r, y);
            assert_eq!(seen, open(&format!("InvalidPolicy({reason})")));
        }
    }
}

#[test]
fn nothing_is_converted_to_a_boolean() {
    let d = declaration(&[2]);
    let t = flags(&[2], &[1, 0]);
    for bad in [
        tensor("uint8", &[2], &[1, 0]),
        tensor("int8", &[2], &[1, 0]),
        flags(&[2], &[2, 0]),
        flags(&[2], &[255, 0]),
        flags(&[1, 2], &[1, 0]),
        flags(&[3], &[1, 0, 0]),
        flags(&[2], &[1]),
        frame(b'b', &[1]),
        int(1),
        NULL.to_vec(),
        b"junk".to_vec(),
        vec![],
    ] {
        assert_eq!(judge(&d, &[], &t, &bad).0, layout());
        assert_eq!(judge(&d, &[], &bad, &t).0, open("ReferenceInvalid"));
        // An invalid reference is never blamed on the candidate.
        assert_eq!(judge(&d, &[], &bad, &bad).0, open("ReferenceInvalid"));
    }
}

#[test]
fn an_output_without_elements_is_not_an_observation() {
    for dims in [&[0][..], &[3, 0], &[0, 7]] {
        let t = flags(dims, &[]);
        let d = declaration(dims);
        assert_eq!(judge(&d, &[], &t, &t).0, open("NoObservations"));
        // Its layout is still tested first.
        assert_eq!(judge(&d, &[], &t, &flags(&[1], &[1])).0, layout());
    }
}

#[test]
fn every_short_pair_follows_the_values() {
    for n in 1..=5u32 {
        let d = declaration(&[n]);
        for a in 0..1u32 << n {
            for b in 0..1u32 << n {
                let bits = |x: u32| (0..n).map(|i| (x >> i & 1) as u8).collect::<Vec<_>>();
                let seen = judge(&d, &[], &flags(&[n], &bits(a)), &flags(&[n], &bits(b))).0;
                let want = if a == b {
                    pass()
                } else {
                    fail((a ^ b).trailing_zeros() as usize)
                };
                assert_eq!(seen, want);
            }
        }
    }
}

#[test]
fn the_size_limit_is_inclusive() {
    for (n, seen) in [
        (wire::LIMIT, pass()),
        (wire::LIMIT + 1, open("ReferenceInvalid")),
    ] {
        let t = flags(&[n as u32], &vec![1; n]);
        assert_eq!(judge(&declaration(&[n as u32]), &[], &t, &t).0, seen);
    }
}

#[test]
fn host_bytes_have_one_wire_form() {
    assert_eq!(
        boolean::document(&[2, 2], &[0, 1, 2, 255]),
        Some(flags(&[2, 2], &[0, 1, 1, 1]))
    );
    assert_eq!(boolean::document(&[], &[2]), Some(flags(&[], &[1])));
    assert_eq!(boolean::document(&[0, 9], &[]), Some(flags(&[0, 9], &[])));
    for (dims, data) in [
        (&[2][..], &[1][..]),
        (&[], &[]),
        (&[0], &[1]),
        (&[usize::MAX, 2], &[1]),
    ] {
        assert_eq!(boolean::document(dims, data), None);
    }
    let d = declaration(&[1]);
    let t = flags(&[1], &[1]);
    let [a, b] = [1, 2].map(|w| judge(&d, &[], &t, &boolean::document(&[1], &[w]).unwrap()));
    assert_eq!(a, b);
}

#[test]
fn the_shared_identity_sees_every_member() {
    let d = declaration(&[1]);
    let (t, f) = (flags(&[1], &[1]), flags(&[1], &[0]));
    let (p, q) = (map(&[("a", int(1))]), map(&[("a", int(2))]));
    let (x, y) = (int(1), text("z"));
    type Case<'a> = (&'a [u8], Vec<&'a [u8]>, &'a [u8], &'a [u8]);
    let cases: Vec<Case<'_>> = vec![
        (&d, vec![], &t, &t),
        (&d, vec![], &t, &f),
        (&d, vec![], &f, &t),
        (&d, vec![], &t, b"unreadable"),
        (&d, vec![], b"unreadable", &t),
        (b"unreadable", vec![], &t, &t),
        (&d, vec![&p], &t, &t),
        (&d, vec![&q], &t, &t),
        (&d, vec![&p, &q], &t, &t),
        (&d, vec![&x], &t, &t),
        (&d, vec![&y], &t, &t),
        (&d, vec![&x, &y], &t, &t),
    ];
    let shared: Vec<_> = cases
        .iter()
        .map(|(d, rs, r, y)| judge(d, rs, r, y).1)
        .collect();
    for (i, a) in shared.iter().enumerate() {
        assert!(!shared[..i].contains(a), "case {i}");
    }
    // Copies count once, in any order.
    for (a, b) in [
        (vec![&p, &q], vec![&q, &p, &q]),
        (vec![&x, &y], vec![&y, &x, &x]),
    ] {
        let [a, b] = [a, b].map(|v| v.into_iter().map(Vec::as_slice).collect::<Vec<_>>());
        assert_eq!(judge(&d, &a, &t, &t).1, judge(&d, &b, &t, &t).1);
    }
}
