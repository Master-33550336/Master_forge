//! Admission and exact shape checks on a fixed, retained program. These
//! facts alone do not settle runtime guards, termination or a kernel claim.
use mf_air::{
    se3::{Approvals, Input, Pin, Program, Region},
    v3_types::{Dim, Element, Length, Setting, Type},
};
use mf_types::{ObjectId, ObjectType};

const LIMIT: &str = "The finite check reached its limit. Review the work and storage budgets.";
const OPEN: &str = "A length is unresolved. Supply a checked finite domain or keep the claim open.";
const SHAPE: &str = "A shape or byte count did not fit. Check the declared dimensions.";

#[derive(Clone, Copy)]
pub struct Budget {
    pub bytes: usize,
    pub regions: usize,
    pub rows: usize,
    pub depth: usize,
    pub work: usize,
}

fn charge(work: &mut usize, n: usize) -> Result<(), &'static str> {
    *work = work.checked_sub(n).ok_or(LIMIT)?;
    Ok(())
}

#[derive(Default, Debug)]
pub struct Domain {
    pub visited: usize,
    pub admitted: usize,
    pub excluded: usize,
    pub largest_tensor_bytes: u64,
}

fn check_type(
    ty: &Type,
    lengths: &[i64],
    work: &mut usize,
    report: &mut Domain,
) -> Result<(), &'static str> {
    charge(work, 1)?;
    match ty {
        Type::Tensor(precision, axes) => {
            charge(work, axes.len())?;
            let Element::Concrete(kind) = precision.element else {
                return Err(OPEN);
            };
            let dims = axes.iter().map(|a| a.dim.clone()).collect::<Vec<_>>();
            Dim::specialise(&dims, lengths).map_err(|_| SHAPE)?;
            let mut bytes = u64::from(kind.bits().div_ceil(8));
            for dim in &dims {
                let n = dim.extent(lengths).map_err(|_| SHAPE)?;
                bytes = bytes
                    .checked_mul(u64::try_from(n).map_err(|_| SHAPE)?)
                    .ok_or(SHAPE)?;
            }
            if bytes > isize::MAX as u64 {
                return Err(SHAPE);
            }
            report.largest_tensor_bytes = report.largest_tensor_bytes.max(bytes);
        }
        Type::State(t) => check_type(t, lengths, work, report)?,
        Type::Tuple(parts) => {
            for t in parts {
                check_type(t, lengths, work, report)?;
            }
        }
        Type::Key(..) | Type::Token(_) => (),
        _ => return Err("This type needs its own checker. Keep its representation open."),
    }
    Ok(())
}

fn point(
    r: &Region,
    lengths: &[i64],
    work: &mut usize,
    report: &mut Domain,
) -> Result<(), &'static str> {
    report.visited += 1;
    for predicate in r.scope.constraints.iter().chain(&r.interface.entry) {
        charge(work, 1)?;
        if !predicate.holds(lengths).map_err(|_| OPEN)? {
            report.excluded += 1;
            return Ok(());
        }
    }
    report.admitted += 1;
    for port in r
        .parameters
        .iter()
        .chain(r.rows.iter().flat_map(|row| &row.results))
        .chain(r.yields.iter().map(|(p, _)| p))
    {
        check_type(&port.ty, lengths, work, report)?;
    }
    for row in &r.rows {
        charge(work, row.attributes.settings.len())?;
        for setting in row.attributes.settings.iter().flatten() {
            if let Setting::Length(dim) = setting {
                dim.extent(lengths).map_err(|_| SHAPE)?;
            }
        }
    }
    Ok(())
}

// Each closed upper endpoint belongs to its current prefix. Recompute
// dependent intervals after advancing that prefix, even for a zero extent.
pub(super) fn domain(r: &Region, work: &mut usize) -> Result<Domain, &'static str> {
    let mut values = Vec::new();
    let mut ends = Vec::new();
    let mut report = Domain::default();
    'visit: loop {
        charge(work, 1)?;
        if let Some(length) = r.scope.lengths.get(values.len()) {
            let Length::Open(Some(range)) = length else {
                return Err(OPEN);
            };
            let low = range.low.extent(&values).map_err(|_| OPEN)?;
            let high = range
                .high
                .as_ref()
                .ok_or(OPEN)?
                .extent(&values)
                .map_err(|_| OPEN)?;
            if low > high {
                return Err(OPEN);
            }
            values.push(low);
            ends.push(high);
            continue;
        }
        point(r, &values, work, &mut report)?;
        while let (Some(n), Some(end)) = (values.last_mut(), ends.last()) {
            if *n < *end {
                *n += 1;
                continue 'visit;
            }
            values.pop();
            ends.pop();
        }
        break;
    }
    if report.admitted == 0 {
        return Err("No assignment met the entry conditions. Check the domain.");
    }
    Ok(report)
}

