//! Regions are closed. Each operand must be available at this step of this
//! walk, even when the table holds a matching record from some other region.
use super::*;
use exchange::Key;
use operation::{Row, Stops};
use ports::{Place, strict};

#[derive(Default, Clone)]
pub(super) struct Summary {
    pub boundary: Boundary,
    pub producers: Producers,
    pub strict: bool,
    pub token: bool,
    pub stops: Stops,
    pub choices: operation::Choices,
    pub nondeterministic: bool,
    pub key_ops: bool,
    pub polymorphic: bool,
    depth: usize,
}

type FromPort = (Key, u64);
fn reference(b: &[u8]) -> FromPort {
    (key(b), unsigned(field(b, 2)))
}
#[derive(Clone)]
struct Produced {
    ty: Type,
    uses: usize,
    literal: Option<i128>,
}
#[derive(Default, Clone)]
struct Values(BTreeMap<FromPort, Produced>);
impl Values {
    fn put(&mut self, k: FromPort, p: &Port, literal: Option<i128>) {
        self.0.insert(
            k,
            Produced {
                ty: p.ty.clone(),
                uses: 0,
                literal,
            },
        );
    }
    fn get(&mut self, k: &FromPort, consume: bool) -> Result<Type> {
        let p = self.0.get_mut(k).ok_or_else(dangling)?;
        if consume {
            p.uses += 1
        }
        Ok(p.ty.clone())
    }
    fn check(&self, sources: &RowSources<'_>) -> Result<()> {
        sources.check_constants()?;
        if self
            .0
            .values()
            .any(|v| v.uses > 1 && ports::key_type(&v.ty))
        {
            return Err(error("KeyReused", "key"));
        }
        sources.check_token_constants()?;
        if self
            .0
            .values()
            .any(|v| matches!(v.ty, Type::Token(Channel::Named(_))) && v.uses != 1)
        {
            return Err(error("TokenMisused", "token"));
        }
        Ok(())
    }
}
fn data(ports: &[Port]) -> Vec<Type> {
    ports
        .iter()
        .filter(|p| !strict(&p.ty))
        .map(|p| p.ty.clone())
        .collect()
}

pub(super) fn header<'a>(
    b: &'a Boundary,
    params: &[Port],
    state_fields: [&[u8]; 3],
    yields: usize,
    observations: usize,
) -> Result<RowSources<'a>> {
    b.scope.validate_scope(&b.entry)?;
    ports::states(state_fields, params)?;
    if yields == 0 || observations != yields {
        return Err(count());
    }
    Ok(b.scope.rows_with_entry(&b.entry)?)
}

