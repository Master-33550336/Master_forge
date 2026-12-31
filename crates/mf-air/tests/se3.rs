//! Independent framing for one f32[] weight and its square root.
use mf_air::se3::{self, Record, Tag, Value};
fn t(fields: &[&[u8]]) -> Vec<u8> {
    let mut out = (fields.len() as u64).to_le_bytes().to_vec();
    for b in fields {
        out.extend((b.len() as u64).to_le_bytes());
        out.extend(*b);
    }
    out
}
fn s(k: u32, fields: &[&[u8]]) -> Vec<u8> {
    let mut out = k.to_le_bytes().to_vec();
    out.extend(t(fields));
    out
}
fn e(k: u32) -> Vec<u8> {
    s(k, &[])
}
fn n(x: u64) -> [u8; 8] {
    x.to_le_bytes()
}
fn port(element: &[u8], role: &[u8]) -> Vec<u8> {
    t(&[&s(0, &[&t(&[element, &e(0), &e(0)]), &t(&[])]), role, &e(0)])
}
fn example() -> Vec<Record> {
    let formal = s(0, &[&port(&s(1, &[&n(0)]), &e(0))]);
    let var = t(&[&t(&[&e(0), &e(1), &e(2), &e(3)]), &e(0)]);
    let signature = t(&[
        &t(&[&var]),
        &t(&[&formal]),
        &t(&[&formal]),
        &n(0),
        &n(0),
        &n(0),
        &s(0, &[&n(0)]),
    ]);
    let effects = t(&[&n(0), &[1], &[1], &e(0), &e(0)]);
    let name = b"core.scalar/sqrt@1";
    let text=b"The square root, rounded once to nearest, ties to even, in f64. The root of -0 is -0. A number below zero and a NaN give NaN.";
    let m = Record::encode(
        Tag::Meaning,
        &[
            b"core.scalar",
            b"sqrt",
            &1u32.to_le_bytes(),
            &signature,
            &n(0),
            &s(0, &[name]),
            &e(0),
            &effects,
            &e(0),
            &e(0),
            &n(0),
            &t(&[text, &n(0)]),
            &s(1, &[name]),
            &e(0),
            &e(0),
            &n(0),
        ],
    )
    .unwrap();
    let w = port(&s(0, &[&e(1)]), &s(3, &[&n(7), &n(2)]));
    let y = port(&s(0, &[&e(1)]), &e(0));
    let p = Record::encode(Tag::Parameter, &[&n(0), &w]).unwrap();
    let d = Record::encode(
        Tag::Node,
        &[
            m.digest(),
            &t(&[&y]),
            &t(&[&n(0), &e(0)]),
            &n(0),
            &t(&[&t(&[&e(1), p.digest(), &n(0)])]),
        ],
    )
    .unwrap();
    let r = Record::encode(
        Tag::Region,
        &[
            &t(&[&w]),
            &t(&[&n(0), &n(0)]),
            &n(0),
            &n(0),
            &n(0),
            &t(&[&t(&[&e(0)]), &n(0)]),
            &t(&[&t(&[&y, &t(&[&e(2), d.digest(), &n(0)])])]),
        ],
    )
    .unwrap();
    vec![m, p, d, r]
}
#[test]
fn square_root_of_one_weight() {
    let expected = [
        (
            1274,
            "fb8178c2d0c32bfc54ece82cd663493c46088b541dfc105367b92e6d0add8557",
        ),
        (
            284,
            "736e6bd6cd9f2508d4f5781a2287a9f6be2e317fb776aa65e2307e70ce8562d8",
        ),
        (
            468,
            "59c447d543311fcbb4dd630cdaa03c68c76842f1709f4fd773d6ec352334f331",
        ),
        (
            760,
            "067eacf61ae5b08899fa7ce8066fd00e3aa31286528d0ce7eb3e1f9ef82ce080",
        ),
    ];
    for (record, (len, hash)) in example().iter().zip(expected) {
        assert_eq!(record.bytes().len(), len);
        assert_eq!(record.digest().as_slice(), unhex(hash));
    }
    assert_eq!(
        se3::schema().as_slice(),
        unhex("32e475604103d0810688b0b5e6676d12b42a76704a6a49bc64176761d2a55882")
    );
}
fn unhex(x: &str) -> Vec<u8> {
    (0..x.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&x[i..i + 2], 16).unwrap())
        .collect()
}
const EXAMPLES: &str = include_str!("../../../schemas/air-se3/examples-v1.txt");
#[test]
fn byte_examples() {
    let mut lines = EXAMPLES.lines().peekable();
    let mut counts = [0; 3];
    while let Some(head) = lines.next() {
        let Some((kind, title)) = head.split_once(' ') else {
            continue;
        };
        let index = match kind {
            "value" => 0,
            "allowed" => 1,
            "refused" => 2,
            _ => continue,
        };
        let ty = title.split(':').next().unwrap();
        if index != 0 && (ty == "scope" || ty.starts_with("port at ")) {
            continue;
        }
        if !lines
            .peek()
            .is_some_and(|l| l.starts_with("  is ") || l.starts_with("  from "))
        {
            continue;
        }
        let Some(raw) = lines.by_ref().find_map(|l| l.strip_prefix("  bytes ")) else {
            panic!("{head}")
        };
        let data = unhex(raw);
        let answer = Value::read(ty, &data);
        if index == 2 {
            let expected = lines.next().unwrap().strip_prefix("  answer ").unwrap();
            let err = answer.unwrap_err();
            assert_eq!(format!("{}: {}", err.name, err.reason), expected, "{head}");
        } else {
            assert_eq!(
                answer.unwrap_or_else(|e| panic!("{head}: {e}")).encode(),
                data,
                "{head}"
            );
        }
        counts[index] += 1;
    }
    assert_eq!(counts, [227, 27, 41]);
}
