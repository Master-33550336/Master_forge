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
            "d8bff65311af724c98ba439821eae28e523f592f535469c806518eefb8a82475",
        ),
        (
            284,
            "575d639a7e3cd80747fd02edb6ea2d180834e12df40486323dc30494592342a4",
        ),
        (
            468,
            "5ff46aaf91fb8f8deb63a4713ebc20e1f4197d2746d6d81b579c2cc0d298e260",
        ),
        (
            760,
            "1c8c3ae22f55e295cd1b89ee1cb470efc6a2a0f948484e186425d6c6a9db0001",
        ),
    ];
    for (record, (len, hash)) in example().iter().zip(expected) {
        assert_eq!(record.bytes().len(), len);
        assert_eq!(record.digest().as_slice(), unhex(hash));
    }
    assert_eq!(
        se3::schema().as_slice(),
        unhex("1286d52538ca0cd5fcbd8ab2936e32115e2f26edf6b5a405ef4b746a941a875f")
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
    assert_eq!(inspect(&mismatch).unwrap_err().offset, i);
    let missing = exchange(profile, schema(), r.digest(), &[m, d, r]);
    let at = missing.windows(32).position(|b| b == p.digest()).unwrap();
    assert_eq!(inspect(&missing).unwrap_err().offset, at);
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
    // There is room for only one length word. Check that before the
    // declared arity of the tuple or the width of its first field.
    let short = [n(2), n(0)].concat();
    for name in ["list(u64, axes)", "port"] {
        let err = Value::read(name, &short).unwrap_err();
        assert_eq!((err.name, err.reason), ("Malformed", "short"));
    }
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

#[test]
fn every_primitive_has_the_published_meaning() {
    let mut count = 0;
    for line in EXAMPLES.lines().filter_map(|s| s.strip_prefix("meaning ")) {
        let mut fields = line.split_whitespace();
        let name = fields.next().unwrap();
        if let Some(m) = se3::primitive(name) {
            assert_eq!(
                m.digest().as_slice(),
                unhex(fields.next().unwrap()),
                "{name}"
            );
            assert_eq!(
                m.bytes().len(),
                fields.nth(1).unwrap().parse::<usize>().unwrap()
            );
            count += 1;
        }
    }
    assert_eq!(count, 31);
    assert_eq!(se3::primitive("core.scalar/sqrt@1").unwrap(), &example()[0]);
    assert!(se3::primitive("core.scalar/sqrt@2").is_none());
}
#[test]
fn all_registered_meanings_and_closures() {
    let mut count = 0;
    for line in EXAMPLES.lines().filter_map(|s| s.strip_prefix("meaning ")) {
        let mut f = line.split_whitespace();
        let name = f.next().unwrap();
        let m = se3::meaning(name).unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            m.bytes().len(),
            line.split_whitespace()
                .last()
                .unwrap()
                .parse::<usize>()
                .unwrap(),
            "{name}"
        );
        assert_eq!(m.digest().as_slice(), unhex(f.next().unwrap()), "{name}");
        count += 1;
    }
    assert_eq!(count, 58);
}

#[test]
fn profile_selection_is_explicit_and_writes_stay_off() {
    use se3::{Codec, PROFILE, Pin, schema};
    let current = Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap();
    let old = Pin::new("air-se/2", None, Codec::Boundary1).unwrap();
    assert!(current.authorize_write().is_err());
    assert!(old.authorize_write().is_ok());
    assert!(Pin::new("air-se/2", None, Codec::Se3).is_err());
    assert!(Pin::new("air-se/2", Some(*schema()), Codec::Boundary1).is_err());
    assert!(Pin::new(PROFILE, Some(*schema()), Codec::Boundary1).is_err());
    assert!(Pin::new(PROFILE, None, Codec::Se3).is_err());
    assert!(Pin::new(PROFILE, Some([0; 32]), Codec::Se3).is_err());
    assert!(Pin::new("air-se/4", Some(*schema()), Codec::Se3).is_err());
    for choices in [&[][..], &[old, current], &[current, current], &[old]] {
        assert!(current.check_lock(choices).is_err())
    }
    assert!(current.check_lock(&[current]).is_ok());
    assert!(old.check_lock(&[current]).is_err());
}

#[test]
fn strict_reader_distinguishes_admission_from_structure() {
    let records = example();
    let [m, p, d, r] = records.as_slice() else {
        unreachable!()
    };
    let plain = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        r.digest(),
        &[m, p, d, r],
    );
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    let old = se3::Pin::new("air-se/2", None, se3::Codec::Boundary1).unwrap();
    assert!(se3::read_program(&plain, &[old]).is_err());
    assert!(se3::read_program(&plain, &[pin, pin]).is_err());
    let w = port(&s(0, &[&e(1)]), &s(3, &[&n(7), &n(2)]));
    let y = port(&s(0, &[&e(1)]), &e(0));
    let zero = n(0);
    let scope = t(&[&zero, &zero]);
    let interface = t(&[&t(&[&e(0)]), &zero]);
    let yields = t(&[&t(&[&y, &t(&[&e(2), d.digest(), &n(1)])])]);
    let invalid = Record::encode(
        Tag::Region,
        &[&t(&[&w]), &scope, &zero, &zero, &zero, &interface, &yields],
    )
    .unwrap();
    let bad = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        invalid.digest(),
        &[m, p, d, &invalid],
    );
    assert!(se3::inspect(&bad).is_ok());
    for _ in 0..2 {
        let e = se3::read_program(&bad, &[pin]).unwrap_err();
        assert_eq!((e.name, e.reason), ("Dangling", "port"));
        assert_eq!(
            se3::read_regions(&bad, &[pin], &Default::default()).unwrap_err(),
            e
        );
        assert_eq!(e.offset, bad.len() - 8);
        assert_eq!(
            se3::read_program(&plain, &[pin]).unwrap().root(),
            r.digest()
        );
    }
}

#[test]
fn constructor_sweep() {
    // Text and payload bits can change to another valid spelling. In that
    // case the changed value must re-encode to those exact new bytes.
    let mut count = 0;
    let mut lines = EXAMPLES.lines();
    while let Some(l) = lines.next() {
        let Some(name) = l.strip_prefix("value ") else {
            continue;
        };
        let _notation = lines.next().unwrap();
        let mut data = unhex(lines.next().unwrap().strip_prefix("  bytes ").unwrap());
        let check = |b: &[u8]| {
            if let Ok(v) = Value::read(name, b) {
                assert_eq!(v.encode(), b, "{name}");
            }
        };
        for i in 0..data.len() {
            data[i] ^= 1;
            check(&data);
            data[i] ^= 1;
        }
        if name != "text(text)" {
            data.push(0);
            assert!(Value::read(name, &data).is_err(), "{name}");
            data.pop();
            data.pop();
            assert!(Value::read(name, &data).is_err(), "{name}");
        } else {
            data.push(0xff);
            assert!(Value::read(name, &data).is_err());
            data.truncate(1);
            assert!(Value::read(name, &data).is_err());
        }
        count += 1;
    }
    assert_eq!(count, 227);
}

#[test]
fn reconstruct_only_the_reachable_records() {
    let records = example();
    let expected = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        records[3].digest(),
        &records.iter().collect::<Vec<_>>(),
    );
    let mut candidates = records.clone();
    candidates.rotate_left(2);
    candidates.push(se3::primitive("core.scalar/add@1").unwrap().clone());
    let actual = se3::assemble(*records[3].digest(), &candidates).unwrap();
    assert_eq!(actual.encode(), expected);
    assert_eq!(
        se3::assemble(*records[3].digest(), &records[2..])
            .unwrap_err()
            .name,
        "Dangling"
    );
}

fn scalar(dtype: mf_air::DType) -> mf_air::v3_types::Port {
    use mf_air::v3_types::*;
    Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(dtype),
                floor: None,
                unit: None,
            },
            vec![],
        ),
        role: Role::Value,
        name: None,
    }
}
fn one_weight() -> se3::Program {
    use mf_air::v3_types::*;
    use se3::{Input, Node, Program, Region};
    let y = scalar(DType::F32);
    let mut w = y.clone();
    w.role = Role::Parameter {
        slot: 7,
        instance: 2,
    };
    Program {
        regions: vec![Region {
            parameters: vec![w],
            rows: vec![Node {
                operation: "core.scalar/sqrt@1".into(),
                results: vec![y.clone()],
                inputs: vec![Input::Parameter(0)],
                ..Default::default()
            }],
            yields: vec![(y, Input::Result(0, 0))],
            interface: Interface {
                observations: vec![Observation::Completion],
                entry: vec![],
            },
            ..Default::default()
        }],
    }
}
#[test]
fn writer_and_independent_example_agree() {
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    let expected = example();
    let mut design = one_weight();
    let root = |d: &se3::Program| {
        let bytes = d.encode(&[pin], &se3::Approvals::default())?;
        Ok::<_, se3::Error>(*se3::read_program(&bytes, &[pin])?.root())
    };
    assert_eq!(root(&design).unwrap(), *expected[3].digest());
    let dead = design.regions[0].rows[0].clone();
    design.regions[0].rows.push(dead);
    assert_eq!(root(&design).unwrap(), *expected[3].digest());
    design.regions[0].rows[1].inputs[0] = se3::Input::Result(0, 1);
    assert_eq!(root(&design).unwrap_err().reason, "port");
    design.regions[0].rows[1].inputs[0] = se3::Input::Result(0, 0);
    design.regions[0].rows[1].attributes.instance = Some(0);
    assert_eq!(root(&design).unwrap_err().name, "SettingInvalid");
    design.regions[0].rows[1].attributes.instance = None;
    design.regions[0].rows[1].operation = "core.tensor/sqrt@1".into();
    assert_eq!(root(&design).unwrap(), *expected[3].digest());
    design.regions[0].yields[0].1 = se3::Input::Result(1, 0);
    assert_ne!(root(&design).unwrap(), *expected[3].digest());
}