/// Coordinates in the submitted graph. These are not obligation names or
/// positions in the list supplied by the template owner.
#[derive(Clone, Copy, Debug)]
pub enum Point {
    Region,
    Parameter(usize),
    State(usize),
    Row(usize),
    Operand {
        row: usize,
        position: usize,
        source: Input,
    },
    Result {
        row: usize,
        position: usize,
    },
    Child {
        row: usize,
        position: usize,
        region: usize,
    },
    Yield {
        position: usize,
        source: Input,
    },
    Observation(usize),
    Whole,
}

pub struct CheckedDesign<'a> {
    program: &'a Program,
    design: ObjectId,
    domains: Vec<Domain>,
}

pub fn inspect<'a>(
    program: &'a Program,
    retained: &[u8],
    pins: &[Pin],
    rights: &Approvals,
    budget: Budget,
) -> Result<CheckedDesign<'a>, &'static str> {
    if retained.len() > budget.bytes || program.regions.len() > budget.regions || budget.depth == 0
    {
        return Err(LIMIT);
    }
    let mut rows = budget.rows;
    let mut work = budget.work;
    for region in &program.regions {
        charge(&mut rows, region.rows.len())?;
        charge(&mut work, 1)?;
        charge(&mut work, region.rows.len())?;
    }
    // The writer admits all submitted regions before it reopens the exchange
    // with the pinned reader. Equality binds the actual retained bytes.
    let bytes = program
        .encode(pins, rights)
        .map_err(|_| "The program failed AIR admission. Check its types, state and wiring.")?;
    if bytes != retained {
        return Err("The retained design changed. Reopen its exact program.");
    }
    let mut domains = Vec::new();
    for region in &program.regions {
        domains.push(domain(region, &mut work)?);
    }
    let checked = CheckedDesign {
        program,
        design: ObjectType::BLOB.id_of(retained),
        domains,
    };
    checked.walk(Budget { work, ..budget }, |_, _, _| Ok(()))?;
    Ok(checked)
}

impl CheckedDesign<'_> {
    pub fn design(&self) -> ObjectId {
        self.design
    }
    pub fn domains(&self) -> &[Domain] {
        &self.domains
    }
    pub fn program(&self) -> &Program {
        self.program
    }

    /// Visit child uses independently, in source order. The path contains
    /// (calling row, child position) pairs. A long row chain consumes work,
    /// without consuming any region depth.
    pub fn walk(
        &self,
        budget: Budget,
        mut visit: impl FnMut(usize, &[(usize, usize)], Point) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let mut work = budget.work;
        let root = self.program.regions.len().checked_sub(1).ok_or(OPEN)?;
        let mut stack = vec![(root, Vec::new())];
        while let Some((index, path)) = stack.pop() {
            if path.len() >= budget.depth {
                return Err(LIMIT);
            }
            let r = self.program.regions.get(index).ok_or(OPEN)?;
            let mut send = |p| {
                charge(&mut work, 1)?;
                visit(index, &path, p)
            };
            send(Point::Region)?;
            for i in 0..r.parameters.len() {
                send(Point::Parameter(i))?;
            }
            for i in 0..r.states.len() {
                send(Point::State(i))?;
            }
            for (row, node) in r.rows.iter().enumerate() {
                send(Point::Row(row))?;
                for (position, &source) in node.inputs.iter().enumerate() {
                    send(Point::Operand {
                        row,
                        position,
                        source,
                    })?;
                }
                for position in 0..node.results.len() {
                    send(Point::Result { row, position })?;
                }
                for (position, &region) in node.children.iter().enumerate() {
                    send(Point::Child {
                        row,
                        position,
                        region,
                    })?;
                }
            }
            for (position, (_, source)) in r.yields.iter().enumerate() {
                send(Point::Yield {
                    position,
                    source: *source,
                })?;
            }
            for i in 0..r.interface.observations.len() {
                send(Point::Observation(i))?;
            }
            for (row, node) in r.rows.iter().enumerate().rev() {
                for (position, &child) in node.children.iter().enumerate().rev() {
                    charge(&mut work, path.len() + 1)?;
                    let mut next = path.clone();
                    next.push((row, position));
                    stack.push((child, next));
                }
            }
        }
        charge(&mut work, 1)?;
        visit(root, &[], Point::Whole)
    }
}
