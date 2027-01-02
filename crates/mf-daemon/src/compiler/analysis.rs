//! Per-request facts for a submitted schedule. Sites use the submitted
//! region, row and port positions, including repeated and discarded uses.
//! Never use the ordered digest alone to recover a previous submission.
use mf_air::se3::{self, Input, Node, Region};
use mf_air::v3_types::{Axis, DType, Element, Port, Setting, Type};

pub struct Checked<'a> {
    design: &'a se3::Program,
    root: se3::Digest,
    effects: se3::RegionSummary,
}

impl<'a> Checked<'a> {
    pub fn design(&self) -> &'a se3::Program {
        self.design
    }
}

pub trait Analysis<'a>: Sized {
    fn run(input: &Checked<'a>) -> Self;
}

/// Encoding checks all submitted rows, including those outside the retained
/// exchange. Take effects from the reader, including implicit strict edges.
pub fn analyse<'a, A: Analysis<'a>>(design: &'a se3::Program) -> Result<A, se3::Error> {
    with_checked(design, |input, _, _| A::run(input))
}

pub(super) fn with_checked<'a, T>(
    design: &'a se3::Program,
    run: impl FnOnce(&Checked<'a>, &[u8], &se3::Exchange<'_>) -> T,
) -> Result<T, se3::Error> {
    let pins = [se3::Pin::new(
        se3::PROFILE,
        Some(*se3::schema()),
        se3::Codec::Se3,
    )?];
    let rights = se3::Approvals::default();
    let bytes = design.encode(&pins, &rights)?;
    let exchange = se3::inspect(&bytes)?;
    let root = *exchange.root();
    let effects = se3::read_regions(&bytes, &pins, &rights)?[&root];
    Ok(run(
        &Checked {
            design,
            root,
            effects,
        },
        &bytes,
        &exchange,
    ))
}

pub struct Facts<'a> {
    pub root: se3::Digest,
    pub effects: se3::RegionSummary,
    regions: Vec<RegionFacts<'a>>,
}

impl<'a> Facts<'a> {
    pub fn regions(&self) -> &[RegionFacts<'a>] {
        &self.regions
    }

    pub fn entry(&self) -> &RegionFacts<'a> {
        self.regions.last().expect("checked program has an entry")
    }
}

pub struct RegionFacts<'a> {
    pub region: &'a Region,
    pub parameters: Vec<ValueFacts<'a>>,
    pub rows: Vec<RowFacts<'a>>,
    /// Local logical peak including simultaneous inputs and outputs.
    /// Excludes child frames, alignment, transfers and implementation scratch.
    pub peak_bytes: Option<u64>,
    /// Scalar floating arithmetic on successful completion, including children.
    pub flops: Option<u64>,
}

pub struct RowFacts<'a> {
    pub node: &'a Node,
    pub results: Vec<ValueFacts<'a>>,
    /// Local data depth. This does not authorize reordering effects.
    pub depth: usize,
    pub flops: Option<u64>,
}

pub struct ValueFacts<'a> {
    /// Includes shape expressions, axis roles and precision even if size is open.
    pub port: &'a Port,
    pub elements: Option<u64>,
    pub bytes: Option<u64>,
    /// Inclusive. Parameters start at 0, rows at 1, yields follow the last row.
    pub last_use: usize,
}

fn tensor(ty: &Type) -> Option<(DType, &[Axis])> {
    match ty {
        Type::State(t) => tensor(t),
        Type::Tensor(p, axes) => match p.element {
            Element::Concrete(dtype) => Some((dtype, axes)),
            Element::Variable(_) => None,
        },
        _ => None,
    }
}

fn extent(axis: &Axis) -> Option<u64> {
    u64::try_from(axis.dim.extent(&[]).ok()?).ok()
}

fn count(axes: &[Axis]) -> Option<u64> {
    axes.iter().try_fold(1u64, |n, a| n.checked_mul(extent(a)?))
}

fn bytes(ty: &Type) -> Option<u64> {
    match ty {
        Type::Tuple(fields) => fields
            .iter()
            .try_fold(0u64, |n, t| n.checked_add(bytes(t)?)),
        Type::State(t) => bytes(t),
        Type::Token(_) => Some(0),
        _ => {
            let (dtype, axes) = tensor(ty)?;
            count(axes)?.checked_mul(u64::from(dtype.bits().div_ceil(8)))
        }
    }
}

fn values(ports: &[Port], start: usize) -> Vec<ValueFacts<'_>> {
    ports
        .iter()
        .map(|port| ValueFacts {
            port,
            elements: tensor(&port.ty).and_then(|(_, axes)| count(axes)),
            bytes: bytes(&port.ty),
            last_use: start,
        })
        .collect()
}

impl<'a> Analysis<'a> for Facts<'a> {
    fn run(input: &Checked<'a>) -> Self {
        let mut regions = Vec::with_capacity(input.design.regions.len());
        for region in &input.design.regions {
            regions.push(summarize(region, &regions));
        }
        Self {
            root: input.root,
            effects: input.effects,
            regions,
        }
    }
}