pub(super) fn check<'a>(
    r: Digest,
    nodes: &[Digest],
    entries: &Table<'_>,
    sigs: &BTreeMap<Digest, Signature>,
    checked: impl Fn(Option<(usize, usize)>, &Digest) -> &'a Summary,
    root: bool,
    reading: Option<&Exchange<'_>>,
) -> Result<Summary> {
    let bytes = entries[&(Tag::Region, r)];
    let at = |e: Error, part: &[u8]| e.at(reading.and_then(|x| x.bytes), part);
    let ps = items(field(bytes, 1)).map(decode::port).collect::<Vec<_>>();
    let interface = field(bytes, 6);
    let ys = items(field(bytes, 7))
        .map(|y| decode::port(field(y, 0)))
        .collect::<Vec<_>>();
    let boundary = Boundary {
        parameters: data(&ps),
        yields: data(&ys),
        scope: decode::scope(field(bytes, 2)),
        entry: decode::constraints(field(interface, 1)),
    };
    // Only child edges raise the level. A definition body has its own root.
    let mut summary = Summary {
        boundary,
        ..Default::default()
    };
    let b = &summary.boundary;
    let mut values = Values::default();
    let mut next = None;
    let mut bad_order = false;
    let mut strict_rows = vec![];
    let mut numbering = numbers::Order::default();
    for (i, p) in ps.iter().enumerate() {
        ports::check(p, if root { Place::Input } else { Place::Row }, b)
            .map_err(|e| at(e, field(field(bytes, 1), i)))?;
        numbering.port(p);
        let k = (
            (Tag::Parameter, *Record::parameter(i as u64, p)?.digest()),
            0,
        );
        values.put(k, p, None);
        if strict(&p.ty) {
            bad_order |= i + 1 != ps.len() || next.is_some();
            next = Some(k);
        }
    }
    summary.token = next.is_some();
    let mut sources = header(
        b,
        &ps,
        [field(bytes, 3), field(bytes, 4), field(bytes, 5)],
        ys.len(),
        items(field(interface, 0)).count(),
    )?;
    let mut variables = BTreeSet::new();
    for (i, d) in nodes.iter().enumerate() {
        let k = (Tag::Node, *d);
        let node = entries[&k];
        let id = digest(field(node, 1));
        if !registry::registered(&id) {
            return Err(at(unsupported(), node));
        }
        let m = entries[&(Tag::Meaning, id)];
        let name = text(field(m, 2));
        let sig = &sigs[&id];
        let children = items(field(node, 4))
            .enumerate()
            .map(|(j, r)| checked(Some((i, j)), &digest(r)))
            .collect::<Vec<_>>();
        for child in &children {
            summary.depth = summary.depth.max(child.depth + 1);
            summary.nondeterministic |= child.nondeterministic;
            summary.key_ops |= child.key_ops;
            summary.polymorphic |= child.polymorphic;
        }
        summary.key_ops |= matches!(name, "key_open" | "key_close");
        let outputs = items(field(node, 2)).map(decode::port).collect::<Vec<_>>();
        let settings = settings::check(
            m,
            sig,
            field(node, 3),
            &outputs,
            &b.scope,
            &b.entry,
            !children.is_empty(),
        )
        .map_err(|e| at(e, field(node, 3)))?;
        let semantics = field(m, 13);
        let body = (tag(semantics) == 2).then(|| checked(None, &digest(arg(semantics, 0))));
        let row = Row {
            m,
            sig,
            settings: &settings,
            children,
            body,
        };
        let refs = items(field(node, 5)).map(reference).collect::<Vec<_>>();
        let args_count = refs
            .iter()
            .filter(|k| !values.0.get(*k).is_some_and(|x| strict(&x.ty)))
            .count();
        let results = data(&outputs);
        row.counts(args_count, results.len())
            .map_err(|e| at(e, node))?;
        let mut args = vec![];
        let mut incoming = None;
        for (i, id) in refs.iter().enumerate() {
            let ty = values
                .get(id, name != "state_out" || i != 0)
                .map_err(|e| at(e, field(field(field(node, 5), i), 2)))?;
            if strict(&ty) {
                bad_order |= i + 1 != refs.len() || incoming.is_some();
                incoming = Some(*id)
            } else {
                args.push(ty)
            }
        }
        for (i, p) in outputs.iter().enumerate() {
            ports::check(p, Place::result(name), b).map_err(|e| at(e, field(field(node, 2), i)))?;
            numbering.port(p);
            variables.extend(ports::precisions(&p.ty).filter_map(|p| match p.element {
                Element::Variable(i) => Some(i),
                _ => None,
            }));
        }
        for s in settings.iter().flatten() {
            if let Setting::Length(d) = s {
                numbering.dim(d)
            }
        }
        let literal = if name == "switch" {
            refs.first().and_then(|x| values.0[x].literal)
        } else {
            None
        };
        let (checks, stop) = row
            .check(&args, &results, b, literal, &mut summary.choices)
            .map_err(|e| at(e, node))?;
        sources
            .admit(&args, &results, &settings, &checks)
            .map_err(|e| at(e.into(), node))?;
        let forced = row.forced();
        bad_order |= row.children.iter().any(|c| c.token != (forced || c.strict));
        let effects = field(m, 8);
        let nondeterministic = field(effects, 2) == [0];
        summary.nondeterministic |= nondeterministic;
        let forced_strict = nondeterministic
            || items(field(effects, 0)).next().is_some()
            || row.children.iter().any(|c| c.token);
        let mut outgoing = None;
        for (i, p) in outputs.iter().enumerate() {
            let id = (k, i as u64);
            let mut value = None;
            if strict(&p.ty) {
                bad_order |= i + 1 != outputs.len() || outgoing.is_some();
                outgoing = Some(id);
            } else if name == "const"
                && let Some(Setting::Literal(bits)) = &settings[0]
                && let Type::Tensor(
                    Precision {
                        element: Element::Concrete(dtype),
                        ..
                    },
                    a,
                ) = &p.ty
                && a.is_empty()
            {
                value = settings::number(*dtype, bits)
            }
            values.put(id, p, value);
        }
        strict_rows.push((stop, forced_strict, incoming.is_some()));
        bad_order |= incoming.is_some() != outgoing.is_some();
        if incoming.is_some() {
            bad_order |= incoming != next;
            next = outgoing
        }
    }
    sources.finish()?;
    let mut last = None;
    for (i, (y, p)) in items(field(bytes, 7)).zip(&ys).enumerate() {
        ports::check(p, if root { Place::Output } else { Place::Row }, b)
            .map_err(|e| at(e, field(y, 0)))?;
        let id = reference(field(y, 1));
        let source = values
            .get(&id, true)
            .map_err(|e| at(e, field(field(y, 1), 2)))?;
        if source != p.ty {
            return Err(at(
                if matches!(source, Type::State(_)) || matches!(p.ty, Type::State(_)) {
                    state()
                } else {
                    shape()
                },
                field(y, 0),
            ));
        }
        if strict(&p.ty) {
            bad_order |= i + 1 != ys.len() || last.is_some();
            last = Some(id)
        }
    }
    ports::state_links(field(bytes, 3), &ps, &ys)?;
    values.check(&sources)?;
    summary.producers = sources.into_producers();
    let mut n = 0;
    for p in b
        .parameters
        .iter()
        .chain(&b.yields)
        .flat_map(ports::precisions)
    {
        if let Element::Variable(i) = p.element {
            if i > n {
                return Err(element());
            }
            if i == n {
                n += 1
            }
        }
    }
    if variables.iter().any(|&k| k >= n) {
        return Err(element());
    }
    summary.choices.check()?;
    summary.polymorphic |= n != 0;
    for (mut stop, forced, has_token) in strict_rows {
        stop.restrict(&summary.choices);
        let required = forced || stop.any();
        summary.strict |= required;
        summary.stops.merge(&stop);
        bad_order |= required != has_token;
    }
    if summary.depth > crate::MAX_REGION_DEPTH {
        return Err(error("LimitExceeded", "nesting"));
    }
    if bad_order || last != next || summary.token != last.is_some() {
        return Err(order());
    }
    if reading.is_some() {
        numbering.check(b)?;
    }
    Ok(summary)
}

