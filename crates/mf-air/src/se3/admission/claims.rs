use super::*;
/// Each occurrence must be a different binder. Repeating one tensor with
/// a dimension twice is enough to disprove that property.
pub(in crate::se3) fn total(
    sig: &Signature,
    deterministic_and_pure: bool,
    all_promised: bool,
) -> bool {
    if !deterministic_and_pure
        || !all_promised
        || !sig.settings.is_empty()
        || sig.children != ChildRule::Exactly(0)
        || !sig.constraints.is_empty()
        || sig
            .lengths
            .iter()
            .flatten()
            .any(|x| matches!(x, Source::Fresh(_)))
    {
        return false;
    }
    let mut seen = BTreeSet::new();
    let mut once = |p: &Port| {
        let mut stack = vec![&p.ty];
        while let Some(t) = stack.pop() {
            match t {
                Type::Tensor(_, axes) => {
                    for axis in axes {
                        let Dim::Length(i) = axis.dim else {
                            return false;
                        };
                        if !seen.insert(i) {
                            return false;
                        }
                    }
                }
                Type::State(t) | Type::Set(t) | Type::Distribution(t) => stack.push(t),
                Type::Tuple(v) => stack.extend(v),
                Type::Shaped(_) => return false,
                _ => (),
            }
        }
        true
    };
    if !sig
        .operands
        .iter()
        .all(|x| matches!(x,OperandRule::One(p) if once(p)))
    {
        return false;
    }
    for result in &sig.results {
        match result {
            ResultRule::One(p) if once(p) => (),
            ResultRule::Repeat(p, e) => {
                let Ok(n) = super::table::arity(e, &[]) else {
                    return false;
                };
                if !once(p) || (n > 1 && !once(p)) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}
fn invalid(reason: &'static str) -> Error {
    error("DefinitionInvalid", reason)
}
fn binders(sig: &Signature) -> Result<()> {
    let mut classes = BTreeSet::new();
    for var in &sig.elements {
        if var.domain.is_empty()
            || !var
                .domain
                .windows(2)
                .all(|p| boundary::dtype(p[0]) < boundary::dtype(p[1]))
        {
            return Err(invalid("binders"));
        }
        if let Some(k) = var.unit_class
            && k > classes.len() as u64
        {
            return Err(invalid("binders"));
        }
        if let Some(k) = var.unit_class {
            classes.insert(k);
        }
    }
    let mut variables = BTreeSet::new();
    for p in sig
        .operands
        .iter()
        .filter_map(|x| match x {
            OperandRule::One(p) => Some(p),
            _ => None,
        })
        .chain(sig.results.iter().filter_map(|r| match r {
            ResultRule::One(p) | ResultRule::Repeat(p, _) => Some(p),
            _ => None,
        }))
    {
        let mut stack = vec![&p.ty];
        while let Some(t) = stack.pop() {
            match t {
                Type::Tensor(p, _) | Type::Shaped(p) => {
                    if let Element::Variable(k) = p.element {
                        if k > variables.len() as u64 {
                            return Err(invalid("binders"));
                        }
                        variables.insert(k);
                    }
                }
                Type::State(t) | Type::Set(t) | Type::Distribution(t) => stack.push(t),
                Type::Tuple(parts) => stack.extend(parts.iter().rev()),
                _ => (),
            }
        }
    }
    if variables.len() != sig.elements.len() {
        return Err(invalid("binders"));
    }
    Ok(())
}
fn source_error(k: usize, sites: &[Source], reason: &'static str) -> Error {
    Refusal {
        kind: "ShapeMismatch",
        reason,
        binder: Some(k as u64),
        sites: sites.to_vec(),
    }
    .into()
}
fn check_sources(sig: &Signature, registered: Option<&[u8]>) -> Result<()> {
    // Decode the stored signature only if this use needs a computation.
    // A caller cannot register a producer by supplying its own declaration.
    let registered_lengths = registered
        .filter(|_| {
            sig.lengths
                .iter()
                .flatten()
                .any(|s| matches!(s, Source::Fresh(_)))
        })
        .map(|m| decode::signature(field(m, 4)).lengths);
    for (k, sources) in sig.lengths.iter().enumerate() {
        if sources.is_empty() {
            return Err(source_error(k, sources, "unbound length"));
        }
        for source in sources {
            let found = match source {
                Source::Operand { port, path } => {
                    matches!(sig.operands.get(*port as usize),Some(OperandRule::One(p)) if p.ty.axis(path)==Ok(&Dim::Length(k as u64)))
                }
                Source::Result { port, path } => {
                    matches!(sig.results.get(*port as usize),Some(ResultRule::One(p)|ResultRule::Repeat(p,_)) if p.ty.axis(path)==Ok(&Dim::Length(k as u64)))
                }
                Source::Setting(i) => {
                    sig.settings.get(*i as usize) == Some(&SettingType::Length(k as u64))
                }
                Source::Fresh(_) => registered_lengths
                    .as_ref()
                    .and_then(|lengths| lengths.get(k))
                    .is_some_and(|sites| sites.as_slice() == std::slice::from_ref(source)),
            };
            if !found {
                return Err(source_error(k, sources, "unbound length"));
            }
        }
    }
    if let Some((k, sites)) = sig.lengths.iter().enumerate().find(|(_, v)| v.len() > 1) {
        return Err(source_error(k, sites, "multiple length sources"));
    }
    Ok(())
}
pub(super) fn definition(m: &[u8]) -> Result<Signature> {
    let rule = field(m, 6);
    let meaning_field = field(m, 13);
    let form = tag(rule);
    let name = format!(
        "{}/{}@{}",
        text(field(m, 1)),
        text(field(m, 2)),
        u32::from_le_bytes(field(m, 3).try_into().unwrap())
    );
    let sig = decode::signature(field(m, 4));
    match (form, tag(meaning_field)) {
        (0, 1) if arg(rule, 0) == name.as_bytes() && arg(meaning_field, 0) == name.as_bytes() => (),
        (1..=3, 2) if sig.children == ChildRule::Exactly(0) => (),
        (4, 4) => (),
        _ => return Err(invalid("form")),
    }
    for (i, operand) in sig.operands.iter().enumerate() {
        if matches!(operand, OperandRule::Group(_)) && (form != 0 || i + 1 != sig.operands.len()) {
            return Err(invalid("form"));
        }
    }
    for (i, r) in sig.results.iter().enumerate() {
        match r {
            ResultRule::Group(_) if form != 0 || i + 1 != sig.results.len() => {
                return Err(invalid("form"));
            }
            ResultRule::Repeat(..) if sig.results.len() != 1 => return Err(invalid("form")),
            _ => (),
        }
    }
    binders(&sig)?;
    let mut boundary = Boundary::default();
    boundary.scope.lengths = vec![Length::Open(None); sig.lengths.len()];
    boundary.scope.constraints = sig.constraints.clone();
    for (i, sources) in sig.lengths.iter().enumerate() {
        if let Some(Source::Fresh(Fresh::Builtin { range, .. })) = sources.first() {
            boundary.scope.lengths[i] = Length::Fresh(range.clone())
        }
    }
    let mut order = numbers::Order::default();
    let ports = sig
        .operands
        .iter()
        .filter_map(|r| match r {
            OperandRule::One(p) => Some(p),
            _ => None,
        })
        .chain(sig.results.iter().filter_map(|r| match r {
            ResultRule::One(p) | ResultRule::Repeat(p, _) => Some(p),
            _ => None,
        }));
    for p in ports.clone() {
        order.port(p)
    }
    for t in &sig.settings {
        if let SettingType::Length(k) = t {
            order.dim(&Dim::Length(*k))
        }
    }
    // A missing index is a port or declaration error, after defaults.
    let numbering = order.check(&boundary);
    if numbering.as_ref().is_err_and(|e| e.reason == "numbering") {
        return Err(invalid("binders"));
    }
    let defaults = items(field(m, 5)).collect::<Vec<_>>();
    if defaults.len() != sig.settings.len() {
        return Err(invalid("defaults"));
    }
    for (d, t) in defaults.into_iter().zip(&sig.settings) {
        if tag(d) == 1 && !settings::valid_default(&sig, t, &decode::setting(arg(d, 0))) {
            return Err(invalid("defaults"));
        }
    }
    for p in ports {
        ports::check(p, ports::Place::Formal, &boundary)?;
    }
    numbering?;
    let registered = meaning(&name).map(|record| record.bytes());
    check_sources(&sig, registered)?;
    boundary.scope.validate(&[])?;
    // Only built-in rules have a registration proof. Do not run a caller's
    // expressions, even to work out how many results a rule would emit.
    let registered = registered.ok_or_else(unsupported)?;
    rules::check(m, &sig, registered)?;
    let mut deps = vec![];
    let mut add = |kind, digest: &[u8]| {
        let value = tuple(&[&boundary::unit(kind), digest]);
        if !deps.contains(&value) {
            deps.push(value)
        }
    };
    if form == 4 {
        add(2, arg(rule, 0))
    }
    match tag(meaning_field) {
        2 => add(1, arg(meaning_field, 0)),
        4 => {
            add(2, arg(meaning_field, 0));
            add(2, arg(meaning_field, 1))
        }
        _ => (),
    }
    if let Some(d) = some(field(m, 15)) {
        add(2, d)
    }
    if field(m, 16) != boundary::list(&deps) {
        return Err(invalid("dependencies"));
    }
    let claims = some(field(m, 14)).map(|x| items(x).collect::<Vec<_>>());
    if let Some(bits) = &claims {
        let count = sig
            .elements
            .iter()
            .map(|v| v.domain.len())
            .try_fold(1usize, usize::checked_mul)
            .ok_or_else(|| invalid("claim"))?;
        if form == 0 || bits.len() != count || !bits.iter().any(|b| b[0] == 1) {
            return Err(invalid("claim"));
        }
    }
    let effects = field(m, 8);
    if matches!(form, 1..=3) {
        let pure = field(effects, 2) == [1] && items(field(effects, 0)).next().is_none();
        let promised = claims.is_some_and(|bits| bits.iter().all(|b| b[0] == 1));
        if (field(effects, 1) == [1]) != (form == 1 && total(&sig, pure, promised)) {
            return Err(invalid("claim"));
        }
    }
    let mut previous = None;
    for pair in items(field(m, 11)) {
        let p = (field(pair, 0)[0], field(pair, 1)[0]);
        if p.0 >= p.1 || p.1 as usize >= sig.operands.len() || previous.is_some_and(|old| old >= p)
        {
            return Err(invalid("claim"));
        }
        previous = Some(p);
    }
    if registered != m {
        return Err(if form == 3 {
            invalid("rule")
        } else {
            error("Unsupported", "operation")
        });
    }
    Ok(sig)
}

pub(super) fn body_results(sig: &Signature, n: usize, emit: Option<&Expr>) -> Result<()> {
    let rounds = emit
        .map(|e| table::known_count(e, sig))
        .transpose()?
        .flatten();
    let signature = match sig.results.as_slice() {
        [ResultRule::Repeat(_, expr)] => table::known_count(expr, sig)?,
        rules => Some(rules.len()),
    };
    if emit.is_some() {
        if n != 1 || matches!((rounds, signature), (Some(a), Some(b)) if a != b) {
            return Err(count());
        }
    } else if signature.is_some_and(|k| k != n) || signature.is_none() && n == 0 {
        return Err(count());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counted_emission_is_distinct_from_an_uncounted_repeat() {
        let ty = Type::Key("threefry2x32".into(), 1);
        let p = Port {
            ty: ty.clone(),
            role: Role::Value,
            name: None,
        };
        let sig = Signature {
            elements: vec![],
            operands: vec![],
            results: vec![ResultRule::Repeat(p, Expr::Int(2))],
            settings: vec![],
            lengths: vec![],
            constraints: vec![],
            children: ChildRule::Exactly(0),
        };
        assert_eq!(body_results(&sig, 1, None), Err(count()));
        assert_eq!(body_results(&sig, 2, None), Ok(()));
        assert_eq!(body_results(&sig, 1, Some(&Expr::Int(2))), Ok(()));
        assert_eq!(body_results(&sig, 1, Some(&Expr::Int(3))), Err(count()));
        assert_eq!(body_results(&sig, 2, Some(&Expr::Int(2))), Err(count()));
        let two = Expr::Add(Box::new(Expr::Int(1)), Box::new(Expr::Int(1)));
        assert_eq!(body_results(&sig, 1, Some(&two)), Ok(()));
        let mut explicit = sig.clone();
        let [ResultRule::Repeat(p, _)] = &sig.results[..] else {
            unreachable!()
        };
        explicit.results = vec![ResultRule::One(p.clone()); 2];
        assert_eq!(body_results(&explicit, 1, Some(&two)), Ok(()));
        assert_eq!(body_results(&explicit, 2, Some(&two)), Err(count()));
        let mut unknown = sig.clone();
        unknown
            .settings
            .push(SettingType::Number(DType::I64, Some(1), Some(3)));
        unknown.results = vec![ResultRule::Repeat(p.clone(), Expr::Setting(0))];
        assert_eq!(body_results(&unknown, 0, None), Err(count()));
    }
    #[test]
    fn repeated_length_changes_the_whole_call_claim() {
        let p = Port {
            role: Role::Value,
            name: None,
            ty: Type::Tensor(
                Precision {
                    element: Element::Concrete(DType::I64),
                    floor: None,
                    unit: None,
                },
                vec![Axis {
                    dim: Dim::Length(0),
                    role: AxisRole::None,
                }],
            ),
        };
        for (count, expected) in [
            (Expr::Int(1), true),
            (Expr::Int(2), false),
            (Expr::Int(3), false),
            (Expr::Setting(0), false),
        ] {
            let open = matches!(count, Expr::Setting(_));
            let signature = Signature {
                elements: vec![],
                operands: vec![],
                results: vec![ResultRule::Repeat(p.clone(), count)],
                settings: if open {
                    vec![SettingType::Number(DType::I64, Some(1), Some(3))]
                } else {
                    vec![]
                },
                lengths: vec![vec![Source::Result {
                    port: 0,
                    path: vec![0],
                }]],
                constraints: vec![],
                children: ChildRule::Exactly(0),
            };
            assert_eq!(total(&signature, true, true), expected);
        }
    }
}
#[cfg(test)]
mod mutations {
    use super::*;
    use boundary::{list, sum, unit};
    fn field_changed(b: &[u8], i: usize, replacement: &[u8]) -> Vec<u8> {
        let mut fields = items(b).collect::<Vec<_>>();
        fields[i] = replacement;
        tuple(&fields)
    }
    fn refusal(m: &[u8], name: &str, reason: &str) {
        Value::read("meaning", m).unwrap();
        let e = definition(m).unwrap_err();
        assert_eq!((e.name, e.reason), (name, reason));
    }
    #[test]
    fn signature_ports_precede_rule_and_dependency_checks() {
        let m = meaning("core.scalar/sqrt@1").unwrap().bytes();
        let sig = field(m, 4);
        for index in [1, 2] {
            let mut p = decode::port(arg(field(field(sig, index), 0), 0));
            let change = |p: &Port| {
                let port = boundary::Projection::default().port(p).unwrap();
                let changed = field_changed(sig, index, &tuple(&[&sum(0, &[&port])]));
                field_changed(m, 4, &changed)
            };
            let Type::Tensor(mut precision, _) = p.ty.clone() else {
                panic!("expected a tensor");
            };
            precision.unit = Some("s".to_owned());
            p.ty = Type::Tensor(precision.clone(), vec![]);
            refusal(&change(&p), "UnitMismatch", "unit");
            precision.unit = None;
            precision.floor = Some(DType::F32);
            p.ty = Type::Tensor(precision.clone(), vec![]);
            refusal(&change(&p), "FloorMismatch", "floor");
            p.ty = Type::Tensor(
                precision,
                vec![Axis {
                    dim: Dim::Length(0),
                    role: AxisRole::None,
                }],
            );
            refusal(&change(&p), "Dangling", "port");
            p.name = Some("named".to_owned());
            refusal(&change(&p), "PortMismatch", "role");
            p.ty = Type::Tuple(vec![p.ty]);
            refusal(&change(&p), "Unsupported", "operation");
            refusal(
                &field_changed(&change(&p), 5, &tuple(&[&unit(0)])),
                "DefinitionInvalid",
                "defaults",
            );
        }
    }

    #[test]
    fn first_use_of_signature_lengths_precedes_defaults() {
        let m = meaning("core.tensor/matmul@1").unwrap().bytes();
        let sig = field(m, 4);
        let args = field(sig, 1);
        let reversed = tuple(&[field(args, 1), field(args, 0), field(args, 2)]);
        let mutated = field_changed(m, 4, &field_changed(sig, 1, &reversed));
        let two_errors = field_changed(&mutated, 5, &tuple(&[&unit(0)]));
        refusal(&two_errors, "DefinitionInvalid", "binders");
    }
    #[test]
    fn fresh_sources_are_unbound_before_registration() {
        let m = meaning("core.tensor/matmul@1").unwrap().bytes();
        let sig = field(m, 4);
        let lengths = field(sig, 4);
        let first = field(field(lengths, 0), 0);
        let zero = 0u64.to_le_bytes();
        let range = tuple(&[&sum(1, &[&zero]), &unit(0)]);
        let builtin = sum(
            0,
            &[
                b"count",
                &tuple(&[&zero]),
                &range,
                &unit(0),
                &unit(0),
                &zero,
            ],
        );
        let row = sum(1, &[&zero, &zero, &tuple(&[&zero])]);
        for (producer, expected) in [
            (
                builtin,
                Fresh::Builtin {
                    computation: "count".into(),
                    inputs: vec![0],
                    range: Range {
                        low: Dim::Literal(0),
                        high: None,
                    },
                    guard: Guard::WithinRange,
                    fault: Fault::ShapeMismatch,
                    site: 0,
                },
            ),
            (
                row,
                Fresh::Row {
                    row: 0,
                    result: 0,
                    path: vec![0],
                },
            ),
        ] {
            let fresh = sum(3, &[&producer]);
            // An unavailable source also precedes a duplicate-source error.
            for sites in [tuple(&[&fresh]), tuple(&[first, &fresh])] {
                let declarations = field_changed(lengths, 0, &sites);
                let bad = field_changed(m, 4, &field_changed(sig, 4, &declarations));
                // The bytes are structural. Phase 4 checks availability
                // against the registered meaning, before source count.
                Value::read("meaning", &bad).unwrap();
                let decoded = decode::signature(field(&bad, 4));
                assert_eq!(
                    decoded.lengths[0].last(),
                    Some(&Source::Fresh(expected.clone()))
                );
                let e = definition(&bad).unwrap_err();
                assert_eq!((e.name, e.reason), ("ShapeMismatch", "unbound length"));
                let detail = e.source.unwrap();
                assert_eq!(detail.binder, Some(0));
                assert_eq!(detail.sites, decoded.lengths[0]);
                if decoded.lengths[0].len() == 1 {
                    // Exercise the same comparison with a matching declaration
                    // without installing a new operation in this profile.
                    check_sources(&decoded, Some(&bad)).unwrap();
                    let mut different = decoded.clone();
                    match &mut different.lengths[0][0] {
                        Source::Fresh(Fresh::Builtin { site, .. }) => *site = 1,
                        Source::Fresh(Fresh::Row { row, .. }) => *row = 1,
                        _ => unreachable!(),
                    }
                    assert_eq!(
                        check_sources(&different, Some(&bad)).unwrap_err().reason,
                        "unbound length"
                    );
                }
            }
        }
    }

    #[test]
    fn definition_phases_are_ordered() {
        let m = meaning("core.tensor/roll@1").unwrap().bytes();
        definition(m).unwrap();
        let deps = field_changed(m, 16, &tuple(&[]));
        refusal(&deps, "DefinitionInvalid", "dependencies");
        let table = arg(field(m, 6), 0);
        let bad_rule = sum(3, &[&field_changed(table, 1, &tuple(&[]))]);
        let rule = field_changed(&deps, 6, &bad_rule);
        refusal(&rule, "DefinitionInvalid", "rule");
        let defaults = field_changed(&rule, 5, &tuple(&[]));
        refusal(&defaults, "DefinitionInvalid", "defaults");
        let sig = field(m, 4);
        let var = field(field(sig, 0), 0);
        let no_domain = field_changed(var, 0, &tuple(&[]));
        let binders = field_changed(&defaults, 4, &field_changed(sig, 0, &tuple(&[&no_domain])));
        refusal(&binders, "DefinitionInvalid", "binders");
        refusal(
            &field_changed(&binders, 13, &unit(0)),
            "DefinitionInvalid",
            "form",
        );
        let claim = field_changed(m, 14, &sum(1, &[&tuple(&[&[1]])]));
        refusal(&claim, "DefinitionInvalid", "claim");
        let total = field_changed(m, 8, &field_changed(field(m, 8), 1, &[1]));
        refusal(&total, "DefinitionInvalid", "claim");
        let m = meaning("core.tensor/matmul@1").unwrap().bytes();
        let sig = field(m, 4);
        let lengths = field(sig, 4);
        let sources = field(lengths, 0);
        let first = field(sources, 0).to_vec();
        for (sites, reason) in [
            (vec![], "unbound length"),
            (vec![first.clone(), first], "multiple length sources"),
        ] {
            let declarations = field_changed(lengths, 0, &list(&sites));
            let bad = field_changed(m, 4, &field_changed(sig, 4, &declarations));
            refusal(&bad, "ShapeMismatch", reason);
            let source = definition(&bad).unwrap_err().source.unwrap();
            assert_eq!(source.binder, Some(0));
            assert_eq!(source.sites, decode::signature(field(&bad, 4)).lengths[0]);
        }
    }
    #[test]
    fn all_registered_bodies_check_without_an_enclosing_program() {
        for line in include_str!("../../../../../schemas/air-se3/examples-v1.txt")
            .lines()
            .filter_map(|s| s.strip_prefix("meaning "))
        {
            let name = line.split_whitespace().next().unwrap();
            let m = meaning(name).unwrap().bytes();
            definition(m).unwrap_or_else(|e| panic!("{name}: {e}"));
            let semantics = field(m, 13);
            if tag(semantics) == 2 {
                let body = digest(arg(semantics, 0));
                let tree = assemble(body, &[]).unwrap();
                let bytes = tree.encode();
                let reread = inspect(&bytes).unwrap();
                regions(&reread, false).unwrap_or_else(|e| panic!("{name}: {e}"));
            }
        }
    }
    #[test]
    fn unsafe_view_is_refused_before_dependencies_or_claims() {
        let m = meaning("core.tensor/reshape@1").unwrap().bytes();
        let t = arg(field(m, 6), 0);
        let instructions = field(t, 1);
        let i = items(instructions).count() - 1;
        let emit = field(instructions, i);
        let arguments = arg(emit, 1);
        let view = field(arguments, 0);
        let groups = arg(view, 1);
        let group = field(arg(groups, 1), 0);
        let digit = field(arg(group, 1), 0);
        let step = sum(0, &[&2i64.to_le_bytes()]);
        let digit = sum(27, &[arg(digit, 0), &step]);
        let group = sum(5, &[arg(group, 0), &tuple(&[&digit])]);
        let groups = sum(5, &[arg(groups, 0), &tuple(&[&group])]);
        let view = sum(0, &[arg(view, 0), &groups]);
        let emit = sum(4, &[arg(emit, 0), &tuple(&[&view])]);
        let instructions = field_changed(instructions, i, &emit);
        let changed = field_changed(m, 6, &sum(3, &[&field_changed(t, 1, &instructions)]));
        refusal(&changed, "DefinitionInvalid", "rule");
        let deps = field_changed(&changed, 16, &tuple(&[]));
        refusal(&deps, "DefinitionInvalid", "rule");
        let claim = field_changed(&changed, 8, &field_changed(field(m, 8), 1, &[1]));
        refusal(&claim, "DefinitionInvalid", "rule");
    }
    #[test]
    fn a_static_literal_default_matches_the_formal_result() {
        let m = meaning("core.tensor/const@1").unwrap().bytes();
        let p = Port {
            role: Role::Value,
            name: None,
            ty: Type::Tensor(
                Precision {
                    element: Element::Concrete(DType::I64),
                    floor: None,
                    unit: None,
                },
                vec![Axis {
                    dim: Dim::Literal(2),
                    role: AxisRole::None,
                }],
            ),
        };
        let result = sum(0, &[&boundary::Projection::default().port(&p).unwrap()]);
        let sig = field_changed(field(m, 4), 0, &tuple(&[]));
        let sig = field_changed(&sig, 2, &tuple(&[&result]));
        let m = field_changed(m, 4, &sig);
        for n in [0, 1, 8, 15, 17, 24] {
            let default = sum(1, &[&sum(4, &[&vec![0; n]])]);
            let m = field_changed(&m, 5, &tuple(&[&default]));
            refusal(&m, "DefinitionInvalid", "defaults");
        }
    }
    #[test]
    fn open_key_has_only_two_words() {
        let m = meaning("core.key/rng_split@1").unwrap().bytes();
        let t = arg(field(m, 6), 0);
        let instructions = field(t, 1);
        let i = items(instructions).count() - 1;
        let emit = field(instructions, i);
        let args = arg(emit, 1);
        let two = sum(0, &[&2i64.to_le_bytes()]);
        let digit = sum(27, &[&two, &two]);
        let group = sum(5, &[&unit(2), &tuple(&[&digit])]);
        let groups = sum(5, &[&sum(3, &[&unit(2)]), &tuple(&[&group])]);
        let view = sum(0, &[&1u64.to_le_bytes(), &groups]);
        let emit = sum(4, &[arg(emit, 0), &field_changed(args, 0, &view)]);
        let instructions = field_changed(instructions, i, &emit);
        let changed = field_changed(m, 6, &sum(3, &[&field_changed(t, 1, &instructions)]));
        refusal(&changed, "DefinitionInvalid", "rule");
    }
    #[test]
    fn signature_constraints_are_checked_before_the_table_rule() {
        let m = meaning("core.tensor/matmul@1").unwrap().bytes();
        let sig = field(m, 4);
        let length = |n: u64| sum(0, &[&n.to_le_bytes()]);
        let literal = |n: i64| sum(1, &[&n.to_le_bytes()]);
        let scale = |d: &[u8]| sum(3, &[&(1i64 << 32).to_le_bytes(), d]);
        let empty = tuple(&[&literal(3), &sum(1, &[&literal(2)])]);
        for (constraint, name, reason) in [
            (
                sum(2, &[&length(0), &empty]),
                "ShapeMismatch",
                "empty range",
            ),
            (
                sum(1, &[&length(0), &0i64.to_le_bytes()]),
                "ShapeMismatch",
                "shape",
            ),
            (
                sum(0, &[&length(0), &scale(&scale(&length(1)))]),
                "ProductTooLarge",
                "i64",
            ),
            (
                sum(3, &[&length(0), &length(1), &tuple(&[])]),
                "NotCanonical",
                "spelling",
            ),
        ] {
            let changed = field_changed(sig, 5, &tuple(&[&constraint]));
            refusal(&field_changed(m, 4, &changed), name, reason);
        }
    }

    #[test]
    fn the_registry_is_closed_to_new_names_and_versions() {
        for name in [
            "core.tensor/matmul@1",
            "core.tensor/square@1",
            "core.tensor/reshape@1",
        ] {
            let m = meaning(name).unwrap().bytes();
            refusal(&field_changed(m, 1, b"example"), "Unsupported", "operation");
            refusal(
                &field_changed(m, 3, &2u32.to_le_bytes()),
                "Unsupported",
                "operation",
            );
        }
    }

    #[test]
    fn unregistered_count_expressions_are_never_run() {
        let m = meaning("core.key/rng_split@1").unwrap().bytes();
        let signature = field(m, 4);
        let port = arg(field(field(signature, 2), 0), 0);
        let zero = sum(0, &[&0i64.to_le_bytes()]);
        // A computed zero would fail the count check if the evaluator ran.
        let computed = sum(15, &[&zero, &zero]);
        let repeated = sum(2, &[port, &computed]);
        let changed = field_changed(m, 4, &field_changed(signature, 2, &tuple(&[&repeated])));
        refusal(&changed, "DefinitionInvalid", "rule");
        refusal(
            &field_changed(&changed, 1, b"example"),
            "Unsupported",
            "operation",
        );
        let t = arg(field(m, 6), 0);
        let rows = field(t, 1);
        let emit = field(rows, 3);
        for n in [0i64, 65537] {
            let bad = sum(0, &[&n.to_le_bytes()]);
            let repeated = sum(2, &[port, &bad]);
            let changed = field_changed(signature, 2, &tuple(&[&repeated]));
            refusal(&field_changed(m, 4, &changed), "PortMismatch", "count");
            let other = sum(4, &[&sum(1, &[&bad]), arg(emit, 1)]);
            let changed = field_changed(t, 1, &field_changed(rows, 3, &other));
            refusal(
                &field_changed(m, 6, &sum(3, &[&changed])),
                "PortMismatch",
                "count",
            );
        }
        let other = sum(4, &[&sum(1, &[&computed]), arg(emit, 1)]);
        let changed = field_changed(t, 1, &field_changed(rows, 3, &other));
        refusal(
            &field_changed(m, 6, &sum(3, &[&changed])),
            "DefinitionInvalid",
            "rule",
        );
    }
    #[test]
    fn registered_body_source_reaches_the_row_check() {
        let mut m = meaning("core.tensor/matmul@1").unwrap().bytes().to_vec();
        let z = 0u64.to_le_bytes();
        let y = Port {
            ty: Type::Tensor(
                Precision {
                    element: Element::Concrete(DType::I32),
                    unit: None,
                    floor: None,
                },
                vec![Axis {
                    dim: Dim::Length(0),
                    role: AxisRole::None,
                }],
            ),
            role: Role::Value,
            name: None,
        };
        let result = sum(0, &[&boundary::Projection::default().port(&y).unwrap()]);
        let source = sum(3, &[&sum(1, &[&z, &z, &tuple(&[&z])])]);
        let empty = tuple(&[]);
        let sig = tuple(&[
            &empty,
            &empty,
            &tuple(&[&result]),
            &empty,
            &tuple(&[&tuple(&[&source])]),
            &empty,
            &sum(0, &[&z]),
        ]);
        m = field_changed(&m, 4, &sig);
        m = field_changed(&m, 10, &unit(0));
        m = field_changed(&m, 14, &unit(0));
        Value::read("meaning", &m).unwrap();
        let sig = decode::signature(&sig);
        check_sources(&sig, Some(&m)).unwrap();
        let range = Range {
            low: Dim::Literal(0),
            high: Some(Dim::Literal(4)),
        };
        let ys = vec![y.ty];
        let b = Boundary {
            scope: Scope {
                lengths: vec![Length::Fresh(range.clone())],
                constraints: vec![],
            },
            yields: ys.clone(),
            ..Default::default()
        };
        let mut op = sig.clone();
        op.lengths = vec![vec![Source::Fresh(Fresh::Builtin {
            computation: "count".into(),
            inputs: vec![],
            range,
            guard: Guard::WithinRange,
            fault: Fault::IndexOutside,
            site: 0,
        })]];
        let mut rows = b.scope.rows().unwrap();
        rows.admit(&[], &ys, &[], &op.bind(&[], &ys, &[], &b.scope).unwrap())
            .unwrap();
        rows.finish().unwrap();
        sig.bind_body_with_entry(&[], &ys, &[], &b.scope, &[], &rows)
            .unwrap();
        let mut summary = region::Summary::default();
        summary.boundary = b.clone();
        summary.producers = rows.into_producers();
        let row = operation::Row {
            m: &m,
            sig: &sig,
            settings: &[],
            children: vec![],
            body: Some(&summary),
        };
        row.counts(0, 1).unwrap();
        let (checks, stops) = row
            .check(&[], &ys, &b, None, &mut Default::default())
            .unwrap();
        assert!(stops.any());
        assert_eq!(checks.fresh, [(0, 0)]);
    }

    fn check_internal_range(name: &str, rank: usize, nested: bool) {
        let m = meaning(name).unwrap().bytes();
        let sig = decode::signature(field(m, 4));
        let ty = |dims: Vec<Dim>| {
            Type::Tensor(
                Precision {
                    element: Element::Concrete(DType::I32),
                    unit: None,
                    floor: None,
                },
                dims.into_iter()
                    .map(|dim| Axis {
                        dim,
                        role: AxisRole::None,
                    })
                    .collect(),
            )
        };
        let mut summary = region::Summary::default();
        let b = &mut summary.boundary;
        b.parameters.push(ty(vec![Dim::Length(0)]));
        b.yields = b.parameters.clone();
        b.scope.lengths = vec![
            Length::Open(None),
            Length::Fresh(Range {
                low: Dim::Literal(2),
                high: Some(Dim::Length(0)),
            }),
        ];
        let rows = if nested {
            let child = b.clone();
            b.scope.lengths.truncate(1);
            let mut rows = b.scope.rows().unwrap();
            let c = Control::Call
                .check_row(&b.parameters, &b.yields, &[child], None, &b.scope)
                .unwrap();
            rows.admit(&b.parameters, &b.yields, &[], &c).unwrap();
            rows
        } else {
            let ys = [ty(vec![Dim::Length(1)])];
            let mut rows = b.scope.rows().unwrap();
            let c = Control::Call
                .check_row(
                    &[],
                    &ys,
                    &[Boundary {
                        yields: vec![ty(vec![Dim::Length(0)])],
                        scope: Scope {
                            lengths: vec![Length::Fresh(Range {
                                low: Dim::Literal(0),
                                high: None,
                            })],
                            constraints: vec![],
                        },
                        ..Default::default()
                    }],
                    None,
                    &b.scope,
                )
                .unwrap();
            rows.admit(&[], &ys, &[], &c).unwrap();
            rows
        };
        rows.finish().unwrap();
        summary.producers = rows.into_producers();
        let row = operation::Row {
            m,
            sig: &sig,
            settings: &[],
            children: vec![],
            body: Some(&summary),
        };
        for n in [2, 1] {
            let mut dims = vec![Dim::Literal(1); rank];
            dims[rank - 1] = Dim::Literal(n);
            let args = [ty(dims)];
            let check = row.check(
                &args,
                &args,
                &Boundary::default(),
                None,
                &mut Default::default(),
            );
            if n == 2 {
                check.unwrap();
            } else {
                assert_eq!(check.err().map(|e| e.reason), Some("empty range"));
            }
        }
    }
    #[test]
    fn elementwise_body_uses_the_aligned_product_for_internal_ranges() {
        for nested in [false, true] {
            check_internal_range("core.tensor/stop_gradient@1", 2, nested);
        }
    }
    #[test]
    fn table_body_uses_the_emitted_view_for_internal_ranges() {
        for nested in [false, true] {
            check_internal_range("core.tensor/reshape@1", 2, nested);
        }
    }
}