#[test]
fn migration_keeps_weight_instances_and_requires_the_external_order() {
    use mf_air::{AirBuilder, Dim, Op, Role, Type};
    use se3::{External, Program};
    let pin = se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap();
    let mut b = AirBuilder::new();
    let mut w = Op::builtin("weight", Type::f32([Dim::Lit(2)]), 7);
    w.role = Role::Parameter {
        slot: 7,
        instance: 2,
    };
    let x = b.op(w.clone(), &[]);
    w.role = Role::Parameter {
        slot: 7,
        instance: 3,
    };
    let y = b.op(w, &[]);
    let root = b.region(&[], &[x, y, x]);
    assert!(b.ordered(root).is_err());
    let slots = [
        External::Weight {
            slot: 7,
            instance: 2,
        },
        External::Weight {
            slot: 7,
            instance: 3,
        },
    ];
    assert_eq!(
        Program::from_inventory(&b, root, &slots[..1])
            .unwrap_err()
            .reason,
        "role"
    );
    let program = Program::from_inventory(&b, root, &slots).unwrap();
    assert_eq!(program.regions.last().unwrap().parameters.len(), 2);
    let bytes = program.encode(&[pin], &Default::default()).unwrap();
    assert_eq!(se3::read_program(&bytes, &[pin]).unwrap().encode(), bytes);
    assert!(b.ordered(root).is_err());
}

fn binary(name: &str, dtype: mf_air::DType) -> se3::Program {
    use mf_air::v3_types::*;
    let port = scalar(dtype);
    let region = se3::Region {
        parameters: vec![port.clone(), port.clone()],
        rows: vec![se3::Node {
            operation: name.to_owned(),
            inputs: vec![se3::Input::Parameter(0), se3::Input::Parameter(1)],
            results: vec![port.clone()],
            ..Default::default()
        }],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        yields: vec![(port, se3::Input::Result(0, 0))],
        ..Default::default()
    };
    se3::Program {
        regions: vec![region],
    }
}
fn pin() -> se3::Pin {
    se3::Pin::new(se3::PROFILE, Some(*se3::schema()), se3::Codec::Se3).unwrap()
}
#[test]
fn only_a_view_may_reorder_a_commuting_pair() {
    for dialect in ["scalar", "tensor"] {
        for (name, same) in [("add", true), ("mul", true), ("sub", false)] {
            let mut design = binary(&format!("core.{dialect}/{name}@1"), mf_air::DType::F32);
            let digests = |d: &se3::Program| {
                let bytes = d.encode(&[pin()], &Default::default()).unwrap();
                let result = se3::read_program(&bytes, &[pin()]).unwrap();
                (*result.root(), result.view().unwrap())
            };
            let (d1, v1) = digests(&design);
            design.regions[0].rows[0].inputs.reverse();
            let (d2, v2) = digests(&design);
            assert_ne!(d1, d2);
            assert_eq!(v1 == v2, same);
        }
    }
}
fn checked(d: &se3::Program) -> Result<Vec<u8>, se3::Error> {
    d.encode(&[pin()], &Default::default())
}
fn refuse(d: &se3::Program, name: &str, reason: &str) {
    for _ in 0..2 {
        let e = checked(d).unwrap_err();
        assert_eq!((e.name, e.reason), (name, reason));
    }
}
#[test]
fn first_refusal_in_a_row() {
    use mf_air::v3_types::*;
    let mut d = binary("core.scalar/add@1", DType::F32);
    d.regions[0].rows[0].inputs.clear();
    d.regions[0].rows[0].attributes.settings.push(None);
    refuse(&d, "PortMismatch", "count");
    d.regions[0].rows[0].attributes.settings.clear();
    d.regions[0].rows[0].attributes.instance = Some(42);
    refuse(&d, "SettingInvalid", "type");
    d.regions[0].rows[0].operation = "bad".into();
    refuse(&d, "Unsupported", "operation");
    let mut d = binary("core.scalar/add@1", DType::F32);
    d.regions[0].rows[0].results[0].name = Some("internal".into());
    d.regions[0].rows[0].inputs[1] = se3::Input::Parameter(4);
    refuse(&d, "Dangling", "port");
    d.regions[0].rows[0].inputs[1] = se3::Input::Parameter(1);
    refuse(&d, "PortMismatch", "role");
    d.regions[0].rows[0].results[0] = scalar(DType::F64);
    refuse(&d, "Unsupported", "element type");
    let mut d = binary("core.tensor/add@1", DType::F32);
    if let Type::Tensor(p, _) = &mut d.regions[0].parameters[1].ty {
        p.unit = Some("m".into())
    }
    refuse(&d, "UnitMismatch", "unit");
    d.regions[0].parameters[1].role = Role::Decay;
    refuse(&d, "FloorMismatch", "floor");
    d.regions[0].parameters[1].role = Role::Input;
    if let Type::Tensor(p, _) = &mut d.regions[0].parameters[1].ty {
        p.unit = None
    }
    let bytes = checked(&d).unwrap();
    assert_eq!(se3::read_program(&bytes, &[pin()]).unwrap().encode(), bytes);
}

fn vector(d: mf_air::DType, dimensions: &[mf_air::v3_types::Dim]) -> mf_air::v3_types::Port {
    use mf_air::v3_types::*;
    let mut p = scalar(d);
    let Type::Tensor(_, a) = &mut p.ty else {
        unreachable!()
    };
    a.extend(dimensions.iter().map(|x| Axis {
        dim: x.clone(),
        role: AxisRole::None,
    }));
    p
}
fn identity(p: mf_air::v3_types::Port) -> se3::Region {
    use mf_air::v3_types::*;
    se3::Region {
        parameters: vec![p.clone()],
        yields: vec![(p, se3::Input::Parameter(0))],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    }
}
#[test]
fn lengths_are_positional_and_canonical() {
    use mf_air::v3_types::*;
    let design = |a: &[Dim], n| {
        let mut r = identity(vector(DType::F32, a));
        r.scope.lengths = vec![Length::Open(None); n];
        se3::Program { regions: vec![r] }
    };
    let first = design(&[Dim::Length(0), Dim::Length(1)], 2);
    let second = design(&[Dim::Length(1), Dim::Length(0)], 2);
    assert_eq!(checked(&first).unwrap(), checked(&second).unwrap());
    refuse(&design(&[Dim::Length(1)], 1), "Dangling", "port");
    refuse(
        &design(&[Dim::Length(0)], 2),
        "ShapeMismatch",
        "unbound length",
    );
    refuse(&design(&[Dim::Literal(-1)], 0), "ShapeMismatch", "shape");
    refuse(
        &design(&[Dim::Quotient(Box::new(Dim::Length(0)), 0)], 1),
        "ShapeMismatch",
        "shape",
    );
    for at in 0..=4 {
        let mut dims = vec![Dim::Literal(65536); 4];
        dims.insert(at, Dim::Literal(0));
        refuse(&design(&dims, 0), "ProductTooLarge", "i64");
    }
    let mut r = first.clone();
    r.regions[0].scope.lengths[0] = Length::Open(Some(Range {
        low: Dim::Literal(3),
        high: Some(Dim::Literal(2)),
    }));
    refuse(&r, "ShapeMismatch", "empty range");
    let mut r = first;
    r.regions[0]
        .scope
        .constraints
        .push(Constraint::Equal(Dim::Length(0), Dim::Length(1)));
    r.regions[0]
        .scope
        .constraints
        .push(Constraint::Equal(Dim::Length(1), Dim::Length(0)));
    refuse(&r, "Duplicate", "entry");
}

#[test]
fn one_source_is_not_two_uses_of_a_key_or_a_token() {
    use mf_air::v3_types::*;
    for (ty, name, reason) in [
        (Type::Key("threefry2x32".into(), 1), "KeyReused", "key"),
        (
            Type::Token(Channel::Named("events".into())),
            "TokenMisused",
            "token",
        ),
        (
            Type::State(Box::new(Type::Key("threefry2x32".into(), 1))),
            "KeyReused",
            "key",
        ),
    ] {
        let mut r = identity(Port {
            ty,
            role: Role::Value,
            name: None,
        });
        r.yields.push(r.yields[0].clone());
        r.interface.observations.push(Observation::Completion);
        refuse(&se3::Program { regions: vec![r] }, name, reason);
    }
    let mut r = identity(scalar(DType::U64));
    r.parameters.push(Port {
        ty: Type::Token(Channel::Named("events".into())),
        role: Role::Value,
        name: None,
    });
    refuse(&se3::Program { regions: vec![r] }, "TokenMisused", "token");
    let mut r = identity(scalar(DType::U64));
    r.parameters.push(Port {
        ty: Type::Token(Channel::Strict),
        role: Role::Value,
        name: None,
    });
    refuse(
        &se3::Program { regions: vec![r] },
        "OrderMismatch",
        "strict",
    );
}

#[test]
fn order_of_mandatory_rows_even_with_unused_results() {
    use mf_air::v3_types::*;
    let mut d = binary("core.tensor/add@1", DType::I64);
    d.regions[0].yields[0].1 = se3::Input::Parameter(0);
    let one = checked(&d).unwrap();
    let row = d.regions[0].rows[0].clone();
    d.regions[0].rows.push(row);
    let two = checked(&d).unwrap();
    assert_ne!(one, two);
    d.regions[0].rows.clear();
    assert_ne!(one, checked(&d).unwrap());
    let mut d = binary("core.tensor/add@1", DType::F32);
    d.regions[0].yields[0].1 = se3::Input::Parameter(0);
    let one = checked(&d).unwrap();
    d.regions[0].rows.clear();
    assert_eq!(one, checked(&d).unwrap());
}

