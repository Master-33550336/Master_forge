//! Build the registered primitive preimages from the pinned schema, including
//! every default, source, control rule, numeric text and possible fault.
use super::boundary::{Projection, list, option, sum, unit};
use super::*;
use crate::v3_types::*;
use std::collections::{BTreeMap, BTreeSet};

type Text = &'static str;
type Block = BTreeMap<Text, Vec<Text>>;

fn block(text: Text) -> Block {
    let mut fields = Block::new();
    let mut lines = text.lines().take_while(|s| !s.is_empty());
    while let Some(line) = lines.next() {
        let (field, raw) = line.split_once(" = ").unwrap();
        let values = if raw == "[" {
            lines
                .by_ref()
                .take_while(|l| *l != "]")
                .map(|l| l.trim().trim_end_matches(',').trim_matches('"'))
                .collect()
        } else {
            vec![raw.trim_matches('"')]
        };
        fields.insert(field, values);
    }
    fields
}
fn word(s: &str) -> [u8; 8] {
    s.parse::<u64>().unwrap().to_le_bytes()
}
fn enumeration(kind: &str, name: &str) -> Vec<u8> {
    let block = GRAMMAR.split_once(&format!("\n[type.{kind}]\n")).unwrap().1;
    let tag = block
        .lines()
        .take_while(|l| *l != "]")
        .find_map(|l| {
            let (k, n) = l.trim().strip_prefix('"')?.split_once(' ')?;
            (n.split([':', '"']).next() == Some(name)).then(|| k.parse().unwrap())
        })
        .expect("registered case");
    unit(tag)
}
fn element_type(s: &str) -> DType {
    match s {
        "bool" => DType::Bool,
        "f64" => DType::F64,
        "f32" => DType::F32,
        "f16" => DType::F16,
        "bf16" => DType::BF16,
        "i8" => DType::I8,
        "i16" => DType::I16,
        "i32" => DType::I32,
        "i64" => DType::I64,
        "u8" => DType::U8,
        "u16" => DType::U16,
        "u32" => DType::U32,
        "u64" => DType::U64,
        _ => unreachable!("registered element type"),
    }
}
#[derive(Default)]
struct Binders {
    elements: Vec<Text>,
    lengths: BTreeMap<Text, usize>,
    sources: Vec<Option<(u32, Vec<u8>)>>,
}
impl Binders {
    fn bind(&mut self, label: Text, priority: u32, source: Vec<u8>) -> usize {
        let next = self.lengths.len();
        let k = *self.lengths.entry(label).or_insert(next);
        if k == next {
            self.sources.push(None);
        }
        if self.sources[k].as_ref().is_none_or(|(p, _)| *p > priority) {
            self.sources[k] = Some((priority, source))
        }
        k
    }
    fn variable(&mut self, entry: Text) -> Vec<u8> {
        let mut pieces = entry.split(": ");
        self.elements.push(pieces.next().unwrap());
        let domain = pieces
            .next()
            .unwrap()
            .split_whitespace()
            .map(|s| boundary::dtype(element_type(s)))
            .collect::<Vec<_>>();
        let class = match pieces.next().unwrap() {
            "none" => unit(0),
            v => sum(1, &[&word(v)]),
        };
        tuple(&[&list(&domain), &class])
    }
    fn port(&mut self, entry: Text, slot: usize, result: bool) -> Vec<u8> {
        if let Some(n) = entry.strip_prefix("group ") {
            return sum(1, &[&word(n)]);
        }
        let spec = entry.strip_prefix("one ").unwrap_or(entry);
        let ty = if spec == "key" {
            Type::Key("threefry2x32".into(), 1)
        } else {
            let (elem, shape) = spec.strip_suffix(']').unwrap().split_once('[').unwrap();
            let element = if let Some(n) = self.elements.iter().position(|s| *s == elem) {
                Element::Variable(n as u64)
            } else {
                Element::Concrete(element_type(elem))
            };
            let p = Precision {
                element,
                floor: None,
                unit: None,
            };
            if shape == "*" {
                Type::Shaped(p)
            } else {
                let axes = shape
                    .split_terminator(',')
                    .enumerate()
                    .map(|(i, label)| {
                        let dim = if let Ok(n) = label.parse::<i64>() {
                            Dim::Literal(n)
                        } else {
                            let kind = if result { 2 } else { 0 };
                            let path = tuple(&[&(i as u64).to_le_bytes()]);
                            let source = sum(kind, &[&(slot as u64).to_le_bytes(), &path]);
                            Dim::Length(self.bind(label, kind, source) as u64)
                        };
                        Axis {
                            dim,
                            role: AxisRole::None,
                        }
                    })
                    .collect();
                Type::Tensor(p, axes)
            }
        };
        let port = Port {
            ty,
            role: Role::Value,
            name: None,
        };
        sum(
            0,
            &[&Projection::default().port(&port).expect("registered port")],
        )
    }
    fn setting(&mut self, slot: usize, entry: Text) -> (Vec<u8>, Vec<u8>) {
        let mut parts = entry.split(": ");
        let mut spec = parts.nth(1).unwrap().split_whitespace();
        let ty = match spec.next().unwrap() {
            "number" => {
                let d = boundary::dtype(element_type(spec.next().unwrap()));
                let mut bound = || {
                    option(
                        spec.next()
                            .filter(|v| *v != "none")
                            .map(|n| n.parse::<i64>().unwrap().to_le_bytes())
                            .as_ref()
                            .map(<[u8; 8]>::as_slice),
                    )
                };
                sum(0, &[&d, &bound(), &bound()])
            }
            "numbers" => sum(1, &[&boundary::dtype(element_type(spec.next().unwrap()))]),
            "axes" => unit(2),
            "length" => {
                let k = self.bind(
                    spec.next().unwrap(),
                    1,
                    sum(1, &[&(slot as u64).to_le_bytes()]),
                );
                sum(3, &[&(k as u64).to_le_bytes()])
            }
            "literal" => unit(4),
            _ => unreachable!("registered setting type"),
        };
        let presence = match parts.next().unwrap() {
            "required" => unit(0),
            "optional" => unit(2),
            _ => unreachable!("registered presence"),
        };
        (ty, presence)
    }
    fn signature(mut self, fields: &Block) -> (Vec<u8>, Vec<u8>) {
        let elements = fields["elements"]
            .iter()
            .map(|s| self.variable(s))
            .collect::<Vec<_>>();
        let operands = fields["operands"]
            .iter()
            .enumerate()
            .map(|(i, s)| self.port(s, i, false))
            .collect::<Vec<_>>();
        let results = fields["results"]
            .iter()
            .enumerate()
            .map(|(i, s)| {
                if let Some((port, n)) = s.split_once(": ") {
                    let one = self.port(port, i, true);
                    sum(2, &[wire::arg(&one, 0), &definitions::expr(n)])
                } else {
                    self.port(s, i, true)
                }
            })
            .collect::<Vec<_>>();
        let (settings, defaults): (Vec<_>, Vec<_>) = fields["settings"]
            .iter()
            .enumerate()
            .map(|(i, s)| self.setting(i, s))
            .unzip();
        let sources = self
            .sources
            .into_iter()
            .map(|x| tuple(&[&x.unwrap().1]))
            .collect::<Vec<_>>();
        let (kind, n) = fields["children"][0].split_once(' ').unwrap();
        let children = sum(u32::from(kind == "at_least"), &[&word(n)]);
        let signature = tuple(&[
            &list(&elements),
            &list(&operands),
            &list(&results),
            &list(&settings),
            &list(&sources),
            &tuple(&[]),
            &children,
        ]);
        (signature, list(&defaults))
    }
}
fn pairs(f: &Block) -> Vec<u8> {
    list(
        &f["commutes"]
            .iter()
            .map(|s| {
                let (a, b) = s.split_once(' ').unwrap();
                tuple(&[&[a.parse().unwrap()], &[b.parse().unwrap()]])
            })
            .collect::<Vec<_>>(),
    )
}
fn builtin(f: Block) -> (String, Record) {
    let d = f["dialect"][0];
    let name = f["name"][0];
    let version = f["version"][0].parse::<u32>().unwrap();
    let full = format!("{d}/{name}@{version}");
    let (sig, defaults) = Binders::default().signature(&f);
    let effects = tuple(&[
        &tuple(&[]),
        &[u8::from(f["total"][0] == "true")],
        &[1],
        &unit(0),
        &enumeration("control", f["control"][0]),
    ]);
    let faults = f["faults"]
        .iter()
        .map(|s| enumeration("fault", s))
        .collect::<Vec<_>>();
    let rules = tuple(&[f["text"][0].as_bytes(), &list(&faults)]);
    let record = Record::encode(
        Tag::Meaning,
        &[
            d.as_bytes(),
            name.as_bytes(),
            &version.to_le_bytes(),
            &sig,
            &defaults,
            &sum(0, &[full.as_bytes()]),
            &enumeration("flow", f["flow"][0]),
            &effects,
            &enumeration("nan", f["nan"][0]),
            &enumeration("numerics", f["numerics"][0]),
            &pairs(&f),
            &rules,
            &sum(1, &[full.as_bytes()]),
            &unit(0),
            &unit(0),
            &tuple(&[]),
        ],
    )
    .expect("well-formed primitive");
    (full, record)
}
static PRIMITIVES: LazyLock<BTreeMap<String, Record>> = LazyLock::new(|| {
    GRAMMAR
        .split("\n[[primitive]]\n")
        .skip(1)
        .map(block)
        .map(builtin)
        .collect()
});
/// Look up the full, versioned builtin name. Its record is pinned to this profile.
pub fn primitive(name: &str) -> Option<&'static Record> {
    PRIMITIVES.get(name)
}

