//! Projections of the typed declarations. The number of a length belongs
//! to its enclosing scope. A boundary gives it a local first-use number.
use super::*;
use crate::v3_types::*;
use std::collections::BTreeMap;

pub(super) fn sum(k: u32, fields: &[&[u8]]) -> Vec<u8> {
    let mut bytes = k.to_le_bytes().to_vec();
    bytes.extend(tuple(fields));
    bytes
}
pub(super) fn unit(k: u32) -> Vec<u8> {
    sum(k, &[])
}
pub(super) fn option(b: Option<&[u8]>) -> Vec<u8> {
    b.map_or_else(|| unit(0), |x| sum(1, &[x]))
}
pub(super) fn list(entries: &[Vec<u8>]) -> Vec<u8> {
    tuple(&entries.iter().map(Vec::as_slice).collect::<Vec<_>>())
}
pub(super) fn dtype(d: DType) -> Vec<u8> {
    unit(match d {
        DType::F64 => 0,
        DType::F32 => 1,
        DType::BF16 => 2,
        DType::F16 => 3,
        DType::I64 => 4,
        DType::I32 => 5,
        DType::I16 => 6,
        DType::I8 => 7,
        DType::U64 => 8,
        DType::U32 => 9,
        DType::U16 => 10,
        DType::U8 => 11,
        DType::Bool => 12,
        DType::F8E4M3 => 13,
        DType::F8E5M2 => 14,
    })
}
fn precision(p: &Precision) -> Vec<u8> {
    let element = match p.element {
        Element::Concrete(d) => sum(0, &[&dtype(d)]),
        Element::Variable(k) => sum(1, &[&k.to_le_bytes()]),
    };
    tuple(&[
        &element,
        &option(p.floor.map(dtype).as_deref()),
        &option(p.unit.as_deref().map(str::as_bytes)),
    ])
}
fn role(r: Role) -> Vec<u8> {
    match r {
        Role::Value => unit(0),
        Role::Input => unit(1),
        Role::Output => unit(2),
        Role::Parameter { slot, instance } => {
            sum(3, &[&slot.to_le_bytes(), &instance.to_le_bytes()])
        }
        Role::Buffer => unit(4),
        Role::State { law, delay } => {
            let law = match law {
                StateLaw::Recurrent => unit(0),
                StateLaw::Append(i) => sum(1, &[&[i]]),
            };
            sum(5, &[&law, &delay.to_le_bytes()])
        }
        Role::Decay => unit(6),
        Role::RuleState => unit(7),
        Role::Objective => unit(8),
        Role::Metric => unit(9),
    }
}
#[derive(Default)]
pub(super) struct Projection {
    // None preserves the numbers of an already scoped declaration.
    pub(super) numbers: Option<BTreeMap<u64, u64>>,
}
impl Projection {
    pub(super) fn dim(&mut self, dim: &Dim, depth: u64) -> Result<Vec<u8>> {
        if depth > wire::limit_named("length_depth") {
            return Err(limit());
        }
        Ok(match dim {
            Dim::Length(n) => {
                let k = if let Some(ids) = &mut self.numbers {
                    let next = ids.len() as u64;
                    *ids.entry(*n).or_insert(next)
                } else {
                    *n
                };
                sum(0, &[&k.to_le_bytes()])
            }
            Dim::Literal(n) => sum(1, &[&n.to_le_bytes()]),
            Dim::Add(a, b) | Dim::Product(a, b) => sum(
                if matches!(dim, Dim::Add(..)) { 2 } else { 6 },
                &[&self.dim(a, depth + 1)?, &self.dim(b, depth + 1)?],
            ),
            Dim::Scale(f, x) => sum(3, &[&f.to_le_bytes(), &self.dim(x, depth + 1)?]),
            Dim::Quotient(x, d) | Dim::Remainder(x, d) => sum(
                if matches!(dim, Dim::Quotient(..)) {
                    4
                } else {
                    5
                },
                &[&self.dim(x, depth + 1)?, &d.to_le_bytes()],
            ),
        })
    }
    fn ty(&mut self, t: &Type, depth: u64) -> Result<Vec<u8>> {
        if depth > wire::limit_named("type_depth") {
            return Err(limit());
        }
        Ok(match t {
            Type::Tensor(p, axes) => {
                if axes.len() as u64 > wire::limit_named("axes") {
                    return Err(limit());
                }
                let mut dims = Vec::new();
                for a in axes {
                    let k = match a.role {
                        AxisRole::None => 1,
                        AxisRole::Time => 2,
                        AxisRole::Batch => 3,
                    };
                    dims.push(tuple(&[&self.dim(&a.dim, 1)?, &unit(k)]));
                }
                sum(0, &[&precision(p), &list(&dims)])
            }
            Type::Key(s, v) => sum(1, &[s.as_bytes(), &v.to_le_bytes()]),
            Type::Token(c) => {
                let ch = match c {
                    Channel::Strict => unit(0),
                    Channel::Named(n) => sum(1, &[n.as_bytes()]),
                };
                sum(2, &[&ch])
            }
            Type::State(t) => sum(3, &[&self.ty(t, depth + 1)?]),
            Type::Tuple(parts) => {
                if parts.len() as u64 > wire::limit_named("ports") {
                    return Err(limit());
                }
                let parts = parts
                    .iter()
                    .map(|p| self.ty(p, depth + 1))
                    .collect::<Result<Vec<_>>>()?;
                sum(4, &[&list(&parts)])
            }
            Type::Term(t) => sum(5, &[t.as_bytes()]),
            Type::Set(t) => sum(6, &[&self.ty(t, depth + 1)?]),
            Type::Opaque(n, d) => sum(7, &[n.as_bytes(), d]),
            Type::Distribution(t) => sum(8, &[&self.ty(t, depth + 1)?]),
            Type::Shaped(p) => sum(9, &[&precision(p)]),
        })
    }
    pub(super) fn port(&mut self, p: &Port) -> Result<Vec<u8>> {
        Ok(tuple(&[
            &self.ty(&p.ty, 1)?,
            &role(p.role),
            &option(p.name.as_deref().map(str::as_bytes)),
        ]))
    }
    pub(super) fn ports(&mut self, ports: &[Port]) -> Result<Vec<u8>> {
        if ports.len() as u64 > wire::limit_named("ports") {
            return Err(limit());
        }
        Ok(list(
            &ports
                .iter()
                .map(|p| self.port(p))
                .collect::<Result<Vec<_>>>()?,
        ))
    }
}
impl Record {
    pub fn parameter(position: u64, port: &Port) -> Result<Self> {
        let port = Projection::default().port(port)?;
        Self::encode(Tag::Parameter, &[&position.to_le_bytes(), &port])
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundaryBytes(Vec<u8>);
impl BoundaryBytes {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}
fn boundary(
    profile: &str,
    id: &Digest,
    inputs: &[Port],
    results: &[Port],
    state: bool,
) -> Result<BoundaryBytes> {
    exchange::profile(profile.as_bytes(), id)?;
    if state
        && (!matches!(results[0].ty, Type::State(_))
            || !matches!(results[0].role, Role::State { .. }))
    {
        return Err(error("StateMisused", "state"));
    }
    if inputs
        .iter()
        .chain(results)
        .any(|p| p.ty == Type::Token(Channel::Strict))
    {
        return Err(error("OrderMismatch", "strict"));
    }
    let mut projection = Projection {
        numbers: Some(BTreeMap::new()),
    };
    let inputs = projection.ports(inputs)?;
    let results = projection.ports(results)?;
    let n = projection.numbers.unwrap().len();
    if n as u64 > wire::limit_named("lengths") {
        return Err(limit());
    }
    let open = sum(0, &[&unit(0)]);
    let scope = tuple(&[&tuple(&vec![open.as_slice(); n]), &tuple(&[])]);
    let b = tuple(&[
        profile.as_bytes(),
        id,
        &unit(state.into()),
        &scope,
        &inputs,
        &results,
    ]);
    Value::read("boundary_signature", &b)?;
    Ok(BoundaryBytes(b))
}
/// Project open port lengths in order. Their sources must still be checked
/// against the enclosing declaration before this projection is used.
pub fn signature_v3(
    profile: &str,
    schema: &Digest,
    inputs: &[Port],
    results: &[Port],
) -> Result<BoundaryBytes> {
    boundary(profile, schema, inputs, results, false)
}
pub fn state_spec_v3(profile: &str, schema: &Digest, state: &Port) -> Result<BoundaryBytes> {
    boundary(profile, schema, &[], std::slice::from_ref(state), true)
}
