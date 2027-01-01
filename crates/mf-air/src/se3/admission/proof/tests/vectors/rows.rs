use super::*;
use boundary::{Projection, list, option};
use claims::{
    field_changed as change,
    registration::{changed_builtin, exchange_for, refusal, view as stride},
};

fn shape(s: &str) -> Vec<Dim> {
    array(s)
        .into_iter()
        .map(|x| Dim::Literal(x.parse().unwrap()))
        .collect()
}
fn weights(c: &Case) -> Result<()> {
    let record = meaning(c["base"]).unwrap();
    assert_eq!(
        blake3::Hash::from(*record.digest()).to_hex().as_str(),
        &c["meaning"][2..]
    );
    let m = record.bytes();
    let sig = decode::signature(field(m, 4));
    let settings = array(c["settings"])
        .into_iter()
        .map(|v| match v {
            "false" => Some(Setting::Number(DType::Bool, vec![0])),
            _ => unsigned_setting(v.parse().unwrap()),
        })
        .collect::<Vec<_>>();
    let inputs = array(c["operands"])
        .iter()
        .map(|v| tensor(&shape(v)))
        .collect::<Vec<_>>();
    let outputs = [tensor(&shape(c["declared"]))];
    let row = operation::Row {
        m,
        sig: &sig,
        settings: &settings,
        body: None,
        children: vec![],
    };
    let mut reader = ProofReader::default();
    reader.set_budget(Some(0));
    check(m, &sig, Some(1), &mut reader)?;
    table::expand(&row, &inputs, &outputs, &mut Checks::default()).map(drop)
}
fn split(c: &Case) -> Result<()> {
    let m = meaning("core.key/rng_split@1").unwrap().bytes();
    let sig = claims::definition(m)?;
    let raw = c["requested"].parse::<u64>().unwrap().to_le_bytes();
    let number = sum(0, &[&tuple(&[&boundary::dtype(DType::U64), &raw])]);
    let attr = tuple(&[&tuple(&[&option(Some(&number))]), &unit(0)]);
    if c["step"] == "3" {
        return settings::check(m, &sig, &attr, &[], &Scope::default(), &[], false).map(drop);
    }
    let settings = [unsigned_setting(c["requested"].parse().unwrap())];
    let row = operation::Row {
        m,
        sig: &sig,
        settings: &settings,
        body: None,
        children: vec![],
    };
    row.counts(1, c["declared"].parse().unwrap())
}

fn rule(m: &[u8], inst: &[Vec<u8>]) -> Vec<u8> {
    let t = tuple(&[&1u64.to_le_bytes(), &list(inst)]);
    change(m, 6, &sum(3, &[&t]))
}
fn reshape() -> &'static [u8] {
    meaning("core.tensor/reshape@1").unwrap().bytes()
}
fn count_row(c: &Case) -> Result<()> {
    let e = c
        .get("emit_count")
        .filter(|s| **s != "null")
        .map(|s| encoded(s));
    let m = rule(reshape(), &[sum(4, &[&option(e.as_deref()), &tuple(&[])])]);
    let mut sig = empty();
    sig.results.push(match get(c, "repeat") {
        "" | "null" => ResultRule::One(port(&[])),
        v => ResultRule::Repeat(port(&[]), expr(v)),
    });
    let setting = if let Some(fixed) = c.get("fixed") {
        Dim::Literal(array(fixed)[0].parse().unwrap())
    } else {
        Dim::Length(0)
    };
    let settings = [Some(Setting::Length(setting))];
    let row = operation::Row {
        m: &m,
        sig: &sig,
        settings: &settings,
        body: None,
        children: vec![],
    };
    row.counts(0, get(c, "declared").parse().unwrap_or(1))
}