#[test]
fn a_counted_key_split_has_separate_rights() {
    use mf_air::v3_types::*;
    let key = Port {
        ty: Type::Key("threefry2x32".into(), 1),
        role: Role::Value,
        name: None,
    };
    let mut r = identity(key.clone());
    let name = "core.key/rng_split@1";
    let num = |n: u64| Some(Setting::Number(DType::U64, n.to_le_bytes().to_vec()));
    r.rows.push(se3::Node {
        operation: name.into(),
        inputs: vec![se3::Input::Parameter(0)],
        results: vec![key.clone(), key],
        attributes: Attributes {
            settings: vec![num(2)],
            instance: None,
        },
        ..Default::default()
    });
    r.yields[0].1 = se3::Input::Result(0, 1);
    let mut d = se3::Program { regions: vec![r] };
    refuse(&d, "NotApproved", "promise");
    let mut rights = se3::Approvals::default();
    let m = *se3::meaning(name).unwrap().digest();
    rights.promises.insert(m);
    let e = d.encode(&[pin()], &rights).unwrap_err();
    assert_eq!((e.name, e.reason), ("NotApproved", "key"));
    rights.keys.insert(m);
    let bytes = d.encode(&[pin()], &rights).unwrap();
    assert_eq!(
        se3::read_program(&bytes, &[pin()]).unwrap_err().name,
        "NotApproved"
    );
    assert_eq!(
        se3::read_with_approvals(&bytes, &[pin()], &rights)
            .unwrap()
            .encode(),
        bytes
    );
    assert_eq!(
        se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap_err(),
        se3::read_program(&bytes, &[pin()]).unwrap_err()
    );
    se3::read_regions(&bytes, &[pin()], &rights).unwrap();
    for n in [0, 1, 3, 65537, 1 << 32] {
        d.regions[0].rows[0].attributes.settings = vec![num(n)];
        refuse(&d, "PortMismatch", "count")
    }
    d.regions[0].rows[0].attributes.settings = vec![num((1 << 32) + 1)];
    refuse(&d, "SettingInvalid", "type")
}

#[test]
fn state_keys_and_literal_resets() {
    use mf_air::v3_types::*;
    let make = |t, delay| {
        let mut r = identity(Port {
            ty: Type::State(Box::new(t)),
            role: Role::State {
                law: StateLaw::Recurrent,
                delay,
            },
            name: None,
        });
        r.states.push(StateLink {
            parameter: 0,
            yield_index: 0,
        });
        r.starts.push(Start::Given);
        r.resets.push(Reset::Never);
        se3::Program { regions: vec![r] }
    };
    let key = Type::Key("threefry2x32".into(), 1);
    let mut d = make(key.clone(), 1);
    checked(&d).unwrap();
    d.regions[0].resets[0] = Reset::Start;
    refuse(&d, "StateMisused", "state");
    refuse(&make(key, 2), "StateMisused", "state");
    let mut d = make(scalar(DType::U32).ty, 1);
    d.regions[0].starts[0] = Start::Literal(vec![0; 4]);
    refuse(&d, "NotCanonical", "spelling");
    d.regions[0].starts[0] = Start::Literal(vec![1; 3]);
    refuse(&d, "StateMisused", "state");
    d.regions[0].starts[0] = Start::Zeros;
    d.regions[0].resets[0] = Reset::Zeros;
    refuse(&d, "NotCanonical", "spelling");
    d.regions[0].resets[0] = Reset::Start;
    checked(&d).unwrap();
    d.regions[0].states.clear();
    refuse(&d, "StateMisused", "state");
}
#[test]
fn constants_bind_all_bits_and_rank_zero_is_one_element() {
    use mf_air::v3_types::*;
    let mut d = one_weight();
    d.regions[0].parameters.clear();
    let port = scalar(DType::F64);
    let row = &mut d.regions[0].rows[0];
    row.operation = "core.tensor/const@1".into();
    row.inputs.clear();
    row.results[0] = port.clone();
    d.regions[0].yields[0].0 = port;
    let bits = |n: u64| vec![Some(Setting::Literal(n.to_le_bytes().to_vec()))];
    let mut seen = std::collections::BTreeSet::new();
    for n in [0, 1 << 63, 0x7ff8000000000001, 0x7ff8000000000002] {
        d.regions[0].rows[0].attributes.settings = bits(n);
        let b = checked(&d).unwrap();
        assert!(seen.insert(*se3::read_program(&b, &[pin()]).unwrap().root()));
    }
    for n in [0, 4, 7, 9, 16] {
        d.regions[0].rows[0].attributes.settings = vec![Some(Setting::Literal(vec![0; n]))];
        refuse(&d, "SettingInvalid", "type")
    }
    d.regions[0].rows[0].attributes.settings = vec![Some(Setting::Common(Common::Zero))];
    refuse(&d, "SettingInvalid", "type");
    d.regions[0].rows[0].attributes.settings = vec![Some(Setting::Literal(vec![]))];
    let port = vector(DType::F64, &[Dim::Literal(0)]);
    d.regions[0].rows[0].results[0] = port.clone();
    d.regions[0].yields[0].0 = port;
    checked(&d).unwrap();
}
#[test]
fn switch_binds_the_literal_and_forces_every_arm() {
    use mf_air::v3_types::*;
    let mut d = one_weight();
    let index = scalar(DType::I32);
    let value = scalar(DType::F32);
    let root = &mut d.regions[0];
    let c = |n: i32| vec![Some(Setting::Literal(n.to_le_bytes().to_vec()))];
    root.rows[0] = se3::Node {
        operation: "core.tensor/const@1".into(),
        attributes: Attributes {
            settings: c(1),
            instance: None,
        },
        results: vec![index],
        ..Default::default()
    };
    root.rows.push(se3::Node {
        operation: "core.ctrl/switch@1".into(),
        inputs: vec![se3::Input::Result(0, 0), se3::Input::Parameter(0)],
        children: vec![0, 0],
        results: vec![value.clone()],
        ..Default::default()
    });
    root.yields[0].1 = se3::Input::Result(1, 0);
    d.regions.insert(0, identity(value));
    let bytes = checked(&d).unwrap();
    let program = se3::read_program(&bytes, &[pin()]).unwrap();
    let summaries = se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap();
    // Both arms use one identity region. Its token is forced by its parent.
    assert_eq!(summaries.len(), 2);
    for (id, summary) in summaries {
        assert!(program.preimage(Tag::Region, id).is_some());
        assert_eq!(summary.can_stop, &id == program.root());
        assert!(!summary.nondeterministic);
    }
    for n in [-1, 2, i32::MAX] {
        d.regions[1].rows[0].attributes.settings = c(n);
        refuse(&d, "SwitchIndexOutside", "index");
    }
    d.regions[1].rows[0].attributes.settings = c(0);
    checked(&d).unwrap();
    d.regions[0].parameters[0].role = Role::Input;
    refuse(&d, "PortMismatch", "role");
}
#[test]
fn nested_calls_and_identical_retries() {
    use mf_air::v3_types::*;
    let mut d = se3::Program {
        regions: vec![identity(scalar(DType::I32))],
    };
    for i in 1..=65 {
        let mut region = identity(scalar(DType::I32));
        region.rows.push(se3::Node {
            operation: "core.ctrl/call@1".into(),
            inputs: vec![se3::Input::Parameter(0)],
            results: vec![scalar(DType::I32)],
            children: vec![i - 1],
            ..Default::default()
        });
        region.yields[0].1 = se3::Input::Result(0, 0);
        d.regions.push(region)
    }
    refuse(&d, "LimitExceeded", "nesting");
    d.regions.pop();
    let original = checked(&d).unwrap();
    d.regions[0].parameters[0].name = Some("internal".into());
    refuse(&d, "PortMismatch", "role");
    d.regions[0].parameters[0].name = None;
    assert_eq!(checked(&d).unwrap(), original);
    assert_eq!(
        se3::read_program(&original, &[pin()]).unwrap().encode(),
        original
    );
    // A definition body starts at its own level zero even at depth 64.
    d.regions[0].rows.push(se3::Node {
        operation: "core.tensor/add@1".into(),
        inputs: vec![se3::Input::Parameter(0); 2],
        results: vec![scalar(DType::I32)],
        ..Default::default()
    });
    d.regions[0].yields[0].1 = se3::Input::Result(0, 0);
    checked(&d).unwrap();
}

