//! Replay isolated check inputs at the stage reached by the reader.
//! Malformed stage fixtures are test failures, never expected refusals.
use super::*;

fn value(kind: &str, hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(Value::read(kind, &bytes).unwrap().encode(), bytes);
    bytes
}
fn types(hex: &str) -> Vec<Type> {
    let bytes = value("region_boundary", hex);
    items(field(&bytes, 5))
        .map(|p| decode::port(p).ty)
        .collect()
}

fn writer_cases(site: &str, args: &[&str]) -> Result<()> {
    use Input::{Parameter as P, Result as Y};
    let vector = |n: i64, rank: usize| Port {
        ty: Type::Tensor(
            Precision {
                element: Element::Concrete(DType::F32),
                floor: None,
                unit: None,
            },
            vec![
                Axis {
                    dim: Dim::Literal(n),
                    role: AxisRole::None
                };
                rank
            ],
        ),
        role: Role::Value,
        name: None,
    };
    let mut flag = vector(0, 0);
    let Type::Tensor(p, _) = &mut flag.ty else {
        unreachable!()
    };
    p.element = Element::Concrete(DType::Bool);
    let v = vector(1, 1);
    let identity = |port: Port| Region {
        parameters: vec![port.clone()],
        yields: vec![(port, P(0))],
        interface: Interface {
            observations: vec![Observation::Completion],
            entry: vec![],
        },
        ..Default::default()
    };
    let mut root = identity(v.clone());
    let mut regions = vec![];
    if site == "writer-rows" {
        for (rank, n) in [(args[0].parse().unwrap(), 2), (1, args[1].parse().unwrap())] {
            root.rows.push(Node {
                operation: "core.tensor/sub@1".into(),
                inputs: vec![P(0); n],
                results: vec![vector(1, rank)],
                ..Default::default()
            });
        }
    } else {
        let mut first = identity(v.clone());
        first.rows.push(Node {
            operation: "core.tensor/roll@1".into(),
            inputs: vec![P(0)],
            results: vec![v.clone()],
            attributes: Attributes {
                settings: vec![
                    Some(Setting::Number(DType::U8, vec![args[0].parse().unwrap()])),
                    Some(Setting::Number(DType::I32, 1_i32.to_le_bytes().to_vec())),
                ],
                instance: None,
            },
            ..Default::default()
        });
        regions.push(first);
        regions.push(identity(vector(args[1].parse().unwrap(), 1)));
        root.rows.push(Node {
            operation: "core.tensor/const@1".into(),
            results: vec![flag],
            attributes: Attributes {
                settings: vec![Some(Setting::Literal(vec![1]))],
                instance: None,
            },
            ..Default::default()
        });
        root.rows.push(Node {
            operation: "core.ctrl/cond@1".into(),
            inputs: vec![Y(0, 0), P(0)][..args[2].parse::<usize>().unwrap()].to_vec(),
            children: vec![0, 1],
            results: vec![v],
            ..Default::default()
        });
    }
    regions.push(root);
    let mut rights = Approvals::default();
    rights
        .promises
        .insert(*meaning("core.tensor/roll@1").unwrap().digest());
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
    Program { regions }.encode(&[pin], &rights)?;
    Ok(())
}

fn check(site: &str, args: &[&str]) -> Result<()> {
    let scope = Scope {
        lengths: vec![Length::Open(None); 3],
        ..Default::default()
    };
    match site {
        "writer-rows" | "writer-children" => writer_cases(site, args)?,
        "child" | "child-entry" | "switch" => {
            let child = Boundary {
                parameters: types(args[2]),
                yields: types(args[3]),
                scope: decode::scope(&value("scope", args[4])),
                entry: decode::constraints(field(&value("interface", args[5]), 1)),
            };
            let (control, branches) = if site == "switch" {
                (Control::Switch, vec![child.clone(), child])
            } else {
                (Control::Call, vec![child])
            };
            control.check_row(
                &types(args[0]),
                &types(args[1]),
                &branches,
                Some(args[6].parse().unwrap()),
                &Scope::default(),
            )?;
        }
        "number" => {
            let s = decode::setting(&value("setting", args[0]));
            let Setting::Number(d, _) = &s else {
                panic!("expected a numeric setting")
            };
            if !settings::matches(&SettingType::Number(*d, None, None), &s) {
                return Err(error("SettingInvalid", "type"));
            }
        }
        "scope" => {
            let s = decode::scope(&value("scope", args[0]));
            let interface = value("interface", args[1]);
            s.validate(&decode::constraints(field(&interface, 1)))?;
        }
        "port" => {
            let p = decode::port(&value("port", args[0]));
            ports::check(
                &p,
                ports::Place::Input,
                &Boundary {
                    scope,
                    ..Default::default()
                },
            )?;
        }
        "setting" => {
            let m = value("meaning", args[0]);
            let sig = decode::signature(field(&m, 4));
            let attr = value("attributes", args[1]);
            settings::check(&m, &sig, &attr, &[], &scope, &[], false)?;
        }
        "state_read" | "state_out" | "index" | "stack" => {
            operation::special(site, &types(args[0]), &types(args[1]), &[])?;
        }
        "map" | "scan" | "while" | "arms" => {
            let mut children = vec![Boundary {
                parameters: types(args[2]),
                yields: types(args[3]),
                ..Default::default()
            }];
            let control = if matches!(site, "map" | "scan") {
                let axis = args[6].parse().unwrap();
                let n = args[5].parse().unwrap();
                if site == "map" {
                    Control::Map { sliced: n, axis }
                } else {
                    Control::Scan {
                        carries: args[4].parse().unwrap(),
                        sequences: n,
                        axis,
                        reverse: false,
                    }
                }
            } else {
                children.push(Boundary {
                    parameters: types(args[4]),
                    yields: types(args[5]),
                    ..Default::default()
                });
                if site == "arms" {
                    Control::Cond
                } else {
                    Control::While {
                        carries: 2,
                        maximum: None,
                    }
                }
            };
            control.check_row(
                &types(args[0]),
                &types(args[1]),
                &children,
                None,
                &Scope::default(),
            )?;
        }
        _ => panic!("unknown check site {site}"),
    }
    Ok(())
}

#[test]
fn local_corpus() {
    if std::env::var_os("MF_LOCAL_CORPUS").is_none() {
        return;
    }
    let mut total = 0;
    let mut mismatches = 0;
    for line in std::io::stdin().lines() {
        let line = line.unwrap();
        let [name, "local", site, want, args @ ..] = &*line.split('\t').collect::<Vec<_>>() else {
            panic!("malformed test line")
        };
        let got = check(site, args).map_or_else(
            |e| format!("{}/{}", e.name, e.reason),
            |()| "accept".to_owned(),
        );
        println!("{name}\t{want}\t{got}");
        mismatches += usize::from(got != *want);
        total += 1;
    }
    assert!(total > 0);
    assert_eq!(mismatches, 0, "{total} local checks");
}
