//! Replay isolated check inputs at the stage reached by the reader.
//! Malformed stage fixtures are test failures, never expected refusals.
use super::*;

mod uses;

fn unhex(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn value(kind: &str, hex: &str) -> Vec<u8> {
    let bytes = unhex(hex);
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
    if site == "writer" {
        let port = |d| {
            let mut p = vector(3, 1);
            let Type::Tensor(_, axes) = &mut p.ty else {
                unreachable!()
            };
            axes[0].dim = d;
            p
        };
        let axis = if args[0] == "1" {
            Dim::Add(Box::new(Dim::Literal(1)), Box::new(Dim::Literal(2)))
        } else {
            Dim::Literal(3)
        };
        regions.push(identity(port(axis)));
        regions.push(identity(vector(3, args[1].parse().unwrap())));
        let v = vector(3, 1);
        root = identity(v.clone());
        root.parameters
            .extend([port(Dim::Length(0)), port(Dim::Length(1)), flag]);
        root.scope.lengths = vec![Length::Open(None); 2];
        for n in 0..args[2].parse().unwrap() {
            root.scope
                .constraints
                .push(Constraint::Equal(Dim::Length(n), Dim::Length(1 - n)));
        }
        root.rows.push(Node {
            operation: "core.tensor/sub@1".into(),
            inputs: vec![P(0); args[3].parse().unwrap()],
            results: vec![v.clone()],
            ..Default::default()
        });
        root.rows.push(Node {
            operation: "core.ctrl/cond@1".into(),
            inputs: vec![P(3), Y(0, 0)],
            children: vec![0, 1],
            results: vec![v],
            ..Default::default()
        });
        root.yields[0].1 = Y(1, 0);
    } else if site == "writer-rows" {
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

fn rebuild(g: &Exchange<'_>) -> Vec<Record> {
    g.entries
        .iter()
        .map(|(&(tag, id), b)| {
            let fields = items(b).skip(1).collect::<Vec<_>>();
            let r = Record::encode(tag, &fields).unwrap();
            assert_eq!(id, *r.digest());
            r
        })
        .collect()
}

// Re-encode the observer definition and all callers. Only the view
// computation is under test here. No operation is added to the lock.
fn observer(args: &[&str]) -> Result<()> {
    let data = value("exchange", args[0]);
    let g = inspect(&data)?;
    let records = rebuild(&g);
    let m = records
        .iter()
        .find(|r| r.tag() == Tag::Meaning && field(r.bytes(), 2) == b"observe_copy")
        .unwrap();
    assert_eq!(tag(field(m.bytes(), 9)), 1);
    let built = assemble(*g.root(), &records)?;
    assert_eq!(built.encode(), data);
    assert_eq!(built.view()?, digest(&value("digest", args[1])));
    Ok(())
}

// Rebuild only a definition's body and let the reader establish its Key
// usage. Approvals apply to the original meaning, including its real ID.
fn rights(args: &[&str]) -> Result<()> {
    let data = [value("exchange", args[0]), value("exchange", args[1])];
    let mut entries = Table::new();
    let mut checked = BTreeMap::new();
    let mut rights = Approvals::default();
    let mut ids = Vec::new();
    for (i, bytes) in data.iter().enumerate() {
        let g = inspect(bytes)?;
        let (id, m) = records(&g.entries, Tag::Meaning)
            .find(|(_, m)| field(m, 1) == b"mf.test")
            .unwrap();
        let root = digest(arg(field(m, 13), 0));
        let body = rebuild(&g);
        let body = assemble(root, &body)?;
        let summaries = regions(&body, false)?;
        assert_eq!(summaries[&root].key_ops, i == 1);
        checked.extend(summaries);
        ids.push(id);
        entries.insert((Tag::Meaning, id), m);
        if args[i + 2] == "1" {
            if i == 0 {
                rights.promises.insert(id);
            } else {
                rights.keys.insert(id);
            }
        }
    }
    match args[4] {
        "1" => assert!(ids[0] < ids[1]),
        "0" => assert!(ids[1] < ids[0]),
        _ => panic!("expected the promise order"),
    }
    rights.check(&entries, &checked)
}

fn wrapper(args: &[&str]) -> Result<()> {
    let root = digest(&value("digest", args[1]));
    let fold = meaning("core.key/fold_in@1").unwrap();
    let mut records = vec![
        fold.clone(),
        meaning("core.key/key_open@1").unwrap().clone(),
        meaning("core.ctrl/call@1").unwrap().clone(),
    ];
    for raw in &args[2..] {
        let (kind, data) = raw.split_once('=').unwrap();
        let tag = match kind {
            "parameter" => Tag::Parameter,
            "node" => Tag::Node,
            "region" => Tag::Region,
            _ => panic!("invalid input record"),
        };
        let b = value(kind, data);
        let record = Record::encode(tag, &items(&b).skip(1).collect::<Vec<_>>())?;
        assert_eq!(b, record.bytes());
        records.push(record);
    }
    let bytes = assemble(root, &records)?.encode();
    let mut rights = Approvals::default();
    rights.promises.insert(*fold.digest());
    if args[0] == "1" {
        rights.keys.insert(*fold.digest());
    }
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
    read_with_approvals(&bytes, &[pin], &rights)?;
    Ok(())
}

fn axes_list(args: &[&str]) {
    use crate::{AirBuilder, Dim, Op, Type, registry};
    let mask: u64 = args[0].parse().unwrap();
    let setting = decode::setting(&value("setting", args[1]));
    let axes: Vec<_> = (0..64).filter(|i| mask & (1u64 << i) != 0).collect();
    assert_eq!(setting, Setting::Axes(axes));
    // The legacy reduction has only one u32 mask. A wider list is
    // checked above as a typed setting, without truncating the mask.
    let Ok(word) = u32::try_from(mask) else {
        return;
    };
    let mut builder = AirBuilder::new();
    let x = builder.op(
        Op::builtin("input", Type::f32(vec![Dim::Lit(2); 8]), 0),
        &[],
    );
    let def = registry::lookup("reduce_max", 1).unwrap().clone();
    let shape = vec![Dim::Lit(2); 8 - word.count_ones() as usize];
    let y = builder.op(Op::new(def, Type::f32(shape), [word, 0]), &[x]);
    let root = builder.region(&[], &[y]);
    let converted = Program::from_inventory(&builder, root, &[External::Input(0)]).unwrap();
    let row = converted.regions.last().unwrap().rows.last().unwrap();
    assert_eq!(row.attributes.settings, [Some(setting)]);
}

fn check(site: &str, args: &[&str]) -> Result<()> {
    let scope = Scope {
        lengths: vec![Length::Open(None); 3],
        ..Default::default()
    };
    match site {
        "repeated-list" | "sorted-set" => {
            let mut data = value("u64", args[1]);
            let n = unsigned(&data);
            let mut item = unhex(args[2]);
            let size = (item.len() as u64).to_le_bytes();
            // Only the final divisor differs in the ordered constraint sets.
            let mut divisors = Vec::new();
            if site == "sorted-set" {
                divisors.extend((1..=n).map(u64::to_le_bytes));
                divisors.sort_unstable();
            }
            for i in 0..n {
                if site == "sorted-set" {
                    let offset = item.len() - 8;
                    item[offset..].copy_from_slice(&divisors[i as usize]);
                }
                data.extend_from_slice(&size);
                data.extend_from_slice(&item);
            }
            assert_eq!(Value::read(args[0], &data)?.encode(), data);
        }
        "axes-list" => axes_list(args),
        "split" => uses::split(args)?,
        "closure" => exchange::replay_closure(&value("exchange", args[0]))?,
        "counted" => {
            let sig = decode::signature(&value("signature", args[0]));
            let emit = decode::expr(&value("expr", args[1]));
            claims::body_results(&sig, 1, Some(&emit))?;
        }
        "wrapper" => wrapper(args)?,
        "definition" => {
            claims::definition(&value("meaning", args[0]))?;
        }
        "local-slot" => rules::replay_one_local(args[0].parse().unwrap())?,
        "lookup" => {
            let p = Port {
                ty: Type::Key("threefry2x32".into(), 1),
                role: Role::Value,
                name: None,
            };
            let region = Region {
                parameters: vec![p.clone()],
                yields: vec![(p, Input::Parameter(0))],
                rows: vec![Node {
                    operation: format!("{}@1", args[0]),
                    ..Default::default()
                }],
                interface: Interface {
                    observations: vec![Observation::Completion],
                    entry: vec![],
                },
                ..Default::default()
            };
            let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
            Program {
                regions: vec![region],
            }
            .encode(&[pin], &Approvals::default())?;
        }
        "reference" => region::replay_reference(
            decode::port(&value("port", args[0])),
            args[1].parse().unwrap(),
        )?,
        "result-role" => ports::check(
            &decode::port(&value("port", args[0])),
            ports::Place::Row,
            &Boundary::default(),
        )?,
        "binding" => {
            let sig = decode::signature(&value("signature", args[0]));
            sig.bind(&types(args[1]), &types(args[2]), &[], &scope)?;
        }
        "counts" | "instructions" => {
            let m = value("meaning", args[0]);
            let sig = decode::signature(field(&m, 4));
            let child = region::Summary::default();
            let n = if site == "counts" {
                args[1].parse().unwrap()
            } else {
                0
            };
            let row = operation::Row {
                m: &m,
                sig: &sig,
                children: vec![&child; n],
                settings: &[],
                body: None,
            };
            if site == "counts" {
                row.counts(args[2].parse().unwrap(), args[3].parse().unwrap())?;
            } else {
                let stop = table::expand(
                    &row,
                    &types(args[1]),
                    &types(args[2]),
                    &mut Checks::default(),
                )?;
                if let Some(bit) = args.get(3) {
                    assert_eq!(u8::from(stop), bit.parse::<u8>().unwrap());
                }
            }
        }
        "sources" => {
            let mut sig = decode::signature(field(
                meaning("core.tensor/positions@1").unwrap().bytes(),
                4,
            ));
            sig.lengths[0].truncate(args[0].parse().unwrap());
            let ResultRule::One(p) = &sig.results[0] else {
                unreachable!()
            };
            sig.bind(&[], std::slice::from_ref(&p.ty), &[], &scope)?;
        }

        "uses" => region::replay_uses(
            args[0].parse().unwrap(),
            args[1].parse().unwrap(),
            &types(args[2]),
            &types(args[3]),
        )?,
        "rights" => rights(args)?,
        "observer" => observer(args)?,
        "writer" | "writer-rows" | "writer-children" => writer_cases(site, args)?,
        "child" | "child-entry" | "child-within" | "switch" => {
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
            let mut caller = Scope::default();
            if site == "child-within" {
                caller.lengths.push(Length::Open(None));
            }
            let inputs = types(args[0]);
            let outputs = types(args[1]);
            let checks = control.check_row(
                &inputs,
                &outputs,
                &branches,
                Some(args[6].parse().unwrap()),
                &caller,
            )?;
            caller.rows()?.admit(&inputs, &outputs, &[], &checks)?;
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
            let mut choices = operation::Choices::default();
            operation::special(site, &types(args[0]), &types(args[1]), &[], &mut choices)?;
            choices.check()?;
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
        let got = if *site == "rotate" {
            uses::rotate(args)
        } else if matches!(*site, "promise-bit" | "promise-right") {
            uses::promise(site, args).unwrap_or_else(|e| format!("{}/{}", e.name, e.reason))
        } else if *site == "limit" {
            let n = unsigned(&value("u64", args[1]));
            let bound = wire::limit_named(args[0]);
            let inside = if args[0] == "minimum_delay" {
                n >= bound
            } else {
                n <= bound
            };
            u8::from(inside).to_string()
        } else {
            check(site, args).map_or_else(
                |e| format!("{}/{}", e.name, e.reason),
                |()| "accept".to_owned(),
            )
        };
        println!("{name}\t{want}\t{got}");
        mismatches += usize::from(got != *want);
        total += 1;
    }
    assert!(total > 0);
    assert_eq!(mismatches, 0, "{total} local checks");
}