#[test]
fn control_checks_a_zero_trip_body_and_a_missing_slice() {
    use mf_air::v3_types::*;
    let body = identity(scalar(DType::I64));
    let mut root = identity(vector(DType::I64, &[Dim::Literal(0)]));
    let map = |n: u64| se3::Node {
        operation: "core.ctrl/map@1".into(),
        children: vec![0],
        inputs: vec![se3::Input::Parameter(0)],
        attributes: Attributes {
            settings: vec![
                Some(Setting::Number(DType::U64, n.to_le_bytes().to_vec())),
                Some(Setting::Number(DType::U8, vec![0])),
            ],
            instance: None,
        },
        results: vec![vector(DType::I64, &[Dim::Literal(0)])],
    };
    root.rows.push(map(1));
    root.yields[0].1 = se3::Input::Result(0, 0);
    let mut d = se3::Program {
        regions: vec![body, root],
    };
    checked(&d).unwrap();
    d.regions[1].rows[0] = map(0);
    refuse(&d, "SettingInvalid", "type");
    d.regions[1].rows[0] = map(1);
    d.regions[0] = identity(scalar(DType::U32));
    refuse(&d, "ShapeMismatch", "shape");
    d.regions[1].rows[0].attributes.settings[1] = Some(Setting::Number(DType::U8, vec![1]));
    refuse(&d, "AxisMissing", "axis")
}
#[test]
fn every_table_refusal_names_the_failed_step() {
    use mf_air::v3_types::*;
    let unary = |op: &str, shape: &[i64], settings| {
        let input = vector(DType::F32, &[Dim::Literal(2), Dim::Literal(3)]);
        let output = vector(
            DType::F32,
            &shape.iter().copied().map(Dim::Literal).collect::<Vec<_>>(),
        );
        let mut r = identity(input);
        r.rows.push(se3::Node {
            operation: format!("core.tensor/{op}@1"),
            results: vec![output.clone()],
            inputs: vec![se3::Input::Parameter(0)],
            attributes: Attributes {
                settings,
                instance: None,
            },
            ..Default::default()
        });
        r.yields[0] = (output, se3::Input::Result(0, 0));
        se3::Program { regions: vec![r] }
    };
    refuse(&unary("reshape", &[5], vec![]), "ElementCount", "elements");
    checked(&unary("reshape", &[6], vec![])).unwrap();
    let permutation = |v: &[u8]| {
        vec![Some(Setting::Numbers(
            DType::U8,
            v.iter().map(|x| vec![*x]).collect(),
        ))]
    };
    refuse(
        &unary("transpose", &[3, 2], permutation(&[0, 0])),
        "NotPermutation",
        "axes",
    );
    refuse(
        &unary("transpose", &[3, 2], permutation(&[0, 2])),
        "NotPermutation",
        "axes",
    );
    checked(&unary("transpose", &[3, 2], permutation(&[1, 0]))).unwrap();
    let axes = |v: Vec<u8>| vec![Some(Setting::Axes(v))];
    refuse(
        &unary("reduce_max", &[3], axes(vec![0, 0])),
        "AxisRepeated",
        "axes",
    );
    refuse(
        &unary("reduce_max", &[3], axes(vec![2])),
        "AxisMissing",
        "axis",
    );
    refuse(
        &unary("reduce_max", &[3], axes(vec![0])),
        "NotApproved",
        "promise",
    );
    refuse(
        &unary(
            "broadcast",
            &[2, 3],
            vec![Some(Setting::Axes(vec![1])), Some(Setting::Axes(vec![1]))],
        ),
        "SettingInvalid",
        "type",
    )
}

#[test]
fn schema_and_role_order_are_checked_in_each_port() {
    use mf_air::v3_types::*;
    let i = Dim::Length(5);
    let div = Dim::Quotient(Box::new(Dim::Length(0)), 0);
    let large = Dim::Scale(
        1 << 32,
        Box::new(Dim::Scale(1 << 32, Box::new(Dim::Length(0)))),
    );
    let open = Dim::Product(Box::new(Dim::Length(0)), Box::new(Dim::Length(1)));
    let mut p = vector(DType::I32, std::slice::from_ref(&i));
    if let Type::Tensor(t, _) = &mut p.ty {
        t.floor = Some(DType::F32)
    }
    p.role = Role::Output;
    let program = |p| {
        let mut r = identity(p);
        r.scope.lengths = vec![Length::Open(None); 3];
        se3::Program { regions: vec![r] }
    };
    let mut tuple = p.clone();
    tuple.ty = Type::Tuple(vec![p.ty.clone()]);
    refuse(&program(tuple), "Unsupported", "operation");
    refuse(&program(p.clone()), "PortMismatch", "role");
    p.role = Role::Value;
    refuse(&program(p.clone()), "Dangling", "port");
    if let Type::Tensor(_, a) = &mut p.ty {
        a[0].dim = div.clone()
    }
    refuse(&program(p), "FloorMismatch", "floor");
    refuse(
        &program(vector(DType::F32, &[div, large.clone()])),
        "ShapeMismatch",
        "shape",
    );
    refuse(
        &program(vector(DType::F32, &[open, large])),
        "ProductTooLarge",
        "i64",
    );
}

#[test]
fn a_registered_body_is_not_a_program_with_open_element_types() {
    use mf_air::v3_types::*;
    let mut p = scalar(DType::F32);
    if let Type::Tensor(precision, _) = &mut p.ty {
        precision.element = Element::Variable(0);
    }
    refuse(
        &se3::Program {
            regions: vec![identity(p)],
        },
        "Unsupported",
        "open program",
    );
}

#[test]
fn stack_compares_every_axis_occurrence() {
    use mf_air::v3_types::*;
    for (inputs, tail, valid) in [
        (vec![Dim::Length(0)], Dim::Length(0), true),
        (
            vec![Dim::Length(0), Dim::Literal(3), Dim::Literal(4)],
            Dim::Length(0),
            false,
        ),
        (
            vec![Dim::Length(0), Dim::Literal(3)],
            Dim::Literal(4),
            false,
        ),
        (vec![Dim::Length(0), Dim::Literal(3)], Dim::Literal(3), true),
    ] {
        let y = vector(DType::F32, &[Dim::Literal(inputs.len() as i64), tail]);
        let mut r = identity(y.clone());
        r.scope.lengths.push(Length::Open(None));
        r.parameters = inputs
            .into_iter()
            .map(|d| vector(DType::F32, &[d]))
            .collect();
        r.rows.push(se3::Node {
            operation: "core.tensor/stack@1".into(),
            inputs: (0..r.parameters.len()).map(se3::Input::Parameter).collect(),
            results: vec![y],
            ..Default::default()
        });
        r.yields[0].1 = se3::Input::Result(0, 0);
        let d = se3::Program { regions: vec![r] };
        if valid {
            checked(&d).unwrap();
        } else {
            refuse(&d, "ShapeMismatch", "shape");
        }
    }
}

#[test]
fn empty_axis_still_checks_the_result() {
    use mf_air::v3_types::*;
    for (name, settings) in [
        (
            "core.tensor/roll@1",
            vec![
                Some(Setting::Number(DType::U8, vec![0])),
                Some(Setting::Number(DType::I32, vec![0; 4])),
            ],
        ),
        (
            "core.tensor/reduce_max@1",
            vec![Some(Setting::Axes(vec![0]))],
        ),
    ] {
        let mut rights = se3::Approvals::default();
        rights
            .promises
            .insert(*se3::meaning(name).unwrap().digest());
        for len in [0, 1] {
            let x = vector(DType::F32, &[Dim::Literal(len), Dim::Literal(3)]);
            let y = if name.contains("roll") {
                x.clone()
            } else {
                vector(DType::F32, &[Dim::Literal(3)])
            };
            let mut r = identity(x);
            r.rows.push(se3::Node {
                operation: name.into(),
                inputs: vec![se3::Input::Parameter(0)],
                results: vec![y.clone()],
                attributes: Attributes {
                    settings: settings.clone(),
                    instance: None,
                },
                ..Default::default()
            });
            r.yields[0] = (y, se3::Input::Result(0, 0));
            let mut d = se3::Program { regions: vec![r] };
            let bytes = d.encode(&[pin()], &rights).unwrap();
            se3::read_with_approvals(&bytes, &[pin()], &rights).unwrap();
            let bad = vector(DType::F32, &[Dim::Literal(100)]);
            d.regions[0].rows[0].results[0] = bad.clone();
            d.regions[0].yields[0].0 = bad;
            assert_eq!(
                d.encode(&[pin()], &rights)
                    .err()
                    .map(|e| (e.name, e.reason)),
                Some(("ShapeMismatch", "shape"))
            );
        }
    }
}

#[test]
fn program_checks_key_primitives_before_pruning() {
    use mf_air::v3_types::*;
    let p = scalar(DType::F32);
    for op in ["key_open", "key_close"] {
        let key = Port {
            ty: Type::Key("threefry2x32".into(), 1),
            ..p.clone()
        };
        let words = vector(DType::U32, &[Dim::Literal(2)]);
        let (x, y) = if op == "key_open" {
            (key, words)
        } else {
            (words, key)
        };
        let mut child = identity(p.clone());
        child.parameters.push(x);
        child.rows.push(se3::Node {
            operation: format!("core.key/{op}@1"),
            inputs: vec![se3::Input::Parameter(1)],
            results: vec![y],
            ..Default::default()
        });
        let mut root = child.clone();
        root.rows[0] = se3::Node {
            operation: "core.ctrl/call@1".into(),
            children: vec![0],
            inputs: vec![se3::Input::Parameter(0), se3::Input::Parameter(1)],
            results: vec![p.clone()],
            ..Default::default()
        };
        root.yields[0].1 = se3::Input::Result(0, 0);
        let mut clean = child.clone();
        clean.rows.clear();
        for regions in [
            vec![child.clone()],
            vec![child.clone(), root.clone()],
            vec![child, clean, root],
        ] {
            let err = checked(&se3::Program { regions })
                .err()
                .map(|e| (e.name, e.reason));
            assert_eq!(err, Some(("Unsupported", "open program")));
        }
    }
}

#[test]
fn submission_checks_all_spellings_before_duplicates_and_limits() {
    use mf_air::v3_types::*;
    let plain = identity(scalar(DType::F32));
    let mut r = plain.clone();
    r.rows.push(se3::Node {
        operation: "unknown".into(),
        ..Default::default()
    });
    let check = |r| {
        refuse(
            &se3::Program { regions: vec![r] },
            "NotCanonical",
            "spelling",
        )
    };
    r.starts.push(Start::Literal(vec![0]));
    check(r.clone());
    r.starts[0] = Start::Zeros;
    r.resets.push(Reset::Zeros);
    check(r);
    let mut r = plain.clone();
    r.interface
        .entry
        .push(Constraint::Equal(Dim::Length(0), Dim::Literal(1)));
    check(r.clone());
    let mut duplicate = plain.clone();
    duplicate.scope.constraints = vec![Constraint::Equal(Dim::Length(0), Dim::Length(1)); 2];
    let mut excess = plain.clone();
    excess.rows.push(se3::Node {
        attributes: Attributes {
            settings: vec![None; 257],
            instance: None,
        },
        ..Default::default()
    });
    refuse(
        &se3::Program {
            regions: vec![excess.clone(), duplicate.clone(), r],
        },
        "NotCanonical",
        "spelling",
    );
    refuse(
        &se3::Program {
            regions: vec![excess, duplicate],
        },
        "Duplicate",
        "entry",
    );
    let mut r = plain;
    r.scope.constraints = vec![Constraint::Equal(Dim::Literal(1), Dim::Literal(1)); 2];
    check(r.clone());
    r.scope.constraints = vec![Constraint::Conditioned {
        left: Dim::Length(0),
        right: Dim::Length(1),
        premises: r.scope.constraints,
    }];
    check(r);
}

