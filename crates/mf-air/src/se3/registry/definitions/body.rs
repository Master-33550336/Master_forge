//! Resolve the named regions in the definition file. A region with no
//! strict row can have a second projection when used as a passthrough arm.
use super::*;
use wire::{arg, field, tag};

type Ref = (Vec<u8>, Vec<u8>);
fn reference(kind: Tag, digest: &Digest, port: usize) -> Vec<u8> {
    tuple(&[&unit(kind as u32), digest, &(port as u64).to_le_bytes()])
}
fn parameter(records: &mut BTreeMap<exchange::Key, Record>, i: usize, port: Vec<u8>) -> Ref {
    let record = Record::encode(Tag::Parameter, &[&(i as u64).to_le_bytes(), &port]).unwrap();
    let from = reference(Tag::Parameter, record.digest(), 0);
    records.insert((Tag::Parameter, *record.digest()), record);
    (port, from)
}
fn bind(b: &mut Binders, spec: Text) -> (Text, Vec<u8>) {
    let (name, spec) = spec.split_once(": ").unwrap();
    let elem = spec.split('[').next().unwrap();
    if elem.len() == 1 && !b.elements.contains(&elem) {
        b.elements.push(elem)
    }
    let encoded = b.port(spec, 0, false);
    (name, arg(&encoded, 0).to_vec())
}
fn attrs(settings: Text, p: &Record, b: &Binders) -> Vec<u8> {
    let types = wire::items(field(field(p.bytes(), 4), 3));
    let mut entries = vec![];
    for (setting, ty) in args(settings).into_iter().zip(types) {
        let value = match tag(ty) {
            0 => {
                let d = arg(ty, 0);
                let bits = match tag(d) {
                    8 => word(setting).to_vec(),
                    11 => vec![setting.parse().unwrap()],
                    12 => vec![u8::from(setting == "true")],
                    _ => unreachable!("integer settings of registered bodies"),
                };
                sum(0, &[&tuple(&[d, &bits])])
            }
            3 => sum(3, &[&sum(0, &[&(b.lengths[setting] as u64).to_le_bytes()])]),
            4 => {
                let (ty, values) = setting.split_once(' ').unwrap();
                if ty == "common" {
                    sum(5, &[&enumeration("common", values)])
                } else {
                    let size = element_type(ty).bits().div_ceil(8) as usize;
                    let mut bits = vec![];
                    for v in values.split_whitespace() {
                        bits.extend(&word(v)[..size])
                    }
                    sum(4, &[&bits])
                }
            }
            _ => unreachable!("registered settings"),
        };
        entries.push(sum(1, &[&value]));
    }
    tuple(&[&list(&entries), &unit(0)])
}

fn element(port: &[u8]) -> &[u8] {
    field(arg(field(port, 0), 0), 0)
}
fn concrete(element: &[u8]) -> Option<u32> {
    (tag(element) == 0).then(|| tag(arg(element, 0)))
}
fn stopping(rule: Text, inputs: &[Ref], results: &[(Text, Vec<u8>)], children: bool) -> bool {
    match rule {
        "0" => false,
        "1" => true,
        "children" => children,
        "integers" => concrete(element(&inputs[0].0)).is_none_or(|d| (4..=11).contains(&d)),
        "cast" => {
            let source = element(&inputs[0].0);
            let target = element(&results[0].1);
            source != target
                && concrete(source) != Some(12)
                && !matches!(
                    (concrete(source), concrete(target)),
                    (Some(0..=3), Some(0..=3))
                )
        }
        _ => unreachable!("registered stopping rule"),
    }
}

