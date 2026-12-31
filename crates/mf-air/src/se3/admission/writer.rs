//! Submit data ports in evaluation order. Children precede their users,
//! the last region is the program. Strict ports are derived, never supplied.
use super::*;
use boundary::{Projection, list, option, sum, unit};
use exchange::Key;
use operation::Row;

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
    boundaries: BTreeMap<Digest, region::Summary>,
    signatures: BTreeMap<Digest, Signature>,
    ids: Vec<Digest>,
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
            if !self.boundaries.contains_key(&body) {
                let tree = assemble(body, &[])?;
                let summaries = regions(&tree, false)?;
                self.boundaries.extend(summaries);
            }
        }
        self.signatures.insert(*rec.digest(), sig);
        self.insert(rec.clone());
        Ok(rec)
    }
    // An otherwise non-strict child of a forced branch has a passthrough.
    // Its uses outside that branch still refer to the unmodified child.
    fn force(&mut self, id: Digest) -> Result<Digest> {
        if self.boundaries[&id].token {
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
        let mut summary = self.boundaries[&id].clone();
        summary.token = true;
        self.boundaries.insert(new, summary);
        Ok(new)
    }

    fn region(&mut self, r: &Region, root: bool, first: bool) -> Result<Digest> {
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
        boundary.scope.validate(&boundary.entry)?;
        let token = self.insert(Record::parameter(ids.len() as u64, &strict())?);
        let mut chain = Reference((Tag::Parameter, token), 0);
        let mut takes_token = false;
        let mut nodes = vec![];
        let mut literals = vec![];
        let resolve = |source: Input, nodes: &[Digest]| -> Result<(Reference, Type)> {
            Ok(match source {
                Input::Parameter(i) => (
                    Reference((Tag::Parameter, *ids.get(i).ok_or_else(dangling)?), 0),
                    r.parameters[i].ty.clone(),
                ),
                Input::Result(i, k) => (
                    Reference((Tag::Node, *nodes.get(i).ok_or_else(dangling)?), k),
                    r.rows[i].results.get(k).ok_or_else(dangling)?.ty.clone(),
                ),
            })
        };
        for n in &r.rows {
            if n.results.iter().any(|x| ports::strict(&x.ty)) {
                return Err(order());
            }
            let op = self.register(&n.operation)?;
            let m = op.bytes();
            let name = text(field(m, 2));
            let mut children = n
                .children
                .iter()
                .map(|i| self.ids.get(*i).copied().ok_or_else(dangling))
                .collect::<Result<Vec<_>>>()?;
            if matches!(name, "switch" | "while")
                || name == "cond" && children.iter().any(|i| self.boundaries[i].strict)
            {
                for child in &mut children {
                    *child = self.force(*child)?
                }
            }
            let sig = &self.signatures[op.digest()];
            let attributes = attrs(m, sig, &n.attributes)?;
            let settings = settings::check(
                m,
                sig,
                &attributes,
                &n.results,
                &r.scope,
                &r.interface.entry,
                !children.is_empty(),
            )?;
            let semantics = field(m, 13);
            let row = Row {
                m,
                sig,
                settings: &settings,
                children: children.iter().map(|id| &self.boundaries[id]).collect(),
                body: (tag(semantics) == 2).then(|| &self.boundaries[&digest(arg(semantics, 0))]),
            };
            row.counts(n.inputs.len(), n.results.len())?;
            let mut refs = vec![];
            let mut args = vec![];
            for &source in &n.inputs {
                let (reference, ty) = resolve(source, &nodes)?;
                refs.push(reference.bytes());
                args.push(ty)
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
            let (_, stops) = row.check(&args, &results, &boundary, literal)?;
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
            let required = stops.any()
                || field(effects, 2) == [0]
                || items(field(effects, 0)).next().is_some()
                || row.children.iter().any(|c| c.token);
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
                    op.digest(),
                    &p.ports(&out)?,
                    &attributes,
                    &list(&children),
                    &list(&refs),
                ],
            )?);
            if required {
                chain = Reference((Tag::Node, d), results.len())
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
            let (id, _) = resolve(*source, &nodes)?;
            yields.push(tuple(&[&p.port(port)?, &id.bytes()]));
        }
        if takes_token {
            parameters.push(strict());
            observations.push(unit(0));
            yields.push(tuple(&[&p.port(&strict())?, &chain.bytes()]));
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
                &list(&states),
                &list(&starts),
                &list(&resets),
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
            &self.boundaries,
            root,
            false,
        )?;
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
                return self.region(&r.renumber(&indices)?, root, false);
            }
        }
        self.boundaries.insert(id, summary);
        self.ids.push(id);
        Ok(id)
    }
}
impl Program {
    /// Encode in memory only. The storage write switch is a separate policy.
    pub fn encode(&self, pins: &[Pin], rights: &Approvals) -> Result<Vec<u8>> {
        Pin::new(PROFILE, Some(*schema()), Codec::Se3)?.check_lock(pins)?;
        let mut builder = Builder::default();
        for (i, r) in self.regions.iter().enumerate() {
            builder.region(r, i + 1 == self.regions.len(), true)?;
        }
        let root = *builder.ids.last().ok_or_else(count)?;
        let entries = builder
            .records
            .iter()
            .map(|(k, v)| (*k, v.bytes()))
            .collect();
        rights.check(&entries, &builder.boundaries)?;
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
}