#[test]
fn writer_checks_starts_before_entry() {
    use mf_air::v3_types::*;
    let mut r = identity(scalar(DType::F32));
    r.starts.push(Start::Given);
    r.interface
        .entry
        .push(Constraint::Divisible(Dim::Length(0), 1));
    refuse(&se3::Program { regions: vec![r] }, "StateMisused", "state");
}

#[test]
fn region_header_precedes_rows_and_settings_precede_children() {
    use mf_air::v3_types::*;
    let mut r = identity(scalar(DType::F32));
    r.interface.observations.clear();
    r.rows.push(se3::Node::default());
    refuse(
        &se3::Program {
            regions: vec![r.clone()],
        },
        "PortMismatch",
        "count",
    );
    r.interface.observations.push(Observation::Completion);
    r.rows[0].operation = "core.scalar/sqrt@1".into();
    r.rows[0].children.push(4);
    r.rows[0].attributes.settings.push(None);
    refuse(&se3::Program { regions: vec![r] }, "PortMismatch", "count");
}

#[test]
fn reader_checks_starts_before_entry() {
    let y = port(&s(0, &[&e(1)]), &e(0));
    let p = Record::encode(Tag::Parameter, &[&n(0), &y]).unwrap();
    let entry = s(1, &[&s(0, &[&n(0)]), &n(1)]);
    let r = Record::encode(
        Tag::Region,
        &[
            &t(&[&y]),
            &t(&[&n(0), &n(0)]),
            &n(0),
            &t(&[&e(0)]),
            &n(0),
            &t(&[&t(&[&e(0)]), &t(&[&entry])]),
            &t(&[&t(&[&y, &t(&[&e(1), p.digest(), &n(0)])])]),
        ],
    )
    .unwrap();
    let bytes = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        r.digest(),
        &[&p, &r],
    );
    let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
    assert_eq!((err.name, err.reason), ("StateMisused", "state"));
}

#[test]
fn children_are_checked_in_submitted_row_order() {
    use mf_air::v3_types::*;
    let mut earlier = identity(scalar(DType::F32));
    earlier.starts.push(Start::Given);
    let mut later = identity(scalar(DType::F32));
    later.interface.observations.clear();
    let mut root = identity(scalar(DType::F32));
    for i in [1, 0] {
        root.rows.push(se3::Node {
            operation: "core.ctrl/call@1".into(),
            inputs: vec![se3::Input::Parameter(0)],
            results: vec![scalar(DType::F32)],
            children: vec![i],
            ..Default::default()
        });
    }
    refuse(
        &se3::Program {
            regions: vec![later, earlier, root],
        },
        "StateMisused",
        "state",
    );
}

#[test]
fn parameter_and_yield_errors_point_to_the_port() {
    let valid = port(&s(0, &[&e(1)]), &e(0));
    for (x, y, problem) in [
        (port(&s(0, &[&e(1)]), &e(2)), valid.clone(), "PortMismatch"),
        (valid.clone(), port(&s(0, &[&e(5)]), &e(0)), "ShapeMismatch"),
    ] {
        let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
        let r = Record::encode(
            Tag::Region,
            &[
                &t(&[&x]),
                &t(&[&n(0), &n(0)]),
                &n(0),
                &n(0),
                &n(0),
                &t(&[&t(&[&e(0)]), &n(0)]),
                &t(&[&t(&[&y, &t(&[&e(1), p.digest(), &n(0)])])]),
            ],
        )
        .unwrap();
        let bytes = exchange(
            se3::PROFILE.as_bytes(),
            se3::schema(),
            r.digest(),
            &[&p, &r],
        );
        let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
        assert_eq!(err.name, problem);
        let target = if problem == "PortMismatch" { &x } else { &y };
        assert_eq!(
            err.offset,
            bytes
                .windows(target.len())
                .rposition(|b| b == target)
                .unwrap()
        );
    }
}

#[test]
fn reader_refuses_an_unbound_fresh_length_at_a_call() {
    let precision = t(&[&s(0, &[&e(1)]), &e(0), &e(0)]);
    let axis = t(&[&s(0, &[&n(0)]), &e(1)]);
    let x = t(&[&s(0, &[&precision, &t(&[&axis])]), &e(0), &e(0)]);
    let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
    let input = t(&[&e(1), p.digest(), &n(0)]);
    let region = |length: &[u8], source: &[u8]| {
        Record::encode(
            Tag::Region,
            &[
                &t(&[&x]),
                &t(&[&t(&[length]), &n(0)]),
                &n(0),
                &n(0),
                &n(0),
                &t(&[&t(&[&e(0)]), &n(0)]),
                &t(&[&t(&[&x, source])]),
            ],
        )
        .unwrap()
    };
    let open = s(0, &[&e(0)]);
    let child = region(&open, &input);
    let m = se3::meaning("core.ctrl/call@1").unwrap();
    let node = Record::encode(
        Tag::Node,
        &[
            m.digest(),
            &t(&[&x]),
            &t(&[&n(0), &e(0)]),
            &t(&[child.digest()]),
            &t(&[&input]),
        ],
    )
    .unwrap();
    let output = t(&[&e(2), node.digest(), &n(0)]);
    let encode = |decl: &[u8]| {
        let root = region(decl, &output);
        se3::assemble(
            *root.digest(),
            &[m.clone(), p.clone(), node.clone(), child.clone(), root],
        )
        .unwrap()
        .encode()
    };
    se3::read_program(&encode(&open), &[pin()]).unwrap();
    let fresh = s(1, &[&t(&[&s(1, &[&n(0)]), &e(0)])]);
    let bytes = encode(&fresh);
    let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
    assert_eq!((err.name, err.reason), ("ShapeMismatch", "unbound length"));
    assert_eq!(err.source.unwrap().binder, Some(0));
    assert_eq!(
        err.offset,
        bytes
            .windows(node.bytes().len())
            .position(|b| b == node.bytes())
            .unwrap()
    );
}

#[test]
fn a_bad_yield_precedes_a_key_among_map_constants() {
    use mf_air::v3_types::*;
    let key = Port {
        ty: Type::Key("threefry2x32".into(), 1),
        ..scalar(DType::F32)
    };
    let mut body = identity(scalar(DType::I64));
    body.parameters.push(key.clone());
    let value = vector(DType::I64, &[Dim::Literal(2)]);
    let mut root = identity(value.clone());
    root.parameters.push(key);
    root.rows.push(se3::Node {
        operation: "core.ctrl/map@1".into(),
        children: vec![0],
        inputs: vec![se3::Input::Parameter(0), se3::Input::Parameter(1)],
        attributes: Attributes {
            settings: vec![
                Some(Setting::Number(DType::U64, n(1).to_vec())),
                Some(Setting::Number(DType::U8, vec![0])),
            ],
            instance: None,
        },
        results: vec![value],
    });
    root.yields[0].1 = se3::Input::Result(0, 0);
    let mut d = se3::Program {
        regions: vec![body, root],
    };
    refuse(&d, "KeyReused", "key");
    d.regions[1].yields[0].0 = scalar(DType::I64);
    refuse(&d, "ShapeMismatch", "shape");
}

#[test]
fn a_missing_length_source_precedes_the_next_submitted_row() {
    use mf_air::v3_types::*;
    let x = vector(DType::F32, &[Dim::Length(0)]);
    let mut root = identity(x.clone());
    root.scope.lengths.push(Length::Fresh(Range {
        low: Dim::Literal(0),
        high: None,
    }));
    root.rows.push(se3::Node {
        operation: "core.tensor/add@1".into(),
        inputs: vec![se3::Input::Parameter(0); 2],
        results: vec![x],
        ..Default::default()
    });
    root.rows.push(se3::Node::default());
    refuse(
        &se3::Program {
            regions: vec![root],
        },
        "ShapeMismatch",
        "unbound length",
    );
}

fn stack_with_state(
    mut tensors: Vec<mf_air::v3_types::Port>,
    y: mf_air::v3_types::Port,
) -> se3::Program {
    use mf_air::v3_types::*;
    use se3::Input::{Parameter, Result};
    let mut r = identity(tensors[0].clone());
    let state = Port {
        ty: Type::State(Box::new(scalar(DType::I64).ty)),
        role: Role::State {
            law: StateLaw::Recurrent,
            delay: 1,
        },
        name: None,
    };
    let index = tensors.len();
    tensors.push(state.clone());
    r.parameters = tensors;
    r.states.push(StateLink {
        parameter: index as u64,
        yield_index: 1,
    });
    r.starts.push(Start::Given);
    r.resets.push(Reset::Never);
    r.interface.observations.push(Observation::Completion);
    r.yields.push((state, Parameter(index)));
    let mut program = se3::Program { regions: vec![r] };
    checked(&program).unwrap();
    let r = &mut program.regions[0];
    r.yields[0] = (y.clone(), Result(0, 0));
    r.rows.push(se3::Node {
        operation: "core.tensor/stack@1".into(),
        results: vec![y],
        ..Default::default()
    });
    program
}

#[test]
fn stack_rejects_state_in_either_operand() {
    use mf_air::v3_types::*;
    use se3::Input::Parameter;
    let mut program = stack_with_state(
        vec![scalar(DType::I64)],
        vector(DType::I64, &[Dim::Literal(2)]),
    );
    for [a, b] in [[0, 1], [1, 0]] {
        program.regions[0].rows[0].inputs = vec![Parameter(a), Parameter(b)];
        refuse(&program, "StateMisused", "state");
    }
}