pub(super) struct Bodies {
    pub(super) records: BTreeMap<exchange::Key, Record>,
    regions: BTreeMap<Text, Text>,
    built: BTreeMap<(Text, bool), (Digest, bool)>,
    operations: BTreeMap<Text, (&'static Record, Text)>,
}
impl Bodies {
    pub(super) fn new() -> Self {
        let regions = SOURCE
            .split("\nregion ")
            .skip(1)
            .map(|body| (body.split_once('(').unwrap().0, body))
            .collect();
        let operations = GRAMMAR
            .split("\n[[primitive]]\n")
            .skip(1)
            .map(block)
            .filter(|f| f["version"][0] == "1")
            .map(|f| {
                let name = f["name"][0];
                let m = primitive(&format!("{}/{name}@1", f["dialect"][0])).unwrap();
                (name, (m, f["stops"][0]))
            })
            .collect();
        Self {
            records: BTreeMap::new(),
            regions,
            built: BTreeMap::new(),
            operations,
        }
    }
    pub(super) fn root(&mut self, name: Text, force: bool) -> Digest {
        self.build(name, force).0
    }
    fn build(&mut self, name: Text, force: bool) -> (Digest, bool) {
        if let Some(entry) = self.built.get(&(name, force)) {
            return *entry;
        }
        let mut lines = self.regions[name]
            .lines()
            .take_while(|l| !l.is_empty() && !l.starts_with('#'));
        let (params, yields) = lines.next().unwrap().split_once(" -> ").unwrap();
        let mut b = Binders::default();
        let mut bindings = BTreeMap::new();
        let mut parameters = Vec::new();
        for (i, s) in args(arguments(params)).into_iter().enumerate() {
            let (label, port) = bind(&mut b, s);
            parameters.push(port.clone());
            bindings.insert(label, parameter(&mut self.records, i, port));
        }
        let strict_port = Projection::default()
            .port(&Port {
                ty: Type::Token(Channel::Strict),
                role: Role::Value,
                name: None,
            })
            .unwrap();
        let mut token = parameter(&mut self.records, parameters.len(), strict_port.clone()).1;
        let mut strict = force;
        for line in lines {
            let (lhs, rhs) = line.split_once(" = ").unwrap();
            let (op, operands) = rhs.split_once('(').unwrap();
            let (op, children) = op
                .split_once('{')
                .map_or((op, ""), |(op, c)| (op, c.strip_suffix('}').unwrap()));
            let (op, settings) = op
                .split_once('[')
                .map_or((op, ""), |(op, s)| (op, s.strip_suffix(']').unwrap()));
            let (m, rule) = self.operations[op];
            let mut results = args(lhs)
                .into_iter()
                .map(|s| bind(&mut b, s))
                .collect::<Vec<_>>();
            let mut inputs = args(operands.strip_suffix(')').unwrap())
                .into_iter()
                .map(|s| bindings[s].clone())
                .collect::<Vec<_>>();
            let children = args(children);
            let child_strict = children.iter().any(|name| self.build(name, false).1);
            let ids = children
                .into_iter()
                .map(|c| self.root(c, op == "cond" && child_strict).to_vec())
                .collect::<Vec<_>>();
            let needs = stopping(rule, &inputs, &results, child_strict);
            if needs {
                strict = true;
                inputs.push((strict_port.clone(), token.clone()));
                results.push(("", strict_port.clone()));
            }
            let outputs = tuple(
                &results
                    .iter()
                    .map(|(_, v)| v.as_slice())
                    .collect::<Vec<_>>(),
            );
            let refs = tuple(&inputs.iter().map(|(_, v)| v.as_slice()).collect::<Vec<_>>());
            let d = Record::encode(
                Tag::Node,
                &[
                    m.digest(),
                    &outputs,
                    &attrs(settings, m, &b),
                    &list(&ids),
                    &refs,
                ],
            )
            .unwrap();
            self.records.insert((Tag::Meaning, *m.digest()), m.clone());
            self.records.insert((Tag::Node, *d.digest()), d.clone());
            for (i, (label, ty)) in results.into_iter().enumerate() {
                let from = reference(Tag::Node, d.digest(), i);
                if label.is_empty() {
                    token = from;
                } else {
                    bindings.insert(label, (ty, from));
                }
            }
        }
        let mut outputs = args(yields)
            .into_iter()
            .map(|s| {
                let (p, r) = &bindings[s];
                tuple(&[p, r])
            })
            .collect::<Vec<_>>();
        if strict {
            outputs.push(tuple(&[&strict_port, &token]));
            parameters.push(strict_port);
        }
        let empty = tuple(&[]);
        let lengths = list(&vec![sum(0, &[&unit(0)]); b.lengths.len()]);
        let scope = tuple(&[&lengths, &empty]);
        let interface = tuple(&[&list(&vec![unit(0); outputs.len()]), &empty]);
        let region = Record::encode(
            Tag::Region,
            &[
                &list(&parameters),
                &scope,
                &empty,
                &empty,
                &empty,
                &interface,
                &list(&outputs),
            ],
        )
        .unwrap();
        let entry = (*region.digest(), strict);
        self.records.insert((Tag::Region, entry.0), region);
        self.built.insert((name, force), entry);
        entry
    }
}