fn limited(c: &Case) -> Result<()> {
    let mut sig = empty();
    sig.elements.push(ElementVariable {
        domain: vec![DType::F64, DType::F32],
        unit_class: None,
    });
    sig.lengths.push(vec![Source::Operand {
        port: 0,
        path: vec![0],
    }]);
    sig.operands.push(operand(&[Dim::Length(0)]));
    sig.results.push(ResultRule::One(port(&[Dim::Length(0)])));
    sig.constraints
        .push(Constraint::Divisible(Dim::Length(0), 2));
    let m = rule(
        reshape(),
        &[
            registry::test_instruction(
                "need",
                "equal(at(shape(0), int(0)), int(6)) else AxisMissing",
            ),
            registry::test_instruction("gives", "shape(0)"),
            registry::test_instruction(
                "emit",
                "none [view(0, list(list(digit), [list(digit, [digit(at(shape(0), int(0)), int(1))])]))]",
            ),
        ],
    );
    if c["test"] == "definition" {
        return check(&m, &sig, Some(1), &mut ProofReader::default());
    }
    let inputs = [tensor(&shape(array(c["operands"])[0]))];
    let outputs = [tensor(&shape(c["declared"]))];
    let mut checks = sig.bind(&inputs, &outputs, &[], &Scope::default())?;
    let row = operation::Row {
        m: &m,
        sig: &sig,
        settings: &[],
        body: None,
        children: vec![],
    };
    table::expand(&row, &inputs, &outputs, &mut checks).map(drop)
}

fn published(c: &Case) -> Result<()> {
    let m = change(meaning(c["base"]).unwrap().bytes(), 1, b"example");
    if c["reuse"] == "true" {
        let mut r = ProofReader::default();
        r.set_budget(Some(0));
        return claims::checked_definition(&m, Some(1), &mut r).map(drop);
    }
    let t = arg(field(&m, 6), 0);
    let instructions = field(t, 1);
    let last = items(instructions).count() - 1;
    let emit = field(instructions, last);
    let arguments = arg(emit, 1);
    let view = field(arguments, 0);
    let groups =
        registry::test_expression("list(list(digit),[list(digit,[digit(int(2),int(2))])])");
    let changed = sum(0, &[arg(view, 0), &groups]);
    let emit = sum(4, &[arg(emit, 0), &change(arguments, 0, &changed)]);
    let t = change(t, 1, &change(instructions, last, &emit));
    let mut m = change(&m, 6, &sum(3, &[&t]));
    if c.contains_key("bad") {
        m = change(&m, 16, &tuple(&[]));
        m = change(&m, 8, &change(field(&m, 8), 1, &[1]));
    }
    claims::definition(&m).map(drop)
}

fn token(name: &str) -> Port {
    let mut p = port(&[]);
    match name {
        "strict" => p.ty = Type::Token(Channel::Strict),
        "named(log)" => p.ty = Type::Token(Channel::Named("log".into())),
        "data" => (),
        _ => panic!("{name}"),
    }
    p
}

fn fixed(c: &Case) -> Result<()> {
    let mut sig = empty();
    sig.results = array(c["signature"])
        .into_iter()
        .map(|t| ResultRule::One(token(t)))
        .collect();
    let ys = array(c["yields"])
        .into_iter()
        .map(token)
        .collect::<Vec<_>>();
    let bytes = Projection::default().ports(&ys)?;
    body_results(&sig, body_data_count(items(&bytes)), None)?;
    if c["id"] == "region-strict" {
        return missing_strict(ys);
    }
    if c["id"] == "region-token" {
        let mut region = Region {
            parameters: ys.clone(),
            yields: ys
                .iter()
                .enumerate()
                .map(|(i, p)| (p.clone(), Input::Parameter(i)))
                .collect(),
            interface: Interface {
                observations: vec![Observation::Completion; ys.len()],
                entry: vec![],
            },
            ..Region::default()
        };
        region.parameters.push(token("named(log)"));
        let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
        Program {
            regions: vec![region],
        }
        .encode(&[pin], &Approvals::default())?;
    }
    Ok(())
}