#[test]
fn stack_compares_whole_operands_in_order() {
    use mf_air::v3_types::{
        DType,
        Dim::{Length, Literal},
    };
    use se3::Input::Parameter;
    let v = |n| vector(DType::I64, &[Literal(n)]);
    let y = vector(DType::I64, &[Literal(3), Literal(2)]);
    for second in [v(3), scalar(DType::I64), v(2)] {
        let matches = second == v(2);
        let mut program = stack_with_state(vec![v(2), second], y.clone());
        for order in [[2, 0, 1], [0, 2, 1], [0, 1, 2]] {
            program.regions[0].rows[0].inputs = order.map(Parameter).to_vec();
            if !matches && order[2] == 2 {
                refuse(&program, "ShapeMismatch", "shape");
            } else {
                refuse(&program, "StateMisused", "state");
            }
        }
    }
    let mut program = stack_with_state(
        vec![v(3), v(4)],
        vector(DType::I64, &[Literal(4), Length(0)]),
    );
    let r = &mut program.regions[0];
    r.scope.lengths.push(mf_air::v3_types::Length::Open(None));
    r.parameters.push(vector(DType::I64, &[Length(0)]));
    // The first length is open, but 3 and 4 already contradict each other before the State.
    r.rows[0].inputs = [3, 0, 1, 2].map(Parameter).to_vec();
    refuse(&program, "ShapeMismatch", "shape");
}

#[test]
fn singleton_stack_checks_operand_and_result_tail() {
    use mf_air::v3_types::{DType, Dim::Literal};
    for tail in [2, 3] {
        let mut program = stack_with_state(
            vec![vector(DType::I64, &[Literal(2)])],
            vector(DType::I64, &[Literal(1), Literal(tail)]),
        );
        program.regions[0].rows[0].inputs = vec![se3::Input::Parameter(1)];
        refuse(&program, "StateMisused", "state");
        program.regions[0].rows[0].inputs = vec![se3::Input::Parameter(0)];
        if tail == 2 {
            checked(&program).unwrap();
        } else {
            refuse(&program, "ShapeMismatch", "shape");
        }
    }
}

#[test]
fn reader_rejects_state_in_either_stack_operand() {
    let precision = t(&[&s(0, &[&e(4)]), &e(0), &e(0)]);
    let scalar = s(0, &[&precision, &n(0)]);
    let x = t(&[&scalar, &e(0), &e(0)]);
    let state = t(&[&s(3, &[&scalar]), &s(5, &[&e(0), &n(1)]), &e(0)]);
    let axis = |k| t(&[&s(1, &[&n(k)]), &e(1)]);
    let tensor = |dims: &[&[u8]]| t(&[&s(0, &[&precision, &t(dims)]), &e(0), &e(0)]);
    let m = se3::meaning("core.tensor/stack@1").unwrap();
    let check = |params: &[&[u8]], order: &[usize], y: &[u8], expected| {
        let mut records = vec![m.clone()];
        let mut refs = vec![];
        for (i, port) in params.iter().enumerate() {
            let p = Record::encode(Tag::Parameter, &[&n(i as u64), port]).unwrap();
            refs.push(t(&[&e(1), p.digest(), &n(0)]));
            records.push(p);
        }
        let inputs = t(&order
            .iter()
            .map(|&i| refs[i].as_slice())
            .collect::<Vec<_>>());
        let node = Record::encode(
            Tag::Node,
            &[m.digest(), &t(&[y]), &t(&[&n(0), &e(0)]), &n(0), &inputs],
        )
        .unwrap();
        let output = t(&[&e(2), node.digest(), &n(0)]);
        let last = params.len() - 1;
        let root = Record::encode(
            Tag::Region,
            &[
                &t(params),
                &t(&[&n(0), &n(0)]),
                &t(&[&t(&[&n(last as u64), &n(1)])]),
                &t(&[&e(0)]),
                &t(&[&e(3)]),
                &t(&[&t(&[&e(0), &e(0)]), &n(0)]),
                &t(&[&t(&[y, &output]), &t(&[&state, &refs[last]])]),
            ],
        )
        .unwrap();
        let digest = *root.digest();
        records.extend([node, root]);
        let bytes = se3::assemble(digest, &records).unwrap().encode();
        let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
        assert_eq!((err.name, err.reason), expected);
    };
    let misuse = ("StateMisused", "state");
    let mismatch = ("ShapeMismatch", "shape");
    let two = tensor(&[&axis(2)]);
    for order in [[0, 1], [1, 0]] {
        check(&[&x, &state], &order, &two, misuse);
    }
    let y = tensor(&[&axis(3), &axis(2)]);
    for second in [&x, &tensor(&[&axis(3)]), &two] {
        let params: &[&[u8]] = &[&two, second, &state];
        check(params, &[2, 0, 1], &y, misuse);
        check(params, &[0, 2, 1], &y, misuse);
        check(
            params,
            &[0, 1, 2],
            &y,
            if second == &two { misuse } else { mismatch },
        );
    }
}

#[test]
fn reader_names_the_length_in_entry_and_open_range_refusals() {
    let x = port(&s(0, &[&e(1)]), &e(0));
    let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
    let input = t(&[&e(1), p.digest(), &n(0)]);
    let fresh = s(1, &[&t(&[&s(1, &[&n(0)]), &e(0)])]);
    let length = |k| s(0, &[&n(k)]);
    let check = |range: Vec<u8>, entry: Vec<u8>, name, reason, k| {
        let open = s(0, &[&range]);
        let r = Record::encode(
            Tag::Region,
            &[
                &t(&[&x]),
                &t(&[&t(&[&open, &fresh]), &n(0)]),
                &n(0),
                &n(0),
                &n(0),
                &t(&[&t(&[&e(0)]), &entry]),
                &t(&[&t(&[&x, &input])]),
            ],
        )
        .unwrap();
        let bytes = exchange(
            se3::PROFILE.as_bytes(),
            se3::schema(),
            r.digest(),
            &[&p, &r],
        );
        let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
        assert_eq!((err.name, err.reason), (name, reason));
        assert_eq!(err.source.unwrap().binder, Some(k));
    };
    let entry = |k| t(&[&s(1, &[&length(k), &n(3)])]);
    let range = |hi: &[u8]| s(1, &[&t(&[&length(1), hi])]);
    check(e(0), entry(1), "ShapeMismatch", "unbound length", 1);
    check(range(&e(0)), t(&[]), "ShapeMismatch", "unbound length", 1);
    check(e(0), entry(9), "Dangling", "port", 9);
    // A dangling upper bound takes priority over the fresh lower bound.
    check(range(&s(1, &[&length(9)])), t(&[]), "Dangling", "port", 9);
}

#[test]
fn writer_names_the_first_fresh_bound_unless_a_length_is_dangling() {
    use mf_air::v3_types::*;
    let fresh = Length::Fresh(Range {
        low: Dim::Literal(0),
        high: None,
    });
    for (high, name, reason, k) in [
        (1, "ShapeMismatch", "unbound length", 2),
        (9, "Dangling", "port", 9),
    ] {
        let mut r = identity(scalar(DType::I64));
        r.scope.lengths = vec![
            Length::Open(Some(Range {
                low: Dim::Length(2),
                high: Some(Dim::Length(high)),
            })),
            fresh.clone(),
            fresh.clone(),
        ];
        let err = checked(&se3::Program { regions: vec![r] }).unwrap_err();
        assert_eq!((err.name, err.reason), (name, reason));
        assert_eq!(err.source.unwrap().binder, Some(k));
    }
}

#[test]
fn region_summaries_match_program_checks_and_storage_flags() {
    use mf_air::DType;
    let rights = se3::Approvals::default();
    for (program, expected) in [
        (one_weight(), [0, 0]),
        (binary("core.scalar/add@1", DType::F32), [0, 0]),
        (binary("core.scalar/add@1", DType::I64), [1, 0]),
    ] {
        let bytes = checked(&program).unwrap();
        let exchange = se3::read_program(&bytes, &[pin()]).unwrap();
        let summaries = se3::read_regions(&bytes, &[pin()], &rights).unwrap();
        assert_eq!(summaries.len(), 1);
        let summary = summaries[exchange.root()];
        assert_eq!(
            [
                u8::from(summary.can_stop),
                u8::from(summary.nondeterministic)
            ],
            expected
        );
        for pins in [&[][..], &[pin(), pin()]] {
            assert_eq!(
                se3::read_regions(&bytes, pins, &rights).unwrap_err(),
                se3::read_program(&bytes, pins).unwrap_err()
            );
        }
        let short = &bytes[..bytes.len() - 1];
        assert_eq!(
            se3::read_regions(short, &[pin()], &rights).unwrap_err(),
            se3::read_program(short, &[pin()]).unwrap_err()
        );
    }
}

#[test]
fn region_reader_stops_before_the_program_check() {
    let x = port(&s(1, &[&n(0)]), &e(0));
    let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
    let r = Record::encode(
        Tag::Region,
        &[
            &t(&[&x]),
            &t(&[&n(0), &n(0)]),
            &n(0),
            &n(0),
            &n(0),
            &t(&[&t(&[&e(0)]), &n(0)]),
            &t(&[&t(&[&x, &t(&[&e(1), p.digest(), &n(0)])])]),
        ],
    )
    .unwrap();
    let bytes = exchange(
        se3::PROFILE.as_bytes(),
        se3::schema(),
        r.digest(),
        &[&p, &r],
    );
    let err = se3::read_program(&bytes, &[pin()]).unwrap_err();
    assert_eq!((err.name, err.reason), ("Unsupported", "open program"));
    let summaries = se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap();
    assert_eq!(
        summaries[r.digest()],
        se3::RegionSummary {
            can_stop: false,
            nondeterministic: false
        }
    );
}

