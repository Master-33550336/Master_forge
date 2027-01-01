use super::*;
mod subjects;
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
fn specialize(sig: &Signature, formal: &Type, dims: &[Dim]) -> Type {
    let Type::Tensor(precision, axes) = formal else {
        panic!()
    };
    assert_eq!(axes.len(), dims.len());
    let mut precision = precision.clone();
    if let Element::Variable(i) = precision.element {
        precision.element = Element::Concrete(sig.elements[i as usize].domain[0]);
    }
    let mut axes = axes.clone();
    for (axis, dim) in axes.iter_mut().zip(dims) {
        axis.dim = dim.clone();
    }
    Type::Tensor(precision, axes)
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
        .zip(&sig.operands)
        .map(|(v, formal)| {
            let OperandRule::One(p) = formal else {
                panic!()
            };
            specialize(&sig, &p.ty, &shape(v))
        })
        .collect::<Vec<_>>();
    let ResultRule::One(p) = &sig.results[0] else {
        panic!()
    };
    let outputs = [specialize(&sig, &p.ty, &shape(c["declared"]))];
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
    let mut checks = sig.bind(&inputs, &outputs, &settings, &Scope::default())?;
    let actual = table::expand(&row, &inputs, &outputs, &mut checks).map(drop);
    let products = array(c["products"]);
    let first = products
        .iter()
        .position(|x| x.parse::<u128>().unwrap() > i64::MAX as u128);
    // Paths in the pinned predicates, from the failing mul out to its
    // instruction. In bits both products overflow, so the side matters.
    let place = actual.as_ref().err().map(|e| {
        use RuleSite::{Child, Instruction};
        let expected = Error::from(Refusal {
            kind: "ProductTooLarge",
            reason: "i64",
            binder: None,
            sites: vec![],
        });
        assert_eq!(
            (e.name, e.reason, e.offset, &e.source),
            (
                expected.name,
                expected.reason,
                expected.offset,
                &expected.source
            )
        );
        let instruction = match c["base"] {
            "core.weights/bits@1" | "core.weights/digits@1" => 0,
            "core.weights/group_dequantize@1" => 1,
            "core.weights/codebook@1" => 5,
            "core.weights/codebook_scaled@1" => 6,
            _ => unreachable!(),
        };
        let Some((Instruction(i), path)) = e.place.split_last() else {
            panic!("{e:?}")
        };
        assert_eq!(*i, instruction);
        let [RuleSite::Check("mul"), path @ ..] = path else {
            panic!("{e:?}")
        };
        match (c["base"], path) {
            ("core.weights/bits@1", [Child(k @ 0..=1), Child(0), Child(0)]) => *k,
            ("core.weights/bits@1", _) => panic!("{e:?}"),
            (_, [Child(0), Child(0)]) => 0,
            (_, [Child(0), Child(0), Child(1)]) => 1,
            _ => panic!("{e:?}"),
        }
    });
    assert_eq!(place, first);
    assert_eq!(
        place.map(|i| ["first product", "second product"][i]),
        c.get("place").copied().filter(|s| *s != "null")
    );
    actual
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
    // A local-boundary row starts at step five. Supply its actual references
    // and scope, including a missing port that step six must not inspect.
    let mut sig = empty();
    sig.settings.push(SettingType::Length(0));
    sig.lengths.push(vec![Source::Setting(0)]);
    sig.operands.push(operand(&[]));
    sig.results.push(match get(c, "repeat") {
        "" | "null" => ResultRule::One(port(&[])),
        v => ResultRule::Repeat(port(&[]), expr(v)),
    });
    let scope = Scope {
        lengths: vec![Length::Open(c.get("lower").map(|v| Range {
            low: Dim::Literal(v.parse().unwrap()),
            high: None,
        }))],
        constraints: vec![],
    };
    let setting = if let Some(fixed) = c.get("fixed") {
        Dim::Literal(array(fixed)[0].parse().unwrap())
    } else {
        Dim::Length(0)
    };
    let value = sum(3, &[&Projection::default().dim(&setting, 1)?]);
    let attr = tuple(&[&tuple(&[&option(Some(&value))]), &unit(0)]);
    let m = change(&m, 5, &tuple(&[&unit(0)]));
    let settings = settings::check(&m, &sig, &attr, &[], &scope, &[], false)?;
    let row = operation::Row {
        m: &m,
        sig: &sig,
        settings: &settings,
        body: None,
        children: vec![],
    };
    let k = u64::from(get(c, "dangling_operand") == "true");
    let param = Record::parameter(0, &port(&[]))?;
    let refs = tuple(&[&tuple(&[&unit(1), param.digest(), &k.to_le_bytes()])]);
    let result = row.counts(
        items(&refs).count(),
        get(c, "declared").parse().unwrap_or(1),
    );
    let place = result.as_ref().err().map(|err| match err.place.last() {
        Some(RuleSite::Repeat) => "repeat",
        Some(RuleSite::EmitCount) => "emit",
        _ => panic!("unexpected count site {err:?}"),
    });
    assert_eq!(place, c.get("place").copied());
    if result.is_ok() {
        assert_eq!(k, 0);
    }
    result
}

