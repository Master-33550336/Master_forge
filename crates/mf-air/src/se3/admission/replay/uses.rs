//! Test admission before unused rows or unselected arms can be removed.
use super::*;
use Input::{Parameter as P, Result as Y};

fn identity(p: Port, source: Input) -> Region {
    Region {
        parameters: vec![p.clone()],
        yields: vec![(p, source)],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    }
}

fn validated(kind: Tag, data: &str) -> Record {
    let b = value(kind.name(), data);
    let r = Record::encode(kind, &items(&b).skip(1).collect::<Vec<_>>()).unwrap();
    assert_eq!(r.bytes(), b);
    r
}

// The independent node recipe includes the count and one length-prefixed
// result. Keep that payload independent of the writer, even at the cap.
fn record(args: &[&str], n: usize, m: &Record, pin: Pin, rights: &Approvals) -> Result<()> {
    let [p, r, prefix, repeat, attrs, children, inputs] = args else {
        panic!("expected the node recipe")
    };
    let parameter = validated(Tag::Parameter, p);
    let root = validated(Tag::Region, r);
    let mut outputs = unhex(prefix);
    assert_eq!(outputs, (n as u64).to_le_bytes());
    outputs.extend(unhex(repeat).repeat(n));
    let node = Record::encode(
        Tag::Node,
        &[
            m.digest(),
            &outputs,
            &unhex(attrs),
            &unhex(children),
            &unhex(inputs),
        ],
    )?;
    let id = *root.digest();
    let records = [m.clone(), parameter, node, root];
    let bytes = assemble(id, &records)
        .expect("independent node digest")
        .encode();
    read_with_approvals(&bytes, &[pin], rights)?;
    Ok(())
}

pub(super) fn split(args: &[&str]) -> Result<()> {
    let [site, count, setting, key, data @ ..] = args else {
        panic!("expected a split case")
    };
    let n = count.parse().unwrap();
    let name = "core.key/rng_split@1";
    let m = meaning(name).unwrap();
    let mut rights = Approvals::default();
    rights.promises.insert(*m.digest());
    rights.keys.insert(*m.digest());
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
    if *site == "record" {
        return record(data, n, m, pin, &rights);
    }
    let key = decode::port(&value("port", key));
    let mut split = identity(key.clone(), Y(0, 0));
    split.rows.push(Node {
        operation: name.into(),
        inputs: vec![P(0)],
        results: vec![key.clone(); n],
        attributes: Attributes {
            settings: vec![Some(decode::setting(&value("setting", setting)))],
            instance: None,
        },
        ..Default::default()
    });
    let regions = match *site {
        "used" => vec![split],
        "unused" => {
            split.parameters.push(key);
            split.yields[0].1 = P(1);
            vec![split]
        }
        "untaken" => {
            let mut parent = identity(key.clone(), Y(1, 0));
            let flag = Port {
                ty: Type::Tensor(
                    Precision {
                        element: Element::Concrete(DType::Bool),
                        floor: None,
                        unit: None,
                    },
                    vec![],
                ),
                role: Role::Value,
                name: None,
            };
            parent.rows.push(Node {
                operation: "core.tensor/const@1".into(),
                results: vec![flag],
                attributes: Attributes {
                    settings: vec![Some(Setting::Literal(vec![0]))],
                    instance: None,
                },
                ..Default::default()
            });
            parent.rows.push(Node {
                operation: "core.ctrl/cond@1".into(),
                inputs: vec![Y(0, 0), P(0)],
                results: vec![key.clone()],
                children: vec![0, 1],
                ..Default::default()
            });
            vec![split, identity(key, P(0)), parent]
        }
        _ => panic!("unknown split site"),
    };
    let bytes = Program { regions }.encode(&[pin], &rights)?;
    read_with_approvals(&bytes, &[pin], &rights)?;
    Ok(())
}

pub(super) fn rotate(args: &[&str]) -> String {
    let [a, b, results @ ..] = args else {
        panic!("expected two operands")
    };
    let port = |s| decode::port(&value("port", s));
    let mut r = identity(port(a), P(0));
    r.parameters.push(port(b));
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap();
    results
        .iter()
        .map(|s| {
            let mut row = r.clone();
            row.rows.push(Node {
                operation: "core.scalar/rotate_left@1".into(),
                inputs: vec![P(0), P(1)],
                results: vec![port(s)],
                ..Default::default()
            });
            match (Program { regions: vec![row] }).encode(&[pin], &Approvals::default()) {
                Ok(_) => '1',
                Err(e) => {
                    assert!(matches!(e.name, "ShapeMismatch" | "Unsupported"), "{e:?}");
                    '0'
                }
            }
        })
        .collect()
}

// The unregistered definition never enters a program. Its scalar cast
// body is checked by the real reader, then used at the row and rights
// boundaries. The approval follows the exact canonical digest.
pub(super) fn promise(site: &str, args: &[&str]) -> Result<String> {
    let op = validated(Tag::Meaning, args[0]);
    let m = op.bytes();
    let bytes = value("exchange", args[1]);
    let body = inspect(&bytes)?;
    assert_eq!(body.root(), &digest(arg(field(m, 13), 0)));
    let summaries = regions(&body, false)?;
    let summary = &summaries[body.root()];
    let sig = decode::signature(field(m, 4));
    summary
        .choices
        .definition(&sig, &summary.boundary, field(m, 6))?;
    if site == "promise-right" {
        let mut rights = Approvals::default();
        rights.promises.insert(digest(&value("digest", args[2])));
        rights.check(
            &Table::from([((Tag::Meaning, *op.digest()), m)]),
            &summaries,
        )?;
        return Ok("accept".to_string());
    }
    let row = operation::Row {
        m,
        sig: &sig,
        settings: &[],
        children: vec![],
        body: Some(summary),
    };
    let mut choices = operation::Choices::default();
    let (_, mut stops) = row.check(
        &types(args[2]),
        &types(args[3]),
        &Boundary::default(),
        None,
        &mut choices,
    )?;
    choices.check()?;
    stops.restrict(&choices);
    Ok(u8::from(stops.any()).to_string())
}