#[test]
fn state_read_compares_each_result_with_its_part_in_order() {
    let precision = t(&[&s(0, &[&e(1)]), &s(1, &[&e(1)]), &e(0)]);
    let tensor = |role| s(0, &[&precision, &t(&[&t(&[&s(1, &[&n(1)]), &e(role)])])]);
    let (time, batch, plain) = (tensor(2), tensor(3), tensor(1));
    let pair = s(4, &[&t(&[&time, &plain])]);
    let state = t(&[&s(3, &[&pair]), &s(5, &[&e(0), &n(1)]), &e(0)]);
    let p = Record::encode(Tag::Parameter, &[&n(0), &state]).unwrap();
    let input = t(&[&e(1), p.digest(), &n(0)]);
    let m = se3::meaning("core.ctrl/state_read@1").unwrap();
    let read = |first: &[u8], second: &[u8]| {
        let value = |ty: &[u8]| t(&[ty, &e(0), &e(0)]);
        let row = Record::encode(
            Tag::Node,
            &[
                m.digest(),
                &t(&[&value(first), &value(second)]),
                &t(&[&n(0), &e(0)]),
                &n(0),
                &t(&[&input]),
            ],
        )
        .unwrap();
        let exit = t(&[&value(first), &t(&[&e(2), row.digest(), &n(0)])]);
        let root = Record::encode(
            Tag::Region,
            &[
                &t(&[&state]),
                &t(&[&n(0), &n(0)]),
                &t(&[&t(&[&n(0), &n(1)])]),
                &t(&[&e(0)]),
                &t(&[&e(3)]),
                &t(&[&t(&[&e(0), &e(0)]), &n(0)]),
                &t(&[&exit, &t(&[&state, &input])]),
            ],
        )
        .unwrap();
        let bytes = se3::assemble(*root.digest(), &[m.clone(), p.clone(), row, root])
            .unwrap()
            .encode();
        let result = se3::read_program(&bytes, &[pin()]).map(|_| ());
        assert_eq!(
            se3::read_regions(&bytes, &[pin()], &Default::default()).map(|_| ()),
            result
        );
        result.map_err(|e| (e.name, e.reason))
    };
    let wrapped = s(3, &[&plain]);
    let mismatch = Err(("ShapeMismatch", "shape"));
    read(&time, &plain).unwrap();
    assert_eq!(read(&batch, &plain), mismatch);
    assert_eq!(read(&batch, &wrapped), mismatch);
    assert_eq!(read(&time, &wrapped), Err(("StateMisused", "state")));
}

// One variable shared by every operand and result. Build the strict chain
// independently of the writer so a wrong token decision is observable.
fn element_rows(rows: &[(&str, bool)]) -> Vec<u8> {
    let x = port(&s(1, &[&n(0)]), &e(0));
    let token = t(&[&s(2, &[&e(0)]), &e(0), &e(0)]);
    let mut params = vec![x.as_slice()];
    let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
    let input = t(&[&e(1), p.digest(), &n(0)]);
    let q = Record::encode(Tag::Parameter, &[&n(1), &token]).unwrap();
    let mut chain = t(&[&e(1), q.digest(), &n(0)]);
    let mut records = vec![p, q];
    let mut exits = vec![];
    for &(op, strict) in rows {
        let m = se3::meaning(op).unwrap();
        let mut args = vec![input.as_slice(); if op == "core.scalar/sqrt@1" { 1 } else { 2 }];
        let mut results = vec![x.as_slice()];
        if strict {
            args.push(&chain);
            results.push(&token);
        }
        let row = Record::encode(
            Tag::Node,
            &[
                m.digest(),
                &t(&results),
                &t(&[&n(0), &e(0)]),
                &n(0),
                &t(&args),
            ],
        )
        .unwrap();
        exits.push(t(&[&x, &t(&[&e(2), row.digest(), &n(0)])]));
        if strict {
            chain = t(&[&e(2), row.digest(), &n(1)]);
        }
        records.push(row);
    }
    if rows.iter().any(|r| r.1) {
        params.push(&token);
        exits.push(t(&[&token, &chain]));
    }
    let root = Record::encode(
        Tag::Region,
        &[
            &t(&params),
            &t(&[&n(0), &n(0)]),
            &n(0),
            &n(0),
            &n(0),
            &t(&[&t(&vec![e(0).as_slice(); exits.len()]), &n(0)]),
            &t(&exits.iter().map(Vec::as_slice).collect::<Vec<_>>()),
        ],
    )
    .unwrap();
    let id = *root.digest();
    records.push(root);
    se3::assemble(id, &records).unwrap().encode()
}

#[test]
fn element_choices_must_satisfy_every_row_before_the_strict_chain() {
    let sqrt = ("core.scalar/sqrt@1", false);
    let modulo = ("core.scalar/mod@1", true);
    let add = ("core.scalar/add@1", true);
    let control = element_rows(&[add, modulo]);
    assert_eq!(
        se3::read_program(&control, &[pin()]).unwrap_err().reason,
        "open program"
    );
    for rows in [[sqrt, modulo], [modulo, sqrt], [sqrt, (modulo.0, false)]] {
        let bytes = element_rows(&rows);
        let error = se3::read_program(&bytes, &[pin()]).unwrap_err();
        assert_eq!((error.name, error.reason), ("Unsupported", "element type"));
        assert_eq!(
            se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap_err(),
            error
        );
    }
}

#[test]
fn element_choices_can_make_an_earlier_add_non_stopping() {
    let bytes = element_rows(&[("core.scalar/add@1", false), ("core.scalar/sqrt@1", false)]);
    let checked = se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap();
    assert!(!checked.values().next().unwrap().can_stop);
}

#[test]
fn element_choices_include_unused_rows_and_recheck_after_pruning() {
    let x = variable_port(0);
    let mut r = identity(x.clone());
    for op in ["core.scalar/mod@1", "core.scalar/sqrt@1"] {
        r.rows.push(se3::Node {
            operation: op.into(),
            inputs: vec![se3::Input::Parameter(0); if r.rows.is_empty() { 2 } else { 1 }],
            results: vec![x.clone()],
            ..Default::default()
        });
    }
    r.yields[0].1 = se3::Input::Result(0, 0);
    let mut program = se3::Program { regions: vec![r] };
    refuse(&program, "Unsupported", "element type");
    program.regions[0].rows[0].operation = "core.scalar/add@1".into();
    refuse(&program, "DefinitionInvalid", "binders");
}

fn variable_port(i: u64) -> mf_air::v3_types::Port {
    use mf_air::v3_types::*;
    let mut x = scalar(DType::F32);
    let Type::Tensor(p, _) = &mut x.ty else {
        unreachable!()
    };
    p.element = Element::Variable(i);
    x
}

#[test]
fn element_choices_concrete_signature_ports_narrow_operands_and_results() {
    let op = "core.scalar/wrapping_add@1";
    let bytes = element_rows(&[(op, false)]);
    let error = se3::read_program(&bytes, &[pin()]).unwrap_err();
    assert_eq!((error.name, error.reason), ("Unsupported", "open program"));
    se3::read_regions(&bytes, &[pin()], &Default::default()).unwrap();
    for rows in [
        [(op, false), ("core.scalar/sqrt@1", false)],
        [("core.scalar/sqrt@1", false), (op, false)],
    ] {
        let error = se3::read_program(&element_rows(&rows), &[pin()]).unwrap_err();
        assert_eq!((error.name, error.reason), ("Unsupported", "element type"));
    }
}
fn selector_program(op: &str) -> se3::Program {
    use mf_air::v3_types::*;
    let data = scalar(DType::F32);
    let mut r = identity(data.clone());
    r.parameters.push(variable_port(0));
    r.rows.push(se3::Node {
        operation: op.into(),
        inputs: vec![se3::Input::Parameter(1), se3::Input::Parameter(0)],
        results: vec![data.clone()],
        children: vec![0, 0],
        ..Default::default()
    });
    r.yields[0].1 = se3::Input::Result(0, 0);
    se3::Program {
        regions: vec![identity(data), r],
    }
}

#[test]
fn element_choices_cond_selector() {
    check_selector("core.ctrl/cond@1", mf_air::v3_types::Control::Cond);
}
#[test]
fn element_choices_switch_selector() {
    check_selector("core.ctrl/switch@1", mf_air::v3_types::Control::Switch);
}
fn check_selector(op: &str, control: mf_air::v3_types::Control) {
    use mf_air::v3_types::*;
    let mut program = selector_program(op);
    let param = scalar(DType::F32).ty;
    let ports = std::slice::from_ref(&param);
    let child = Boundary {
        parameters: ports.to_vec(),
        yields: ports.to_vec(),
        ..Default::default()
    };
    let err = control
        .check(
            &[variable_port(0).ty, param.clone()],
            ports,
            &[child.clone(), child],
            None,
        )
        .unwrap_err();
    assert_eq!((err.kind, err.reason), ("Unsupported", "element type"));
    refuse(&program, "Unsupported", "open program");
    program.regions[1].rows.push(se3::Node {
        operation: "core.scalar/sqrt@1".into(),
        inputs: vec![se3::Input::Parameter(1)],
        results: vec![variable_port(0)],
        ..Default::default()
    });
    refuse(&program, "Unsupported", "element type");
    // Whole-region element admission follows the last row.
    program.regions[1].rows.push(se3::Node {
        operation: "core.scalar/sqrt@1".into(),
        ..Default::default()
    });
    refuse(&program, "PortMismatch", "count");
}