fn limited(c: &Case) -> Result<()> {
    // The worked fixture's plain(a: E[N]) -> a is the published copy body.
    let zero = 0u64.to_le_bytes();
    let element = tuple(&[&tuple(&[&unit(0), &unit(1)]), &unit(0)]);
    let mut p = port(&[Dim::Length(0)]);
    let Type::Tensor(precision, _) = &mut p.ty else {
        unreachable!()
    };
    precision.element = Element::Variable(0);
    let mut projection = Projection::default();
    let ports = tuple(&[&sum(0, &[&projection.port(&p)?])]);
    let sources = tuple(&[&tuple(&[&sum(0, &[&zero, &tuple(&[&zero])])])]);
    let constraints = projection.set(&[Constraint::Divisible(Dim::Length(0), 2)])?;
    let sig = tuple(&[
        &tuple(&[&element]),
        &ports,
        &ports,
        &zero,
        &sources,
        &constraints,
        &sum(0, &[&zero]),
    ]);
    let m = change(&change(reshape(), 1, b"mf.test"), 2, b"limited");
    let m = change(&change(&m, 4, &sig), 7, &unit(0));
    let fixture = include_str!("../../../../../../../../schemas/air-se3/examples-v1.txt")
        .split_once("  definition mf.test/limited@1")
        .unwrap()
        .1
        .split_once("  body plain")
        .unwrap()
        .0;
    let inst = fixture
        .lines()
        .filter_map(|s| s.trim().split_once(' '))
        .filter(|(k, _)| matches!(*k, "need" | "gives" | "emit"))
        .map(|(k, v)| registry::test_instruction(k, v))
        .collect::<Vec<_>>();
    let m = rule(&m, &inst);
    if c["test"] == "definition" {
        assert_eq!(
            wire::limit_named("proof_steps"),
            c["limit"].parse::<u64>().unwrap()
        );
        return claims::checked_definition(&m, Some(1), &mut ProofReader::default()).map(drop);
    }
    let sig = decode::signature(field(&m, 4));
    assert_eq!(c["dtype"], "f32");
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

// Check the supplied concrete witness independently of the definition.
// Only the definition traversal below determines its first refusal.
fn changed_view(c: &Case, m: &[u8]) {
    let sig = decode::signature(field(m, 4));
    let split = c.contains_key("children");
    let plan = Plan::new(m, &sig, Some(1), split).unwrap();
    let mut bounds = Bounds::new();
    if split {
        bounds.insert(
            domain::SETTINGS,
            Span::point(c["children"].parse().unwrap()),
        );
    } else {
        for (key, name) in [(domain::INPUTS, "source"), (domain::OUTPUTS, "declared")] {
            let dims = array(c[name]);
            bounds.insert(key, Span::point(dims.len() as i128));
            for (i, x) in dims.iter().enumerate() {
                bounds.insert(key + 1 + i as u64, Span::point(x.parse().unwrap()));
            }
        }
    }
    let mut meter = Meter {
        used: 0,
        cap: wire::limit_named("proof_steps"),
    };
    let mut run = Run::new(&mut meter, &bounds, true);
    assert!(
        matches!(run.rule(&plan), Err(Stop::Check(_,e)) if (e.name,e.reason)==("DefinitionInvalid","rule"))
    );
    if split {
        let actual = run
            .operands
            .last()
            .unwrap()
            .items(&Cursor::default())
            .unwrap()
            .iter()
            .map(|x| x.fixed(&Cursor::default()).unwrap())
            .collect::<Vec<_>>();
        let expected = array(c["opened_shape"])
            .iter()
            .map(|x| x.parse::<i128>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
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
    let groups = arg(view, 1);
    let group = field(arg(groups, 1), 0);
    let digit = field(arg(group, 1), 0);
    let digit = sum(27, &[arg(digit, 0), &encoded(c["step"])]);
    let group = sum(5, &[arg(group, 0), &change(arg(group, 1), 0, &digit)]);
    let groups = sum(5, &[arg(groups, 0), &change(arg(groups, 1), 0, &group)]);
    let changed = sum(0, &[arg(view, 0), &groups]);
    let emit = sum(4, &[arg(emit, 0), &change(arguments, 0, &changed)]);
    let t = change(t, 1, &change(instructions, last, &emit));
    let mut m = change(&m, 6, &sum(3, &[&t]));
    if c.contains_key("place") {
        changed_view(c, &m);
    }
    if c.contains_key("bad") {
        m = change(&m, 16, &tuple(&[]));
        m = change(&m, 8, &change(field(&m, 8), 1, &[1]));
    }
    let result = claims::definition(&m).map(drop);
    if let Some(expected) = c.get("place") {
        let err = result.as_ref().unwrap_err();
        let actual = match err.place.as_slice() {
            [RuleSite::Check("view bound"), RuleSite::View(0), ..] => "view",
            _ => panic!("unexpected definition site {err:?}"),
        };
        assert_eq!(actual, *expected);
        let inst = items(field(arg(field(&m, 6), 0), 1)).last().unwrap();
        let view = field(arg(inst, 1), 0);
        assert_eq!(err.offset, view.as_ptr() as usize - m.as_ptr() as usize);
    }
    result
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

fn bad_view(c: &Case) -> Vec<u8> {
    assert_eq!(array(c["source"]), ["2"]);
    let step = arg_text(c["step"]);
    let emit = registry::test_instruction(
        "emit",
        &format!(
            "none [view(0, list(list(digit), [list(digit, [digit(int({}), {})])]))]",
            c["extent"], step
        ),
    );
    rule(&stride(2, 1), &[sum(2, &[&unit(3)]), emit])
}
fn malformed_slot(c: &Case, m: &[u8]) -> Vec<u8> {
    let mut inst = array(get(c, "lets"))
        .into_iter()
        .map(|v| sum(0, &[&encoded(v)]))
        .collect::<Vec<_>>();
    inst.push(sum(0, &[&encoded(c["expr"])]));
    inst.extend(items(field(arg(field(m, 6), 0), 1)).map(<[u8]>::to_vec));
    rule(m, &inst)
}
fn row(c: &Case) -> Result<()> {
    match c["step"] {
        "1" => subjects::open_use(c),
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
        "first-slot" | "slot" => claims::definition(&malformed_slot(c, reshape())).map(drop),
        "uncounted-local" => {
            let m = stride(2, 2);
            let inst = registry::test_instruction(
                "emit",
                "none [view(0, list(list(digit), [list(digit, [digit(int(2), local(0))])]))]",
            );
            let m = rule(&m, &[sum(2, &[&unit(3)]), inst]);
            claims::definition(&m).map(drop)
        }
        "first-missing" => subjects::missing(reshape(), &mut ProofReader::default()),
        "first-view" => claims::definition(&bad_view(c)).map(drop),
        "first-surplus" => Err(refusal(&changed_builtin(), false, true).0),
        "first-dependencies" => claims::definition(&change(reshape(), 16, &tuple(&[]))).map(drop),
        "fixed-dependencies" | "fixed-body-row" | "fixed-missing-digest" => subjects::body(c),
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
fn surplus_with_view(c: &Case) -> Result<()> {
    let (bytes, _) = exchange_for(&changed_builtin(), false, false);
    let mut exchange = inspect(&bytes)?;
    let m = bad_view(c);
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
    if c["id"] == "cache-earlier" {
        return answer(subjects::cache_earlier(c, all));
    }
    let Some(order) = c.get("order") else {
        return answer(local(c));
    };
    match array(order).as_slice() {
        ["first-missing", "first-slot"] => answer(subjects::missing(
            &malformed_slot(&all["first-slot"], reshape()),
            &mut ProofReader::default(),
        )),
        ["first-surplus", "first-view"] => answer(surplus_with_view(&all["first-view"])),
        ["first-slot", "first-view"] => {
            let m = malformed_slot(&all["first-slot"], &bad_view(&all["first-view"]));
            // Both defects give the same name and reason. Zero proof
            // budget distinguishes a slot error from entry into proof.
            let mut reader = ProofReader::default();
            reader.set_budget(Some(0));
            answer(claims::checked_definition(&m, Some(1), &mut reader))
        }
        ["first-view", "first-dependencies"] => answer(claims::definition(&change(
            &bad_view(&all["first-view"]),
            16,
            &tuple(&[]),
        ))),
        // An isolated row meter and direct rights cannot be submitted
        // in an exchange. Exercise those local checks in phase order.
        ["first-view", "first-row"] | ["first-row", "first-rights"] => {
            answer(subjects::ordered(c, all))
        }
        _ => panic!("bad order {order}"),
    }
}