mod definitions;
/// Look up a published meaning by its qualified name in this profile.
pub fn meaning(name: &str) -> Option<&'static Record> {
    primitive(name).or_else(|| definitions::REGISTERED.meanings.get(name))
}
/// Names select a writer's built-in. On input only the digest grants use.
pub(super) fn published() -> impl Iterator<Item = (Text, &'static [u8])> {
    definitions::SOURCE
        .split("\ndefinition ")
        .skip(1)
        .take(27)
        .map(|d| {
            let name = d.lines().next().unwrap();
            (name, definitions::REGISTERED.meanings[name].bytes())
        })
}

pub(super) fn registered(id: &Digest) -> bool {
    static IDS: LazyLock<BTreeSet<Digest>> = LazyLock::new(|| {
        PRIMITIVES
            .values()
            .chain(definitions::REGISTERED.meanings.values())
            .map(|m| *m.digest())
            .collect()
    });
    IDS.contains(id)
}

pub(super) fn stopping_rule(name: &str) -> Option<&'static str> {
    static RULES: LazyLock<BTreeMap<String, Text>> = LazyLock::new(|| {
        GRAMMAR
            .split("\n[[primitive]]\n")
            .skip(1)
            .map(block)
            .map(|f| {
                (
                    format!("{}/{}@{}", f["dialect"][0], f["name"][0], f["version"][0]),
                    f["stops"][0],
                )
            })
            .collect()
    });
    RULES.get(name).copied()
}

pub(super) fn body_record(k: &exchange::Key) -> Option<&'static Record> {
    definitions::REGISTERED.records.get(k)
}

#[cfg(test)]
pub(super) use definitions::{expr as test_expression, instruction as test_instruction};