// Submit the integer add without its required strict port. The named
// channel passes through once. The normal writer would repair the chain.
fn missing_strict(mut ps: Vec<Port>) -> Result<()> {
    let Type::Tensor(precision, _) = &mut ps[0].ty else {
        unreachable!()
    };
    precision.element = Element::Concrete(DType::I32);
    let add = meaning("core.scalar/add@1").unwrap();
    let mut projection = Projection::default();
    let value = projection.port(&ps[0])?;
    let channel = projection.port(&ps[1])?;
    let x = Record::parameter(0, &ps[0])?;
    let log = Record::parameter(1, &ps[1])?;
    let zero = 0u64.to_le_bytes();
    let parameter = |p: &Record| tuple(&[&unit(1), p.digest(), &zero]);
    let input = parameter(&x);
    let node = Record::encode(
        Tag::Node,
        &[
            add.digest(),
            &tuple(&[&value]),
            &tuple(&[&zero, &unit(0)]),
            &zero,
            &tuple(&[&input, &input]),
        ],
    )?;
    let result = tuple(&[&unit(2), node.digest(), &zero]);
    let ys = tuple(&[
        &tuple(&[&value, &result]),
        &tuple(&[&channel, &parameter(&log)]),
    ]);
    let r = Record::encode(
        Tag::Region,
        &[
            &projection.ports(&ps)?,
            &tuple(&[&zero, &zero]),
            &zero,
            &zero,
            &zero,
            &tuple(&[&tuple(&[&unit(0), &unit(0)]), &zero]),
            &ys,
        ],
    )?;
    let entries = [add.clone(), node, x, log, r.clone()];
    let bytes = assemble(*r.digest(), &entries)?.encode();
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
    read_regions(&bytes, &[pin], &Approvals::default()).map(drop)
}

fn malformed_slot(c: &Case) -> Vec<u8> {
    let mut inst = array(get(c, "lets"))
        .into_iter()
        .map(|v| sum(0, &[&encoded(v)]))
        .collect::<Vec<_>>();
    inst.push(sum(0, &[&encoded(c["expr"])]));
    let m = stride(2, 2);
    inst.extend(items(field(arg(field(&m, 6), 0), 1)).map(<[u8]>::to_vec));
    rule(&m, &inst)
}
fn row(c: &Case) -> Result<()> {
    match c["step"] {
        "1" => Err(refusal(&changed_builtin(), false, false).0),
        "3" | "5" if c.contains_key("requested") => split(c),
        "5" if c.contains_key("lengths") => count_row(c),
        "5" => table::arity(&expr(c["repeat"]), &[]).map(drop),
        "11" if c.contains_key("expr") => table::test_expression(&expr(c["expr"])),
        "11" if c.contains_key("groups") => {
            let groups = array(c["groups"])
                .into_iter()
                .map(|g| {
                    array(g)
                        .into_iter()
                        .map(|d| {
                            let pair = array(d);
                            (pair[0].parse().unwrap(), pair[1].parse().unwrap())
                        })
                        .collect()
                })
                .collect();
            table::test_view(groups, &shape(c["source"]))
        }
        "11" if c.contains_key("meaning") => weights(c),
        "11" if get(c, "base") == "mf.test/limited@1" => limited(c),
        "11" if c.contains_key("constraint") => {
            let mut sig = empty();
            sig.settings.push(SettingType::Length(0));
            sig.lengths.push(vec![Source::Setting(0)]);
            sig.constraints.push(cases::condition(c["constraint"]));
            let settings = [Some(Setting::Length(shape(c["fixed"])[0].clone()))];
            sig.bind(&[], &[], &settings, &Scope::default())?;
            Ok(())
        }
        _ => panic!("unknown row {}", c["id"]),
    }
}

