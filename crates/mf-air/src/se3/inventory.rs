//! Explicit conversion of checked inventory rows (§16). The old segment,
//! its lock and its identity are never modified by this projection.
use super::*;
use crate::v3_types::*;
use crate::{AirBuilder, Kind, Op};
use std::collections::{BTreeMap, BTreeSet};

/// The order of external parameters and the state declarations belong to
/// the producing design. They cannot be recovered from a sorted digest table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum External {
    Input(u32),
    Weight {
        slot: u32,
        instance: u32,
    },
    State {
        name: String,
        law: StateLaw,
        delay: u64,
        start: Start,
        reset: Reset,
        yield_index: u64,
    },
}
fn unsupported() -> Error {
    error("Unsupported", "operation")
}
fn missing() -> Error {
    error("PortMismatch", "role")
}
fn state() -> Error {
    error("StateMisused", "state")
}
fn dangling() -> Error {
    error("Dangling", "port")
}

#[derive(Default)]
struct Lengths {
    ids: BTreeMap<String, u64>,
    scope: Scope,
}
impl Lengths {
    fn id(&mut self, s: &str) -> u64 {
        let next = self.ids.len() as u64;
        *self.ids.entry(s.to_owned()).or_insert_with(|| {
            self.scope.lengths.push(Length::Open(None));
            next
        })
    }
    fn bounded(&mut self, x: &crate::BoundedDim) -> Result<Box<Dim>> {
        let id = self.id(&x.name);
        let r = Range {
            low: Dim::Literal(x.min.into()),
            high: Some(Dim::Literal(x.max.into())),
        };
        let l = &mut self.scope.lengths[id as usize];
        if matches!(l,Length::Open(Some(old)) if *old!=r) {
            return Err(error("ShapeMismatch", "shape"));
        }
        *l = Length::Open(Some(r));
        Ok(Box::new(Dim::Length(id)))
    }
    fn dim(&mut self, d: &crate::Dim) -> Result<Dim> {
        use crate::Dim as D;
        Ok(match d {
            D::Var(s) => Dim::Length(self.id(s)),
            D::Lit(n) => Dim::Literal((*n).into()),
            D::Add(x, y) => Dim::Add(Box::new(self.dim(x)?), Box::new(self.dim(y)?)),
            D::Scale(k, x) => Dim::Scale(*k, Box::new(self.dim(x)?)),
            D::FloorDiv(x, n) => Dim::Quotient(
                Box::new(self.dim(x)?),
                n.get().try_into().map_err(|_| unsupported())?,
            ),
            D::Mod(x, n) => Dim::Remainder(
                Box::new(self.dim(x)?),
                n.get().try_into().map_err(|_| unsupported())?,
            ),
            D::Product(x, y) => Dim::Product(self.bounded(x)?, self.bounded(y)?),
        })
    }
    fn ty(&mut self, t: &crate::Type) -> Result<Type> {
        use crate::Type as T;
        let precision = |p: &crate::Precision| Precision {
            element: Element::Concrete(p.requested),
            floor: p.floor,
            unit: p.unit.clone(),
        };
        Ok(match t {
            T::Tensor(p, a) => Type::Tensor(
                precision(p),
                a.iter()
                    .map(|x| {
                        Ok(Axis {
                            role: AxisRole::None,
                            dim: self.dim(x)?,
                        })
                    })
                    .collect::<Result<_>>()?,
            ),
            T::Scalar(p) => Type::Tensor(precision(p), vec![]),
            T::Key(s, v) => Type::Key(s.clone(), (*v).into()),
            T::State(t) => Type::State(Box::new(self.ty(t)?)),
            T::Tuple(parts) => {
                Type::Tuple(parts.iter().map(|t| self.ty(t)).collect::<Result<_>>()?)
            }
            T::Token(name) => Type::Token(Channel::Named(name.clone())),
            _ => return Err(unsupported()),
        })
    }
    fn ports(&mut self, t: &crate::Type, role: Role) -> Result<Vec<Port>> {
        let mut work = vec![t];
        let mut ports = vec![];
        while let Some(t) = work.pop() {
            if let crate::Type::Tuple(v) = t {
                work.extend(v.iter().rev())
            } else {
                ports.push(Port {
                    ty: self.ty(t)?,
                    role,
                    name: None,
                })
            }
        }
        Ok(ports)
    }
}
fn number(n: u64) -> Setting {
    Setting::Number(DType::U64, n.to_le_bytes().to_vec())
}
fn axes(mask: u32) -> Setting {
    Setting::Axes((0..32).filter(|i| mask & (1u32 << i) != 0).collect())
}
fn attributes(op: &Op, carry: usize) -> Result<Attributes> {
    let [w, instance] = op.words;
    let name = op.def.name.as_str();
    let mut attr = Attributes {
        instance: matches!(name, "call" | "scan").then_some(instance.into()),
        ..Default::default()
    };
    let slot = |i| Setting::Number(DType::U8, vec![i]);
    let settings = match name {
        "const" => {
            let (p, dims) = match &op.ty {
                crate::Type::Scalar(p) => (p, &[][..]),
                crate::Type::Tensor(p, a) => (p, a.as_slice()),
                _ => return Err(unsupported()),
            };
            let size = usize::from(p.requested.bits().div_ceil(8));
            if size > 4 {
                return Err(unsupported());
            }
            let mut count = 1u64;
            for d in dims {
                let crate::Dim::Lit(n) = d else {
                    return Err(error("SettingInvalid", "type"));
                };
                count = count.checked_mul(u64::from(*n)).ok_or_else(limit)?;
            }
            if count > wire::limit_named("literal_bytes") / size as u64 {
                return Err(limit());
            }
            vec![Setting::Literal(
                w.to_le_bytes()[..size].repeat(count as usize),
            )]
        }
        "roll" => vec![
            slot(w as u8),
            Setting::Number(DType::I32, ((w as i32) >> 8).to_le_bytes().to_vec()),
        ],
        "reduce_max" | "reduce_sum" => vec![axes(w)],
        "broadcast" => vec![axes(w & 65535), axes(w >> 16)],
        "transpose" => {
            let n = match &op.ty {
                crate::Type::Tensor(_, dims) => dims.len(),
                _ => 0,
            };
            if n > 8 {
                return Err(error("SettingInvalid", "type"));
            }
            vec![Setting::Numbers(
                DType::U8,
                (0..n).map(|i| vec![((w >> (4 * i)) & 15) as u8]).collect(),
            )]
        }
        "rng_split" => vec![number(w.into())],
        "scan" => {
            let Some(crate::Control::Scan { axis, reverse, .. }) = &op.control else {
                return Err(unsupported());
            };
            vec![
                number(carry as u64),
                number(1),
                slot((*axis).try_into().map_err(|_| unsupported())?),
                Setting::Number(DType::Bool, vec![u8::from(*reverse)]),
            ]
        }
        "while" => {
            let Some(crate::Control::While { maximum, .. }) = &op.control else {
                return Err(unsupported());
            };
            vec![number(carry as u64), number(*maximum)]
        }
        _ => vec![],
    };
    attr.settings = settings.into_iter().map(Some).collect();
    Ok(attr)
}
type Wires = Vec<(Port, Input)>;
fn external(op: &Op, binding: &External) -> Option<Role> {
    let slot = op.words[0];
    match (op.def.name.as_str(), &op.role, binding) {
        ("input", crate::Role::Value, External::Input(i)) if *i == slot => Some(Role::Input),
        ("weight", role, External::Weight { slot: i, instance })
            if *i == slot
                && (*role == crate::Role::Value
                    || *role
                        == crate::Role::Parameter {
                            slot,
                            instance: *instance,
                        }) =>
        {
            Some(Role::Parameter {
                slot: slot.into(),
                instance: (*instance).into(),
            })
        }
        (
            "state_in" | "state_out",
            crate::Role::State(s),
            External::State {
                name, law, delay, ..
            },
        ) if name == s => Some(Role::State {
            law: *law,
            delay: *delay,
        }),
        _ => None,
    }
}
fn connect(r: &mut Region, ports: Vec<Port>) -> Wires {
    ports
        .into_iter()
        .map(|p| {
            let id = Input::Parameter(r.parameters.len());
            r.parameters.push(p.clone());
            (p, id)
        })
        .collect()
}
struct Conversion<'a> {
    b: &'a AirBuilder,
    ext: &'a [External],
    regions: BTreeMap<usize, usize>,
    program: Program,
}
impl Conversion<'_> {
    fn region(&mut self, root: usize, main: bool) -> Result<()> {
        let rows = self.b.rows();
        let Kind::Region(params) = &rows[root].kind else {
            return Err(unsupported());
        };
        let mut work = rows[root].links.clone();
        let mut used = BTreeSet::new();
        while let Some(i) = work.pop() {
            if used.insert(i) {
                work.extend_from_slice(&rows[i].links[rows[i].regions..])
            }
        }
        let mut lengths = Lengths::default();
        let mut r = Region::default();
        let mut values = BTreeMap::<usize, Wires>::new();
        let mut declared = vec![];
        for t in params {
            declared.push(connect(&mut r, lengths.ports(t, Role::Value)?))
        }
        if main {
            for binding in self.ext {
                let mut selected = None;
                for &i in &used {
                    let Kind::Op(op) = &rows[i].kind else {
                        return Err(unsupported());
                    };
                    if op.def.name == "state_out" {
                        continue;
                    }
                    let Some(role) = external(op, binding) else {
                        continue;
                    };
                    let ports = lengths.ports(&op.ty, role)?;
                    if selected.is_none() {
                        if let External::State {
                            start,
                            reset,
                            yield_index,
                            ..
                        } = binding
                        {
                            r.states.push(StateLink {
                                parameter: r.parameters.len() as u64,
                                yield_index: *yield_index,
                            });
                            r.starts.push(start.clone());
                            r.resets.push(reset.clone());
                        }
                        selected = Some(connect(&mut r, ports.clone()))
                    }
                    let wires = selected.as_ref().unwrap();
                    if !wires.iter().map(|v| &v.0).eq(&ports)
                        || values.insert(i, wires.clone()).is_some()
                    {
                        return Err(missing());
                    }
                }
                if selected.is_none() {
                    return Err(missing());
                }
            }
        }
        for i in used {
            let row = &rows[i];
            let Kind::Op(op) = &row.kind else {
                return Err(unsupported());
            };
            let name = op.def.name.as_str();
            let e = crate::registry::entry(name, op.def.version.into()).ok_or_else(unsupported)?;
            e.definition
                .check_registration(&op.def)
                .map_err(|_| unsupported())?;
            if !e.reference {
                return Err(unsupported());
            }
            let (children, args) = row.links.split_at(row.regions);
            let mut inputs = vec![];
            for arg in args {
                inputs.extend_from_slice(values.get(arg).ok_or_else(dangling)?)
            }
            let wires = match name {
                "weight" | "input" | "state_in" => {
                    if !values.contains_key(&i) {
                        return Err(if name == "state_in" {
                            state()
                        } else {
                            missing()
                        });
                    }
                    continue;
                }
                "param" => declared
                    .get(op.words[0] as usize)
                    .ok_or_else(dangling)?
                    .clone(),
                "tuple" => inputs,
                "proj" => {
                    let crate::Type::Tuple(parts) =
                        self.b.value_type(args[0]).map_err(|_| dangling())?
                    else {
                        return Err(dangling());
                    };
                    let mut cursor = 0;
                    let mut part = None;
                    for (j, t) in parts.iter().enumerate() {
                        let next = cursor + lengths.ports(t, Role::Value)?.len();
                        if j == op.words[0] as usize {
                            part = Some(inputs.get(cursor..next).ok_or_else(dangling)?.to_vec());
                            break;
                        }
                        cursor = next;
                    }
                    part.ok_or_else(dangling)?
                }
                _ => {
                    let role = match &op.role {
                        crate::Role::Value => Role::Value,
                        crate::Role::State(_) if name == "state_out" => {
                            let role = self
                                .ext
                                .iter()
                                .find_map(|b| external(op, b))
                                .ok_or_else(state)?;
                            if !matches!((&op.control,role),(Some(crate::Control::State{delay}),Role::State{delay:d,..})if u64::from(*delay)==d)
                            {
                                return Err(state());
                            }
                            role
                        }
                        crate::Role::Decay => Role::Decay,
                        crate::Role::RuleState => Role::RuleState,
                        crate::Role::Buffer => Role::Buffer,
                        _ => return Err(missing()),
                    };
                    let results = lengths.ports(&op.ty, role)?;
                    let operation = registered(name).ok_or_else(unsupported)?;
                    let carries = match &op.control {
                        Some(
                            crate::Control::While { carry, .. }
                            | crate::Control::Scan { carry, .. },
                        ) => args
                            .get(..*carry)
                            .ok_or_else(dangling)?
                            .iter()
                            .map(|k| values[k].len())
                            .sum(),
                        _ => 0,
                    };
                    let n = r.rows.len();
                    r.rows.push(Node {
                        operation: operation.to_owned(),
                        results: results.clone(),
                        inputs: inputs.iter().map(|v| v.1).collect(),
                        attributes: attributes(op, carries)?,
                        children: children
                            .iter()
                            .map(|i| self.regions.get(i).copied().ok_or_else(dangling))
                            .collect::<Result<_>>()?,
                    });
                    results
                        .into_iter()
                        .enumerate()
                        .map(|(j, p)| (p, Input::Result(n, j)))
                        .collect()
                }
            };
            values.insert(i, wires);
        }
        for name in &rows[root].links {
            for (port, wire) in values.get(name).ok_or_else(dangling)? {
                let mut p = port.clone();
                if matches!(p.role, Role::Input | Role::Parameter { .. }) {
                    p.role = Role::Value
                }
                r.yields.push((p, *wire));
                r.interface.observations.push(Observation::Completion);
            }
        }
        r.scope = lengths.scope;
        self.regions.insert(root, self.program.regions.len());
        self.program.regions.push(r);
        Ok(())
    }
}
impl Program {
    /// Validate the original design, including unused rows. The external
    /// parameters follow any positional parameters of the root.
    pub fn from_inventory(b: &AirBuilder, root: usize, external: &[External]) -> Result<Self> {
        let checked = b.checked(root).map_err(|_| unsupported())?;
        let mut c = Conversion {
            b: &checked,
            ext: external,
            regions: BTreeMap::new(),
            program: Program::default(),
        };
        for (i, row) in checked.rows().iter().enumerate() {
            if matches!(row.kind, Kind::Region(_)) {
                c.region(i, i + 1 == checked.rows().len())?
            }
        }
        if !matches!(
            checked.rows().last().map(|r| &r.kind),
            Some(Kind::Region(_))
        ) {
            return Err(unsupported());
        }
        Ok(c.program)
    }
}

fn registered(name: &str) -> Option<&'static str> {
    static OPERATIONS: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
        GRAMMAR
            .split_once("\n[inventory]\n")
            .unwrap()
            .1
            .lines()
            .filter_map(|line| {
                let (key, entry) = line
                    .trim()
                    .strip_prefix('"')?
                    .trim_end_matches("\",")
                    .split_once(": ")?;
                let id = entry
                    .strip_prefix("primitive ")
                    .or_else(|| entry.strip_prefix("definition "))?;
                Some((key, id))
            })
            .collect()
    });
    OPERATIONS.get(name).copied()
}