#[test]
fn element_choices_of_an_unselected_child_restrict_its_caller() {
    use se3::Input::{Parameter, Result};
    let x = variable_port(0);
    let mut branch = identity(x.clone());
    branch.rows.push(se3::Node {
        operation: "core.scalar/sqrt@1".into(),
        inputs: vec![Parameter(0)],
        results: vec![x.clone()],
        ..Default::default()
    });
    branch.yields[0].1 = Result(0, 0);
    let mut parent = identity(x.clone());
    parent.parameters.push(scalar(mf_air::DType::Bool));
    parent.rows.push(se3::Node {
        operation: "core.ctrl/cond@1".into(),
        inputs: vec![Parameter(1), Parameter(0)],
        children: vec![0, 1],
        results: vec![x.clone()],
        ..Default::default()
    });
    parent.rows.push(se3::Node {
        operation: "core.scalar/mod@1".into(),
        inputs: vec![Result(0, 0), Parameter(0)],
        results: vec![x.clone()],
        ..Default::default()
    });
    parent.yields[0].1 = Result(1, 0);
    let mut program = se3::Program {
        regions: vec![identity(x), branch, parent],
    };
    refuse(&program, "Unsupported", "element type");
    program.regions[2].rows[0].children.reverse();
    refuse(&program, "Unsupported", "element type");
    program.regions[2].rows[1].operation = "core.scalar/add@1".into();
    refuse(&program, "Unsupported", "open program");
}

// The row itself can bind the two slots. Only later rows make their
// equality impossible. All three constraints belong to the same region.
fn check_part_equality(op: &str) {
    use mf_air::v3_types::*;
    use se3::Input::Parameter;
    let x = variable_port(0);
    let y = variable_port(1);
    let vector = |mut p: Port, n| {
        let Type::Tensor(_, axes) = &mut p.ty else {
            unreachable!()
        };
        axes.push(Axis {
            dim: Dim::Literal(n),
            role: AxisRole::None,
        });
        p
    };
    let state = |p: &Port| Port {
        ty: Type::State(Box::new(p.ty.clone())),
        ..p.clone()
    };
    let mut r = identity(x.clone());
    r.parameters.push(y.clone());
    let (inputs, result) = match op {
        "core.tensor/stack@1" => (vec![Parameter(0), Parameter(1)], vector(y.clone(), 2)),
        "core.tensor/index@1" => {
            r.parameters
                .extend([vector(x.clone(), 2), scalar(DType::I64)]);
            (vec![Parameter(2), Parameter(3)], y.clone())
        }
        "core.ctrl/state_read@1" => {
            r.parameters.push(state(&x));
            (vec![Parameter(2)], y.clone())
        }
        "core.ctrl/state_out@1" => {
            r.parameters.push(state(&x));
            (vec![Parameter(2), Parameter(1)], state(&y))
        }
        _ => unreachable!(),
    };
    r.rows.push(se3::Node {
        operation: op.into(),
        inputs,
        results: vec![result],
        ..Default::default()
    });
    let mut program = se3::Program { regions: vec![r] };
    refuse(&program, "Unsupported", "open program");
    let rows = &mut program.regions[0].rows;
    rows.push(se3::Node {
        operation: "core.scalar/sqrt@1".into(),
        inputs: vec![Parameter(0)],
        results: vec![x],
        ..Default::default()
    });
    rows.push(se3::Node {
        operation: "core.scalar/mod@1".into(),
        inputs: vec![Parameter(1); 2],
        results: vec![y],
        ..Default::default()
    });
    refuse(&program, "Unsupported", "element type");
}
#[test]
fn element_equality_stack() {
    check_part_equality("core.tensor/stack@1")
}
#[test]
fn element_equality_index() {
    check_part_equality("core.tensor/index@1")
}
#[test]
fn element_equality_state_read() {
    check_part_equality("core.ctrl/state_read@1")
}
#[test]
fn element_equality_state_out() {
    check_part_equality("core.ctrl/state_out@1")
}

#[test]
fn element_equality_scan_carry() {
    use mf_air::v3_types::*;
    use se3::Input::{Parameter, Result};
    let x = variable_port(0);
    let y = variable_port(1);
    let mut child = identity(x.clone());
    child.parameters.push(y.clone());
    child.yields[0] = (y.clone(), Parameter(1));
    let mut parent = identity(x.clone());
    let mut seq = y.clone();
    let Type::Tensor(_, axes) = &mut seq.ty else {
        unreachable!()
    };
    axes.push(Axis {
        dim: Dim::Literal(1),
        role: AxisRole::None,
    });
    parent.parameters.push(seq);
    let one = Some(Setting::Number(DType::U64, 1u64.to_le_bytes().to_vec()));
    parent.rows.push(se3::Node {
        operation: "core.ctrl/scan@1".into(),
        children: vec![0],
        inputs: vec![Parameter(0), Parameter(1)],
        results: vec![y.clone()],
        attributes: Attributes {
            settings: vec![
                one.clone(),
                one,
                Some(Setting::Number(DType::U8, vec![0])),
                Some(Setting::Number(DType::Bool, vec![0])),
            ],
            instance: None,
        },
    });
    parent.rows.push(se3::Node {
        operation: "core.scalar/sqrt@1".into(),
        inputs: vec![Parameter(0)],
        results: vec![x],
        ..Default::default()
    });
    parent.rows.push(se3::Node {
        operation: "core.scalar/mod@1".into(),
        inputs: vec![Result(0, 0); 2],
        results: vec![y],
        ..Default::default()
    });
    refuse(
        &se3::Program {
            regions: vec![child, parent],
        },
        "Unsupported",
        "element type",
    );
}
#[test]
fn submitted_children_keep_constraints_after_digest_sharing() {
    use mf_air::DType::*;
    use se3::Input::*;
    for op in ["cond", "switch", "call"] {
        for order in [[0, 1], [1, 0]] {
            for dtype in [I64, F32] {
                let e = variable_port(0);
                let mut limited = identity(e.clone());
                limited.rows.push(se3::Node {
                    operation: "core.scalar/sqrt@1".into(),
                    inputs: vec![Parameter(0)],
                    results: vec![e.clone()],
                    ..Default::default()
                });
                let data = scalar(dtype);
                let mut parent = identity(data.clone());
                if op == "call" {
                    for (i, k) in order.into_iter().enumerate() {
                        parent.rows.push(se3::Node {
                            operation: "core.ctrl/call@1".into(),
                            inputs: vec![if i == 0 { Parameter(0) } else { Result(0, 0) }],
                            children: vec![k],
                            results: vec![data.clone()],
                            ..Default::default()
                        });
                    }
                    parent.yields[0].1 = Result(1, 0);
                } else {
                    parent
                        .parameters
                        .push(scalar(if op == "cond" { Bool } else { I64 }));
                    parent.rows.push(se3::Node {
                        operation: format!("core.ctrl/{op}@1"),
                        inputs: vec![Parameter(1), Parameter(0)],
                        children: order.to_vec(),
                        results: vec![data],
                        ..Default::default()
                    });
                    parent.yields[0].1 = Result(0, 0);
                }
                let program = se3::Program {
                    regions: vec![limited, identity(e), parent],
                };
                let err = checked(&program).unwrap_err();
                let want = if dtype == I64 {
                    "element type"
                } else {
                    "open program"
                };
                assert_eq!(
                    (err.name, err.reason),
                    ("Unsupported", want),
                    "{op} {order:?} {dtype:?}"
                );
            }
        }
    }
}
#[test]
fn submitted_matmul_is_total_after_float_narrowing() {
    for is_var in [false, true] {
        for strict in [false, true] {
            let element = if is_var {
                s(1, &[&n(0)])
            } else {
                s(0, &[&e(1)])
            };
            let axis = t(&[&s(1, &[&n(1)]), &e(1)]);
            let x = t(&[
                &s(0, &[&t(&[&element, &e(0), &e(0)]), &t(&[&axis, &axis])]),
                &e(0),
                &e(0),
            ]);
            let token = t(&[&s(2, &[&e(0)]), &e(0), &e(0)]);
            let p = Record::encode(Tag::Parameter, &[&n(0), &x]).unwrap();
            let q = Record::encode(Tag::Parameter, &[&n(1), &token]).unwrap();
            let input = t(&[&e(1), p.digest(), &n(0)]);
            let chain = t(&[&e(1), q.digest(), &n(0)]);
            let mut operands = vec![input.as_slice(); 3];
            let mut ports = vec![x.as_slice()];
            if strict {
                operands.push(&chain);
                ports.push(&token);
            }
            let matmul = se3::meaning("core.tensor/matmul@1").unwrap();
            let sqrt = se3::meaning("core.tensor/sqrt@1").unwrap();
            let attrs = t(&[&n(0), &e(0)]);
            let m = Record::encode(
                Tag::Node,
                &[matmul.digest(), &t(&ports), &attrs, &n(0), &t(&operands)],
            )
            .unwrap();
            let y = t(&[&e(2), m.digest(), &n(0)]);
            let z = Record::encode(
                Tag::Node,
                &[sqrt.digest(), &t(&[&x]), &attrs, &n(0), &t(&[&y])],
            )
            .unwrap();
            let mut exits = vec![t(&[&x, &t(&[&e(2), z.digest(), &n(0)])])];
            if strict {
                exits.push(t(&[&token, &t(&[&e(2), m.digest(), &n(1)])]));
            }
            let r = Record::encode(
                Tag::Region,
                &[
                    &t(&ports),
                    &t(&[&n(0), &n(0)]),
                    &n(0),
                    &n(0),
                    &n(0),
                    &t(&[&t(&vec![e(0).as_slice(); exits.len()]), &n(0)]),
                    &t(&exits.iter().map(Vec::as_slice).collect::<Vec<_>>()),
                ],
            )
            .unwrap();
            let id = *r.digest();
            let bytes = se3::assemble(id, &[r, p, q, m, z, matmul.clone(), sqrt.clone()])
                .unwrap()
                .encode();
            let mut rights = se3::Approvals::default();
            rights.promises.insert(*matmul.digest());
            let check = se3::read_regions(&bytes, &[pin()], &rights).map(|a| a[&id].can_stop);
            if strict {
                let err = check.unwrap_err();
                assert_eq!((err.name, err.reason), ("OrderMismatch", "strict"));
            } else {
                assert_eq!(check, Ok(false));
            }
        }
    }
}