fn local(c: &Case) -> Result<()> {
    let id = c["id"];
    match id {
        "first-row" => table::test_visits(c["rule_visits"].parse().unwrap()),
        "first-rights" => {
            let m = change(meaning(c["base"]).unwrap().bytes(), 1, b"example");
            let d = *Record::encode(Tag::Meaning, &items(&m).skip(1).collect::<Vec<_>>())?.digest();
            let body = digest(arg(field(&m, 13), 0));
            let mut rights = Approvals::default();
            rights.promises.insert(d);
            rights.check(
                &Table::from([((Tag::Meaning, d), m.as_slice())]),
                &BTreeMap::from([(body, region::Summary::default())]),
            )
        }
        "first-slot" | "slot" => claims::definition(&malformed_slot(c)).map(drop),
        "uncounted-local" => {
            let m = stride(2, 2);
            let inst = registry::test_instruction(
                "emit",
                "none [view(0, list(list(digit), [list(digit, [digit(int(2), local(0))])]))]",
            );
            let m = rule(&m, &[sum(2, &[&unit(3)]), inst]);
            claims::definition(&m).map(drop)
        }
        "first-missing" | "cache-earlier" => Err(refusal(&stride(2, 2), false, true).0),
        "first-view" => claims::definition(&stride(2, 2)).map(drop),
        "first-surplus" => Err(refusal(&changed_builtin(), false, true).0),
        "first-dependencies" => claims::definition(&change(reshape(), 16, &tuple(&[]))).map(drop),
        "fixed-dependencies" | "fixed-body-row" | "fixed-missing-digest" => {
            let sig = field(reshape(), 4);
            let one = field(field(sig, 2), 0);
            let mut m = change(reshape(), 4, &change(sig, 2, &tuple(&[one, one])));
            if id == "fixed-dependencies" {
                m = change(&m, 16, &tuple(&[]));
            }
            if id == "fixed-missing-digest" {
                return Err(refusal(&m, false, true).0);
            }
            claims::checked_definition(&m, Some(1), &mut ProofReader::default()).map(drop)
        }
        "reshape-rename" | "reshape-changed" | "rng_split-rename" | "rng_split-changed" => {
            published(c)
        }
        "empty-shape" | "need-false" => {
            let mut sig = empty();
            sig.operands.push(operand(&shape(c["source"])));
            let mut p = plan(&sig);
            if let Some(v) = c.get("need") {
                p.instructions.push(Instruction::Need(expr(v)))
            }
            prove(&p)
        }
        "port-product" => Ok(Scope::default().check_shape(&shape(c["source"]))?),
        "empty-range" => {
            let a = shape(array(c["bounds"])[0]);
            let scope = Scope {
                lengths: vec![Length::Open(Some(Range {
                    low: a[0].clone(),
                    high: Some(a[1].clone()),
                }))],
                constraints: vec![],
            };
            Ok(scope.validate(&[])?)
        }
        "limited" => limited(c),
        "empty-binders" => {
            let sig = field(reshape(), 4);
            let var = change(field(field(sig, 0), 0), 0, &tuple(&[]));
            claims::definition(&change(reshape(), 4, &change(sig, 0, &tuple(&[&var])))).map(drop)
        }
        _ if c.contains_key("signature") => fixed(c),
        _ if c["test"] == "row" => row(c),
        _ => panic!("{id}"),
    }
}
fn surplus_with_view() -> Result<()> {
    let (bytes, _) = exchange_for(&changed_builtin(), false, false);
    let mut exchange = inspect(&bytes)?;
    let m = stride(2, 2);
    let record = Record::encode(Tag::Meaning, &items(&m).skip(1).collect::<Vec<_>>())?;
    let body = digest(arg(field(&m, 13), 0));
    exchange.entries.extend(assemble(body, &[])?.entries);
    exchange
        .entries
        .insert((Tag::Meaning, *record.digest()), &m);
    let pin = Pin::new(PROFILE, Some(*schema()), Codec::Se3)?;
    read_regions(&exchange.encode(), &[pin], &Approvals::default()).map(drop)
}

pub(super) fn run(c: &Case, all: &Cases) -> String {
    let Some(order) = c.get("order") else {
        return answer(local(c));
    };
    match array(order).as_slice() {
        ["first-missing", "first-slot"] => answer::<()>(Err(refusal(
            &malformed_slot(&all["first-slot"]),
            false,
            true,
        )
        .0)),
        ["first-surplus", "first-view"] => answer(surplus_with_view()),
        ["first-slot", "first-view"] => {
            answer(claims::definition(&malformed_slot(&all["first-slot"])))
        }
        ["first-view", "first-dependencies"] => {
            answer(claims::definition(&change(&stride(2, 2), 16, &tuple(&[]))))
        }
        // An isolated row meter and direct rights cannot be submitted
        // in an exchange. Exercise those local checks in phase order.
        [first, second] => answer(local(&all[*first]).and_then(|_| local(&all[*second]))),
        _ => panic!("bad order {order}"),
    }
}
