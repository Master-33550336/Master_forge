//! Submit data ports in evaluation order. Children precede their users,
//! the last region is the program. Strict ports are derived, never supplied.
use super::*;
use boundary::{Projection, list, option, sum, unit};
use exchange::Key;
use operation::Row;
mod spelling;

#[derive(Debug, Clone, Copy)]
pub enum Input {
    Parameter(usize),
    Result(usize, usize),
}
#[derive(Default, Debug, Clone)]
pub struct Node {
    pub operation: String,
    pub inputs: Vec<Input>,
    pub results: Vec<Port>,
    pub attributes: Attributes,
    pub children: Vec<usize>,
}
#[derive(Default, Debug, Clone)]
pub struct Region {
    pub parameters: Vec<Port>,
    pub scope: Scope,
    pub states: Vec<StateLink>,
    pub starts: Vec<Start>,
    pub resets: Vec<Reset>,
    pub interface: Interface,
    pub rows: Vec<Node>,
    pub yields: Vec<(Port, Input)>,
}
#[derive(Default, Debug, Clone)]
pub struct Program {
    pub regions: Vec<Region>,
}

fn setting(p: &mut Projection, s: &Setting) -> Result<Vec<u8>> {
    Ok(match s {
        Setting::Number(t, b) => sum(0, &[&tuple(&[&boundary::dtype(*t), b])]),
        Setting::Numbers(t, b) => sum(1, &[&boundary::dtype(*t), &list(b)]),
        Setting::Axes(v) => sum(2, &[&list(&v.iter().map(|x| vec![*x]).collect::<Vec<_>>())]),
        Setting::Length(d) => sum(3, &[&p.dim(d, 1)?]),
        Setting::Literal(bits) => sum(4, &[bits]),
        Setting::Common(x) => sum(
            5,
            &[&unit(match x {
                Common::Zero => 0,
                Common::MinusZero => 1,
                Common::One => 2,
            })],
        ),
    })
}
fn attrs(m: &[u8], sig: &Signature, a: &Attributes) -> Result<Vec<u8>> {
    let defaults = items(field(m, 5))
        .map(|p| match tag(p) {
            0 => Presence::Required,
            1 => Presence::Default(decode::setting(arg(p, 0))),
            _ => Presence::Optional,
        })
        .collect::<Vec<_>>();
    let values = sig.resolve_settings(&defaults, &a.settings)?;
    let mut p = Projection::default();
    let slots = values
        .iter()
        .map(|o| {
            Ok(option(
                o.as_ref()
                    .map(|s| setting(&mut p, s))
                    .transpose()?
                    .as_deref(),
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let bytes = tuple(&[
        &list(&slots),
        &option(
            a.instance
                .map(u64::to_le_bytes)
                .as_ref()
                .map(<[u8; 8]>::as_slice),
        ),
    ]);
    Value::read("attributes", &bytes)?;
    Ok(bytes)
}

#[derive(Clone, Copy)]
struct Reference(Key, usize);
impl Reference {
    fn bytes(self) -> Vec<u8> {
        tuple(&[
            &unit(self.0.0 as u32),
            &self.0.1,
            &(self.1 as u64).to_le_bytes(),
        ])
    }
}
fn strict() -> Port {
    Port {
        ty: Type::Token(Channel::Strict),
        role: Role::Value,
        name: None,
    }
}

#[derive(Default)]
struct Builder {
    records: BTreeMap<Key, Record>,
    // Two submissions can become identical after pruning. Each may also
    // be used both with and without a forced passthrough token.
    submitted: BTreeMap<(usize, Digest), region::Summary>,
    retained: BTreeMap<Digest, region::Summary>,
    signatures: BTreeMap<Digest, Signature>,
    ids: BTreeMap<usize, Digest>,
}
impl Builder {
    fn insert(&mut self, r: Record) -> Digest {
        let d = *r.digest();
        self.records.entry((r.tag, d)).or_insert(r);
        d
    }
    fn register(&mut self, name: &str) -> Result<&'static Record> {
        let rec = meaning(name).ok_or_else(unsupported)?;
        if self.signatures.contains_key(rec.digest()) {
            return Ok(rec);
        }
        let m = rec.bytes();
        let sig = claims::definition(m)?;
        let semantics = field(m, 13);
        if tag(semantics) == 2 {
            let body = digest(arg(semantics, 0));
            if !self.retained.contains_key(&body) {
                let tree = assemble(body, &[])?;
                let summaries = regions(&tree, false)?;
                self.retained.extend(summaries);
            }
        }
        self.signatures.insert(*rec.digest(), sig);
        self.insert(rec.clone());
        Ok(rec)
    }
    // An otherwise non-strict child of a forced branch has a passthrough.
    // Its uses outside that branch still refer to the unmodified child.
    fn force(&mut self, index: usize, id: Digest) -> Result<Digest> {
        if self.submitted[&(index, id)].token {
            return Ok(id);
        }
        let b = self.records[&(Tag::Region, id)].bytes();
        let mut parameters = items(field(b, 1)).map(<[u8]>::to_vec).collect::<Vec<_>>();
        let mut yields = items(field(b, 7)).map(<[u8]>::to_vec).collect::<Vec<_>>();
        let mut observations = items(field(field(b, 6), 0))
            .map(<[u8]>::to_vec)
            .collect::<Vec<_>>();
        let p = Record::parameter(parameters.len() as u64, &strict())?;
        let port = Projection::default().port(&strict())?;
        parameters.push(port.clone());
        yields.push(tuple(&[
            &port,
            &Reference((Tag::Parameter, *p.digest()), 0).bytes(),
        ]));
        observations.push(unit(0));
        let interface = tuple(&[&list(&observations), field(field(b, 6), 1)]);
        let forced = Record::encode(
            Tag::Region,
            &[
                &list(&parameters),
                field(b, 2),
                field(b, 3),
                field(b, 4),
                field(b, 5),
                &interface,
                &list(&yields),
            ],
        )?;
        self.insert(p);
        let new = self.insert(forced);
        let mut summary = self.retained[&id].clone();
        summary.token = true;
        self.retained.insert(new, summary);
        if !self.submitted.contains_key(&(index, new)) {
            let mut forced = self.submitted[&(index, id)].clone();
            forced.token = true;
            self.submitted.insert((index, new), forced);
        }
        Ok(new)
    }

    fn region(&mut self, index: usize, r: &Region, root: bool, first: bool) -> Result<Digest> {
        let mut p = Projection::default();
        let boundary = Boundary {
            scope: r.scope.clone(),
            entry: r.interface.entry.clone(),
            ..Default::default()
        };
        let mut parameters = r.parameters.clone();
        let mut ids = vec![];
        for (i, port) in parameters.iter().enumerate() {
            if ports::strict(&port.ty) {
                return Err(order());
            }
            let parameter = Record::parameter(i as u64, port)?;
            ports::check(
                port,
                if root {
                    ports::Place::Input
                } else {
                    ports::Place::Row
                },
                &boundary,
            )?;
            ids.push(self.insert(parameter));
        }
        let states = r
            .states
            .iter()
            .map(|s| tuple(&[&s.parameter.to_le_bytes(), &s.yield_index.to_le_bytes()]))
            .collect::<Vec<_>>();
        let starts = r
            .starts
            .iter()
            .map(|s| match s {
                Start::Given => unit(0),
                Start::Zeros => unit(1),
                Start::Literal(b) => sum(2, &[b]),
            })
            .collect::<Vec<_>>();
        let resets = r
            .resets
            .iter()
            .map(|s| match s {
                Reset::Start => unit(0),
                Reset::Zeros => unit(1),
                Reset::Literal(b) => sum(2, &[b]),
                Reset::Never => unit(3),
            })
            .collect::<Vec<_>>();
        let state_fields = [list(&states), list(&starts), list(&resets)];
        let mut sources = region::header(
            &boundary,
            &parameters,
            state_fields.each_ref().map(Vec::as_slice),
            r.yields.len(),
            r.interface.observations.len(),
        )?;
        let token = self.insert(Record::parameter(ids.len() as u64, &strict())?);
        let mut chain = Reference((Tag::Parameter, token), 0);
        let mut takes_token = false;
        let mut nodes = vec![];
        let mut literals = vec![];
        let mut prepared = vec![];
        let mut choices = operation::Choices::default();
        let resolve = |source: Input, nodes: &[Digest]| -> Result<Reference> {
            Ok(match source {
                Input::Parameter(i) => {
                    Reference((Tag::Parameter, *ids.get(i).ok_or_else(dangling)?), 0)
                }
                Input::Result(i, k) => {
                    let d = *nodes.get(i).ok_or_else(dangling)?;
                    r.rows[i].results.get(k).ok_or_else(dangling)?;
                    Reference((Tag::Node, d), k)
                }
            })
        };
        for n in &r.rows {
            if n.results.iter().any(|x| ports::strict(&x.ty)) {
                return Err(order());
            }
            let op = self.register(&n.operation)?;
            let m = op.bytes();
            let name = text(field(m, 2));
            let sig = &self.signatures[op.digest()];
            let attributes = attrs(m, sig, &n.attributes)?;
            let settings = settings::check(
                m,
                sig,
                &attributes,
                &n.results,
                &r.scope,
                &r.interface.entry,
                !n.children.is_empty(),
            )?;
            operation::child_count(sig, n.children.len())?;
            let mut children = n
                .children
                .iter()
                .map(|i| {
                    self.ids
                        .get(i)
                        .filter(|_| *i < index)
                        .copied()
                        .ok_or_else(dangling)
                })
                .collect::<Result<Vec<_>>>()?;
            if matches!(name, "switch" | "while")
                || name == "cond"
                    && n.children
                        .iter()
                        .zip(&children)
                        .any(|(&i, &id)| self.submitted[&(i, id)].strict)
            {
                for (&i, child) in n.children.iter().zip(&mut children) {
                    *child = self.force(i, *child)?
                }
            }
            let sig = &self.signatures[op.digest()];
            let semantics = field(m, 13);
            let row = Row {
                m,
                sig,
                settings: &settings,
                children: n
                    .children
                    .iter()
                    .zip(&children)
                    .map(|(&i, &id)| &self.submitted[&(i, id)])
                    .collect(),
                body: (tag(semantics) == 2).then(|| &self.retained[&digest(arg(semantics, 0))]),
            };
            row.counts(n.inputs.len(), n.results.len())?;
            let mut args = vec![];
            for &source in &n.inputs {
                let port = match source {
                    Input::Parameter(i) => r.parameters.get(i),
                    Input::Result(i, k) if i < prepared.len() => r.rows[i].results.get(k),
                    Input::Result(..) => None,
                };
                args.push(port.ok_or_else(dangling)?.ty.clone());
            }
            for port in &n.results {
                ports::check(port, ports::Place::result(name), &boundary)?;
            }
            let results = n.results.iter().map(|p| p.ty.clone()).collect::<Vec<_>>();
            let literal = if let ("switch", Some(Input::Result(i, 0))) = (name, n.inputs.first()) {
                literals[*i]
            } else {
                None
            };
            let (checks, stops) = row.check(&args, &results, &boundary, literal, &mut choices)?;
            sources.admit(&args, &results, &settings, &checks)?;
            let value = if name == "const"
                && let Some(Setting::Literal(bytes)) = &settings[0]
                && let Type::Tensor(
                    Precision {
                        element: Element::Concrete(d),
                        ..
                    },
                    a,
                ) = &results[0]
                && a.is_empty()
            {
                settings::number(*d, bytes)
            } else {
                None
            };
            literals.push(value);
            let effects = field(m, 8);
            let forced = field(effects, 2) == [0]
                || items(field(effects, 0)).next().is_some()
                || row.children.iter().any(|c| c.token);
            prepared.push((*op.digest(), attributes, children, stops, forced));
        }
        sources.finish()?;
        // Later rows can narrow an earlier row to non-stopping choices.
        // Wait until all submitted rows have contributed before encoding.
        for (n, (op, attributes, children, mut stops, forced)) in r.rows.iter().zip(prepared) {
            stops.restrict(&choices);
            let required = forced || stops.any();
            let mut refs = n
                .inputs
                .iter()
                .map(|&src| Ok(resolve(src, &nodes)?.bytes()))
                .collect::<Result<Vec<_>>>()?;
            let mut out = n.results.clone();
            if required {
                out.push(strict());
                refs.push(chain.bytes());
                takes_token = true
            }
            let children = children.iter().map(|id| id.to_vec()).collect::<Vec<_>>();
            let d = self.insert(Record::encode(
                Tag::Node,
                &[
                    &op,
                    &p.ports(&out)?,
                    &attributes,
                    &list(&children),
                    &list(&refs),
                ],
            )?);
            if required {
                chain = Reference((Tag::Node, d), n.results.len())
            }
            nodes.push(d)
        }
        let mut observations = r
            .interface
            .observations
            .iter()
            .map(|o| {
                unit(match o {
                    Observation::Completion => 0,
                    Observation::Event => 1,
                    Observation::Checkpoint => 2,
                })
            })
            .collect::<Vec<_>>();
        let mut yields = vec![];
        for (port, source) in &r.yields {
            if ports::strict(&port.ty) {
                return Err(order());
            }
            let id = resolve(*source, &nodes)?;
            yields.push(tuple(&[&p.port(port)?, &id.bytes()]));
        }
        if takes_token {
            parameters.push(strict());
            observations.push(unit(0));
            yields.push(tuple(&[&p.port(&strict())?, &chain.bytes()]));
        }
        let lengths = r
            .scope
            .lengths
            .iter()
            .map(|l| p.length(l))
            .collect::<Result<Vec<_>>>()?;
        let scope = tuple(&[&list(&lengths), &p.set(&r.scope.constraints)?]);
        let interface = tuple(&[&list(&observations), &p.set(&r.interface.entry)?]);
        let id = self.insert(Record::encode(
            Tag::Region,
            &[
                &p.ports(&parameters)?,
                &scope,
                &state_fields[0],
                &state_fields[1],
                &state_fields[2],
                &interface,
                &list(&yields),
            ],
        )?);
        let entries = self.records.iter().map(|(k, v)| (*k, v.bytes())).collect();
        let summary = region::check(
            id,
            &nodes,
            &entries,
            &self.signatures,
            |site, d| match site {
                Some((i, j)) => &self.submitted[&(r.rows[i].children[j], *d)],
                None => &self.retained[d],
            },
            root,
            None,
        )?;
        // A retained row's token must still be right without the constraints
        // of dropped rows, including dropped rows in a child (§6.3).
        if !self.retained.contains_key(&id) {
            let kept = rows(entries[&(Tag::Region, id)], &entries)?;
            let retained = region::check(
                id,
                &kept,
                &entries,
                &self.signatures,
                |_, d| &self.retained[d],
                root,
                None,
            )
            .map_err(|e| {
                if e.name == "OrderMismatch" {
                    error("DefinitionInvalid", "binders")
                } else {
                    e
                }
            })?;
            self.retained.insert(id, retained);
        }
        if first && !r.scope.lengths.is_empty() {
            let mut order = numbers::Order::default();
            for port in &r.parameters {
                order.port(port)
            }
            for row in rows(entries[&(Tag::Region, id)], &entries)? {
                let node = entries[&(Tag::Node, row)];
                for port in items(field(node, 2)) {
                    order.port(&decode::port(port))
                }
                for v in items(field(field(node, 3), 0)).filter_map(some) {
                    if let Setting::Length(d) = decode::setting(v) {
                        order.dim(&d)
                    }
                }
            }
            let indices = order.canonical(&summary.boundary)?;
            if indices.iter().copied().ne(0..indices.len()) {
                return self.region(index, &r.renumber(&indices)?, root, false);
            }
        }
        self.submitted.insert((index, id), summary);
        self.ids.insert(index, id);
        Ok(id)
    }
}
fn submitted(cap: &str, n: usize) -> Result<()> {
    if n as u64 > wire::limit_named(cap) {
        return Err(limit());
    }
    Ok(())
}

impl Region {
    // Check the submitted fields before cloning or dropping a row. The
    // finished exchange has a separate limit on the whole record table.
    fn check_submission(&self) -> Result<()> {
        submitted("rows", self.rows.len())?;
        submitted("ports", self.parameters.len())?;
        submitted("ports", self.yields.len())?;
        submitted("ports", self.interface.observations.len())?;
        submitted("lengths", self.scope.lengths.len())?;
        submitted("states", self.states.len())?;
        submitted("states", self.starts.len())?;
        submitted("states", self.resets.len())?;
        let mut projection = Projection::default();
        for port in self
            .parameters
            .iter()
            .chain(self.yields.iter().map(|(p, _)| p))
        {
            Value::read("port", &projection.port(port)?)?;
        }
        for length in &self.scope.lengths {
            Value::read("length", &projection.length(length)?)?;
        }
        for set in [&self.scope.constraints, &self.interface.entry] {
            Value::read("set(constraint, constraints)", &projection.set(set)?)?;
        }
        for start in &self.starts {
            if let Start::Literal(bits) = start {
                submitted("literal_bytes", bits.len())?;
            }
        }
        for reset in &self.resets {
            if let Reset::Literal(bits) = reset {
                submitted("literal_bytes", bits.len())?;
            }
        }
        for row in &self.rows {
            submitted("results", row.results.len())?;
            for port in &row.results {
                Value::read("port", &projection.port(port)?)?;
            }
            submitted("settings", row.attributes.settings.len())?;
            for value in row.attributes.settings.iter().flatten() {
                match value {
                    Setting::Literal(bits) | Setting::Number(_, bits) => {
                        submitted("literal_bytes", bits.len())?
                    }
                    Setting::Numbers(_, values) => {
                        submitted("setting_items", values.len())?;
                        for bits in values {
                            submitted("literal_bytes", bits.len())?;
                        }
                    }
                    Setting::Axes(axes) => submitted("axes", axes.len())?,
                    Setting::Length(d) => {
                        Value::read("dim", &projection.dim(d, 1)?)?;
                    }
                    Setting::Common(_) => (),
                }
            }
            submitted("children", row.children.len())?;
            submitted("ports", row.inputs.len())?;
        }
        Ok(())
    }
}

impl Program {
    /// Encode in memory only. The storage write switch is a separate policy.
    pub fn encode(&self, pins: &[Pin], rights: &Approvals) -> Result<Vec<u8>> {
        Pin::new(PROFILE, Some(*schema()), Codec::Se3)?.check_lock(pins)?;
        spelling::check(&self.regions)?;
        for r in &self.regions {
            r.check_submission()?;
        }
        let mut builder = Builder::default();
        let last = self.regions.len().checked_sub(1).ok_or_else(count)?;
        // Walk children in row order, retaining the submitted indices. A
        // malformed child reference is checked at its row, after settings.
        let mut pending = vec![];
        let mut open = false;
        for start in std::iter::once(last).chain(0..last) {
            pending.push((start, false));
            while let Some((i, done)) = pending.pop() {
                if builder.ids.contains_key(&i) {
                    continue;
                }
                let r = &self.regions[i];
                if !done {
                    pending.push((i, true));
                    pending.extend(
                        r.rows
                            .iter()
                            .rev()
                            .flat_map(|n| n.children.iter().rev())
                            .filter(|&&k| k < i)
                            .map(|&k| (k, false)),
                    );
                    continue;
                }
                let id = builder.region(i, r, i == last, true)?;
                let summary = &builder.submitted[&(i, id)];
                open |= summary.key_ops || summary.polymorphic;
            }
        }
        let root = builder.ids[&last];
        let entries = builder
            .records
            .iter()
            .map(|(k, v)| (*k, v.bytes()))
            .collect();
        rights.check(&entries, &builder.retained)?;
        check_program(&builder.retained[&root], open)?;
        let records = builder.records.into_values().collect::<Vec<_>>();
        let bytes = assemble(root, &records)?.encode();
        read_with_approvals(&bytes, pins, rights)?;
        Ok(bytes)
    }
}

impl Region {
    fn renumber(&self, order: &[usize]) -> Result<Self> {
        let mut p = Projection {
            numbers: Some(
                order
                    .iter()
                    .enumerate()
                    .map(|(i, &old)| (old as u64, i as u64))
                    .collect(),
            ),
        };
        let mut r = self.clone();
        let lengths = order
            .iter()
            .map(|&i| p.length(&self.scope.lengths[i]))
            .collect::<Result<Vec<_>>>()?;
        r.scope = decode::scope(&tuple(&[&list(&lengths), &p.set(&self.scope.constraints)?]));
        r.interface.entry = decode::constraints(&p.set(&self.interface.entry)?);
        for port in r
            .parameters
            .iter_mut()
            .chain(r.rows.iter_mut().flat_map(|n| &mut n.results))
            .chain(r.yields.iter_mut().map(|v| &mut v.0))
        {
            *port = decode::port(&p.port(port)?)
        }
        for s in r
            .rows
            .iter_mut()
            .flat_map(|n| &mut n.attributes.settings)
            .flatten()
        {
            if matches!(s, Setting::Length(_)) {
                *s = decode::setting(&setting(&mut p, s)?)
            }
        }
        Ok(r)
    }
}

#[cfg(test)]
mod setting_tests {
    use super::*;
    #[test]
    fn constant_with_a_default_requires_all_elements() {
        let m = meaning("core.tensor/const@1").unwrap().bytes();
        let sig = decode::signature(field(m, 4));
        let ty = Type::Tensor(
            Precision {
                element: Element::Concrete(DType::I64),
                floor: None,
                unit: None,
            },
            vec![Axis {
                dim: Dim::Literal(2),
                role: AxisRole::None,
            }],
        );
        for len in [0, 8, 15, 16, 17] {
            let bits = vec![0; len];
            let default = sum(1, &[&sum(4, &[&bits])]);
            let defaults = tuple(&[&default]);
            let mut fields = items(m).collect::<Vec<_>>();
            fields[5] = &defaults;
            let with_default = tuple(&fields);
            let mut bytes = vec![];
            for provided in [None, Some(Setting::Literal(bits))] {
                let raw = attrs(
                    &with_default,
                    &sig,
                    &Attributes {
                        settings: vec![provided],
                        instance: None,
                    },
                )
                .unwrap();
                let result = decode::setting(arg(field(field(&raw, 0), 0), 0));
                let check = super::super::operation::special(
                    "const",
                    &[],
                    std::slice::from_ref(&ty),
                    &[Some(result)],
                    &mut Default::default(),
                );
                if len == 16 {
                    assert_eq!(check, Ok(false));
                } else {
                    assert_eq!(check, Err(error("SettingInvalid", "type")));
                }
                bytes.push(raw);
            }
            assert_eq!(bytes[0], bytes[1]);
        }
    }
    #[test]
    fn rows_are_counted_before_discarding_unused_results() {
        assert_eq!(submitted("rows", 16_777_216), Ok(()));
        assert_eq!(submitted("rows", 16_777_217), Err(limit()));
    }

    #[test]
    fn submitted_limits_precede_operation_lookup_and_pruning() {
        let mut region = Region {
            rows: vec![Node::default()],
            interface: Interface {
                observations: vec![Observation::Completion],
                entry: vec![],
            },
            yields: vec![(strict(), Input::Parameter(0))],
            ..Default::default()
        };
        let error = |region: &Region| {
            Program {
                regions: vec![region.clone()],
            }
            .encode(
                &[Pin::new(PROFILE, Some(*schema()), Codec::Se3).unwrap()],
                &Approvals::default(),
            )
            .unwrap_err()
        };
        assert_eq!(error(&region), unsupported());
        region.rows[0].attributes.settings = vec![None; 257];
        assert_eq!(error(&region), limit());
        for setting in [
            Setting::Numbers(DType::U8, vec![vec![0]; 257]),
            Setting::Literal(vec![0; 65537]),
            Setting::Axes(vec![0; 257]),
            Setting::Number(DType::I64, vec![0; 65537]),
            Setting::Numbers(DType::I64, vec![vec![0; 65537]]),
        ] {
            region.rows[0].attributes.settings = vec![Some(setting)];
            assert_eq!(error(&region), limit());
        }
        region.rows[0].attributes.settings.clear();
        region.starts.push(Start::Literal(vec![1; 65537]));
        assert_eq!(error(&region), limit());
        region.starts.clear();
        region.resets.push(Reset::Literal(vec![1; 65537]));
        assert_eq!(error(&region), limit());
        region.resets.clear();
        let mut deep = Constraint::Divisible(Dim::Length(0), 2);
        for _ in 0..63 {
            deep = Constraint::Conditioned {
                left: Dim::Length(0),
                right: Dim::Length(1),
                premises: vec![deep],
            };
        }
        region.scope.constraints.push(deep);
        assert_eq!(error(&region), limit());
    }
}

#[cfg(test)]
mod elements;