fn touch(
    parameters: &mut [ValueFacts<'_>],
    rows: &mut [RowFacts<'_>],
    input: Input,
    at: usize,
) -> usize {
    match input {
        Input::Parameter(i) => {
            parameters[i].last_use = at;
            0
        }
        Input::Result(i, j) => {
            rows[i].results[j].last_use = at;
            rows[i].depth
        }
    }
}

pub(super) fn summarize<'a>(region: &'a Region, children: &[RegionFacts<'a>]) -> RegionFacts<'a> {
    let mut parameters = values(&region.parameters, 0);
    let mut rows = Vec::with_capacity(region.rows.len());
    for (i, node) in region.rows.iter().enumerate() {
        let depth = node
            .inputs
            .iter()
            .map(|&input| touch(&mut parameters, &mut rows, input, i + 1))
            .max()
            .unwrap_or(0)
            + 1;
        let results = values(&node.results, i + 1);
        let flops = cost(node, region, children, &results);
        rows.push(RowFacts {
            node,
            results,
            depth,
            flops,
        });
    }
    let exit = rows.len() + 1;
    for &(_, input) in &region.yields {
        touch(&mut parameters, &mut rows, input, exit);
    }
    let peak_bytes = peak(&parameters, &rows);
    let flops = rows.iter().try_fold(0u64, |n, r| n.checked_add(r.flops?));
    RegionFacts {
        region,
        parameters,
        rows,
        peak_bytes,
        flops,
    }
}

fn peak(parameters: &[ValueFacts<'_>], rows: &[RowFacts<'_>]) -> Option<u64> {
    let mut ending = vec![0u64; rows.len() + 2];
    let mut live = 0u64;
    let mut peak = 0;
    let groups = std::iter::once(parameters).chain(rows.iter().map(|r| r.results.as_slice()));
    for (time, group) in groups.enumerate() {
        for value in group {
            live = live.checked_add(value.bytes?)?;
            let release = &mut ending[value.last_use];
            *release = release.checked_add(value.bytes?)?;
        }
        peak = peak.max(live);
        live = live.checked_sub(ending[time])?;
    }
    Some(peak)
}

fn cost(
    node: &Node,
    region: &Region,
    children: &[RegionFacts<'_>],
    results: &[ValueFacts<'_>],
) -> Option<u64> {
    let operand = |i: usize| match node.inputs[i] {
        Input::Parameter(p) => &region.parameters[p],
        Input::Result(r, p) => &region.rows[r].results[p],
    };
    let child = || children[*node.children.first()?].flops;
    match node.operation.as_str() {
        "core.ctrl/call@1" => child(),
        "core.ctrl/scan@1" | "core.ctrl/map@1" => {
            let (seq, axis) = match node.attributes.settings.as_slice() {
                [
                    Some(Setting::Number(_, c)),
                    _,
                    Some(Setting::Number(_, a)),
                    _,
                ] => (
                    usize::try_from(u64::from_le_bytes(c.as_slice().try_into().ok()?)).ok()?,
                    a,
                ),
                [_, Some(Setting::Number(_, a))] => (0, a),
                _ => return None,
            };
            let rounds = extent(
                tensor(&operand(seq).ty)?
                    .1
                    .get(usize::from(*axis.first()?))?,
            )?;
            if rounds == 0 {
                Some(0)
            } else {
                rounds.checked_mul(child()?)
            }
        }
        "core.ctrl/cond@1" | "core.ctrl/switch@1" => {
            let common = child()?;
            node.children
                .iter()
                .all(|&i| children[i].flops == Some(common))
                .then_some(common)
        }
        "core.tensor/const@1"
        | "core.tensor/reshape@1"
        | "core.tensor/transpose@1"
        | "core.tensor/broadcast@1"
        | "core.tensor/stack@1"
        | "core.tensor/index@1"
        | "core.tensor/positions@1"
        | "core.tensor/extent@1"
        | "core.tensor/stop_gradient@1"
        | "core.ctrl/state_read@1"
        | "core.ctrl/state_out@1" => Some(0),
        other => {
            let op = other
                .strip_prefix("core.tensor/")
                .or_else(|| other.strip_prefix("core.scalar/"))?;
            let out = results.first()?;
            let (dtype, _) = tensor(&out.port.ty)?;
            match op {
                "add@1" | "sub@1" | "mul@1" | "div@1" | "square@1" | "neg@1"
                    if dtype.floating() =>
                {
                    out.elements
                }
                "add@1" | "sub@1" | "mul@1" | "square@1" | "neg@1" => Some(0),
                "matmul@1" if dtype.floating() => {
                    let k = extent(tensor(&operand(0).ty)?.1.get(1)?)?;
                    out.elements?.checked_mul(k)?.checked_mul(2)
                }
                "reduce_sum@1" if dtype.floating() => count(tensor(&operand(0).ty)?.1),
                _ => None,
            }
        }
    }
}