#[cfg(test)]
pub(super) fn replay_uses(keys: usize, tokens: usize, input: &[Type], lane: &[Type]) -> Result<()> {
    // Local comparison after the rows, before element choices. A whole
    // child with an unused token would be refused before reaching this site.
    let mut values = Values::default();
    for (i, (ty, uses)) in [(input[2].clone(), keys), (input[3].clone(), tokens)]
        .into_iter()
        .enumerate()
    {
        let key = ((Tag::Parameter, [i as u8; 32]), 0);
        values.put(
            key,
            &Port {
                ty,
                role: Role::Value,
                name: None,
            },
            None,
        );
        for _ in 0..uses {
            values.get(&key, true)?;
        }
    }
    let scope = Scope::default();
    let mut rows = scope.rows()?;
    let child = Boundary {
        parameters: lane.to_vec(),
        yields: lane[..1].to_vec(),
        ..Default::default()
    };
    let scan = Control::Scan {
        carries: 0,
        sequences: 1,
        axis: 0,
        reverse: false,
    };
    let checks = scan.check_row(&input[..2], &input[..1], &[child], None, &scope)?;
    rows.admit(&input[..2], &input[..1], &[], &checks)?;
    values.check(&rows)
}

#[cfg(test)]
pub(super) fn replay_reference(p: Port, index: u64) -> Result<()> {
    let mut values = Values::default();
    let node = (Tag::Node, [1; 32]);
    values.put((node, 0), &p, None);
    values.get(&(node, index), true)?;
    Ok(())
}
