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

fn exchange(profile: &[u8], schema: &[u8], root: &[u8], records: &[&Record]) -> Vec<u8> {
    let items: Vec<_> = records
        .iter()
        .map(|r| t(&[&e(r.tag() as u32), r.digest(), r.bytes()]))
        .collect();
    t(&[
        profile,
        schema,
        root,
        &t(&items.iter().map(Vec::as_slice).collect::<Vec<_>>()),
    ])
}
#[test]
fn structural_order_and_retries() {
    use se3::{PROFILE, inspect, schema};
    let records = example();
    let [m, p, d, r] = records.as_slice() else {
        unreachable!()
    };
    let profile = PROFILE.as_bytes();
    let valid = exchange(profile, schema(), r.digest(), &[m, p, d, r]);
    let fail = |bytes: &[u8], name: &str, reason: &str| {
        for _ in 0..2 {
            let err = inspect(bytes).unwrap_err();
            assert_eq!((err.name, err.reason), (name, reason));
            assert_eq!(inspect(&valid).unwrap().root(), r.digest());
        }
    };
    fail(
        &exchange(b"air-se/2", &[0; 32], r.digest(), &[]),
        "ProfileUnknown",
        "profile",
    );
    fail(
        &exchange(b"air-se/2", &[0; 31], r.digest(), &[]),
        "Malformed",
        "field length",
    );
    fail(
        &exchange(profile, &[0; 32], r.digest(), &[]),
        "ProfileUnknown",
        "schema",
    );
    fail(
        &exchange(profile, schema(), r.digest(), &[p, m, m]),
        "Duplicate",
        "entry",
    );
    fail(
        &exchange(profile, schema(), r.digest(), &[d, p]),
        "NotCanonical",
        "order",
    );
    fail(
        &exchange(profile, schema(), d.digest(), &[m, p, d, r]),
        "Dangling",
        "digest",
    );
    for i in 0..4 {
        let mut short = vec![m, p, d, r];
        short.remove(i);
        fail(
            &exchange(profile, schema(), r.digest(), &short),
            "Dangling",
            "digest",
        );
    }
    let mut different = valid.clone();
    let i = different
        .windows(32)
        .position(|b| b == r.digest().as_slice())
        .unwrap();
    different[i] ^= 1;
    fail(&different, "Dangling", "digest");
    let mut mismatch = valid.clone();
    let i = mismatch
        .windows(32)
        .position(|b| b == m.digest().as_slice())
        .unwrap();
    mismatch[i] ^= 1;
    fail(&mismatch, "DigestMismatch", "entry");
    *mismatch.last_mut().unwrap() ^= 1;
    fail(&mismatch, "DigestMismatch", "entry");
    let extra = Record::encode(Tag::Parameter, &[&n(1), &port(&s(0, &[&e(1)]), &e(0))]).unwrap();
    let mut all = vec![m, p, d, r, &extra];
    all.sort_by_key(|r| (r.tag(), *r.digest()));
    fail(
        &exchange(profile, schema(), r.digest(), &all),
        "Surplus",
        "entry",
    );
    assert_eq!(inspect(&valid).unwrap().encode(), valid);
}
#[test]
fn every_changed_exchange_byte_is_seen() {
    let records = example();
    let bytes = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        records[3].digest(),
        &records.iter().collect::<Vec<_>>(),
    );
    let mut changed = bytes.clone();
    for i in 0..bytes.len() {
        assert!(se3::inspect(&bytes[..i]).is_err());
        changed[i] ^= 1;
        assert!(se3::inspect(&changed).is_err(), "byte {i}");
        changed[i] ^= 1;
    }
    changed.push(0);
    assert!(se3::inspect(&changed).is_err());
}
#[test]
fn bounds_before_allocation() {
    for (name, depth, base, tag) in [
        ("type", 64, s(1, &[b"threefry2x32", &1u32.to_le_bytes()]), 6),
        ("expr", 64, s(0, &[&n(1)]), 24),
        ("expr_type", 64, e(0), 3),
    ] {
        let mut bytes = base;
        for _ in 1..depth {
            bytes = s(tag, &[&bytes]);
        }
        assert!(Value::read(name, &bytes).is_ok());
        bytes = s(tag, &[&bytes]);
        assert_eq!(Value::read(name, &bytes).unwrap_err().name, "LimitExceeded");
    }
    assert_eq!(
        Value::read("list(u64, axes)", &n(u64::MAX))
            .unwrap_err()
            .name,
        "LimitExceeded"
    );
    assert_eq!(
        Value::read("text(text)", &[0; 1025]).unwrap_err().name,
        "LimitExceeded"
    );
    assert_eq!(Value::read("text(text)", &[]).unwrap_err().reason, "text");
}

#[test]
fn typed_boundaries_are_separate_and_bind_the_floor() {
    use mf_air::se3::{PROFILE, schema, signature_v3, state_spec_v3};
    use mf_air::v3_types::*;
    let input = Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: Some(DType::F32),
                unit: None,
            },
            vec![],
        ),
        role: Role::Value,
        name: None,
    };
    let a = signature_v3(PROFILE, schema(), std::slice::from_ref(&input), &[]).unwrap();
    let mut b = input.clone();
    if let Type::Tensor(p, _) = &mut b.ty {
        p.floor = Some(DType::F64)
    }
    assert_ne!(a, signature_v3(PROFILE, schema(), &[b], &[]).unwrap());
    assert!(state_spec_v3(PROFILE, schema(), &input).is_err());
    let state = Port {
        ty: Type::State(Box::new(input.ty)),
        role: Role::State {
            law: StateLaw::Recurrent,
            delay: 1,
        },
        name: None,
    };
    let bytes = state_spec_v3(PROFILE, schema(), &state).unwrap();
    assert_ne!(
        bytes,
        signature_v3(PROFILE, schema(), &[], std::slice::from_ref(&state)).unwrap()
    );
    assert_eq!(
        Value::read("boundary_signature", bytes.as_bytes())
            .unwrap()
            .encode(),
        bytes.as_bytes()
    );
    assert!(state_spec_v3("air-se/2", schema(), &state).is_err());
    assert!(state_spec_v3(PROFILE, &[1; 32], &state).is_err());
    assert!(signature_v3("air-se/2", schema(), &[], &[]).is_err());
    let strict = Port {
        ty: Type::Token(Channel::Strict),
        role: Role::Value,
        name: None,
    };
    assert!(signature_v3(PROFILE, schema(), &[strict], &[]).is_err());
}
#[test]
fn typed_weight_agrees_with_hand_framing() {
    use mf_air::v3_types::*;
    let weight = Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: None,
                unit: None,
            },
            vec![],
        ),
        role: Role::Parameter {
            slot: 7,
            instance: 2,
        },
        name: None,
    };
    assert_eq!(Record::parameter(0, &weight).unwrap(), example()[1]);
}
