//! One contiguous sequence, a literal initial vector and a pointwise body.
//! This is a source candidate. It carries no authority to run the result.
use mf_air::se3::{self, Input, Node, Region};
use mf_air::v3_types::{Axis, DType, Dim, Element, Observation, Port, Setting, Type};

#[derive(Debug)]
pub enum ScanError {
    Invalid(se3::Error),
    Unsupported(String),
    Size,
}

impl From<se3::Error> for ScanError {
    fn from(e: se3::Error) -> Self {
        Self::Invalid(e)
    }
}

fn unsupported(item: &str) -> ScanError {
    ScanError::Unsupported(item.to_owned())
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step<'a> {
    Literal(&'a [u8]),
    Binary(&'static str, usize, usize),
}

// Slots are the two body parameters followed by single-result rows in order.
#[derive(Debug, PartialEq, Eq)]
pub struct ScanPlan<'a> {
    pub(super) root: se3::Digest,
    pub(super) initial: &'a [u8],
    pub(super) steps: Vec<Step<'a>>,
    pub(super) reverse: bool,
    pub(super) output: usize,
    carry: usize,
    rounds: usize,
    width: usize,
}

impl ScanPlan<'_> {
    pub fn root(&self) -> se3::Digest {
        self.root
    }
    pub fn rounds(&self) -> usize {
        self.rounds
    }
    pub fn width(&self) -> usize {
        self.width
    }
    pub fn carry(&self) -> usize {
        self.carry
    }
    pub fn arithmetic(&self) -> Vec<&'static str> {
        self.steps
            .iter()
            .filter_map(|s| match s {
                Step::Literal(_) => None,
                Step::Binary(op, ..) => Some(*op),
            })
            .collect()
    }
}

fn slot(input: Input) -> Result<usize, ScanError> {
    match input {
        Input::Parameter(i) => Ok(i),
        Input::Result(i, 0) => i.checked_add(2).ok_or(ScanError::Size),
        _ => Err(unsupported("multiple body results per row")),
    }
}

fn length(axis: &Axis) -> Result<usize, ScanError> {
    match axis.dim {
        Dim::Literal(n) => usize::try_from(n).map_err(|_| ScanError::Size),
        _ => Err(unsupported("scan requires a fixed length")),
    }
}

fn shape(p: &Port) -> Result<&[Axis], ScanError> {
    if let Type::Tensor(precision, shape) = &p.ty
        && precision.element == Element::Concrete(DType::F32)
        && matches!(precision.floor, None | Some(DType::F32))
    {
        return Ok(shape);
    }
    Err(unsupported("scan requires f32 tensors"))
}

fn literal(row: &Node) -> Result<&[u8], ScanError> {
    match (row.operation.as_str(), row.attributes.settings.as_slice()) {
        ("core.tensor/const@1", [Some(Setting::Literal(bits))]) => Ok(bits),
        _ => Err(unsupported(&row.operation)),
    }
}

fn lower<'a>(row: &'a Node, vector: &[Axis]) -> Result<Step<'a>, ScanError> {
    let name = match row.operation.as_str() {
        "core.tensor/const@1" => None,
        "core.tensor/add@1" => Some("add"),
        "core.tensor/sub@1" => Some("sub"),
        "core.tensor/mul@1" => Some("mul"),
        "core.tensor/div@1" => Some("div"),
        other => return Err(unsupported(other)),
    };
    let [value] = row.results.as_slice() else {
        return Err(unsupported(&row.operation));
    };
    if shape(value)? != vector {
        return Err(unsupported("scan body needs equal vector shapes"));
    }
    let Some(name) = name else {
        return Ok(Step::Literal(literal(row)?));
    };
    let [left, right] = row.inputs.as_slice() else {
        return Err(unsupported(name));
    };
    Ok(Step::Binary(name, slot(*left)?, slot(*right)?))
}

fn check_boundary(region: &Region) -> Result<(), ScanError> {
    if !region.states.is_empty()
        || !region.interface.entry.is_empty()
        || !region.scope.lengths.is_empty()
        || !region.scope.constraints.is_empty()
        || region
            .interface
            .observations
            .iter()
            .any(|o| *o != Observation::Completion)
    {
        return Err(unsupported(
            "scan requires fixed shapes and completion observations",
        ));
    }
    Ok(())
}

/// Validate all submitted rows with the registry before selecting a template.
/// The compile plan binds the resolved program after selection.
pub fn plan(design: &se3::Program) -> Result<ScanPlan<'_>, ScanError> {
    let pins = [se3::Pin::new(
        se3::PROFILE,
        Some(*se3::schema()),
        se3::Codec::Se3,
    )?];
    let bytes = design.encode(&pins, &Default::default())?;
    let root = *se3::read_program(&bytes, &pins)?.root();
    let outer = design
        .regions
        .last()
        .ok_or_else(|| unsupported("empty program"))?;
    check_boundary(outer)?;
    let ([series], [seed, scan, rest @ ..]) = (outer.parameters.as_slice(), outer.rows.as_slice())
    else {
        if let Some(row) = outer
            .rows
            .iter()
            .find(|r| r.operation != "core.tensor/const@1")
        {
            return Err(unsupported(&row.operation));
        }
        return Err(unsupported("expected one sequence, seed and scan"));
    };
    let initial = literal(seed)?;
    if scan.operation != "core.ctrl/scan@1"
        || !matches!(
            scan.inputs.as_slice(),
            [Input::Result(0, 0), Input::Parameter(0)]
        )
    {
        return Err(unsupported(&scan.operation));
    }
    let [
        Some(Setting::Number(_, carries)),
        Some(Setting::Number(_, sequences)),
        Some(Setting::Number(_, axis)),
        Some(Setting::Number(_, direction)),
    ] = scan.attributes.settings.as_slice()
    else {
        return Err(unsupported("explicit scan settings required"));
    };
    if carries.as_slice() != 1u64.to_le_bytes()
        || sequences.as_slice() != 1u64.to_le_bytes()
        || axis.as_slice() != [0]
    {
        return Err(unsupported(
            "expected one carry and one leading sequence axis",
        ));
    }
    let [time, channels] = shape(series)? else {
        return Err(unsupported("expected a matrix of input frames"));
    };
    let rounds = length(time)?;
    let width = length(channels)?;
    let body = &design.regions[scan.children[0]];
    check_boundary(body)?;
    let vector = std::slice::from_ref(channels);
    let steps: Vec<_> = body
        .rows
        .iter()
        .map(|row| lower(row, vector))
        .collect::<Result<_, _>>()?;
    for p in body
        .parameters
        .iter()
        .chain(body.yields.iter().map(|(p, _)| p))
    {
        if shape(p)? != vector {
            return Err(unsupported("carry and output must match the input frame"));
        }
    }
    if let Some(row) = rest.first() {
        return Err(unsupported(&row.operation));
    }
    if !matches!(
        outer.yields.as_slice(),
        [(_, Input::Result(1, 0)), (_, Input::Result(1, 1))]
    ) {
        return Err(unsupported(&scan.operation));
    }
    Ok(ScanPlan {
        root,
        rounds,
        width,
        initial,
        steps,
        reverse: direction.as_slice() == [1],
        carry: slot(body.yields[0].1)?,
        output: slot(body.yields[1].1)?,
    })
}
