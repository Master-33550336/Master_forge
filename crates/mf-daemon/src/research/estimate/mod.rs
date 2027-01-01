//! Structural screening only. Count declarations before pruning or sharing.
//! Nothing here admits a placement, authorizes training or predicts quality.
use mf_air::learning::Group;
use mf_air::se3;
use mf_air::v3_types::{Element, Role, StateLaw, Type};
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gap {
    Dimension,
    Representation,
    GrowingState,
    Overflow,
    ConflictingSlot,
    Partition,
    Placement,
    Stability,
    Derivatives,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Metric {
    Computed(u64),
    Estimated(u64),
    Unknown(Gap),
}

#[derive(Debug)]
pub struct StaticEstimate {
    pub root: se3::Digest,
    /// Submitted operation sites, not dynamic visits or floating operations.
    pub operations: Metric,
    pub by_operation: BTreeMap<String, u64>,
    pub parameters: Metric,
    /// All updated groups, including local rules and model-visible averages.
    pub trainable: Metric,
    /// Logical committed history. No allocation padding or speculative copy.
    pub state_bytes: Metric,
    /// One copy per submitted port and result in each stored body, with
    /// histories and drafts. No reuse, device padding, transfers or scratch.
    pub materialized_bytes: Metric,
    pub device_peak_bytes: Metric,
    pub open: BTreeSet<Gap>,
}

type Count = Result<u64, Gap>;
type Slot = (u64, u64);

fn add(a: u64, b: u64) -> Count {
    a.checked_add(b).ok_or(Gap::Overflow)
}

fn elements(ty: &Type) -> Count {
    let Type::Tensor(_, axes) = ty else {
        return Err(Gap::Representation);
    };
    axes.iter().try_fold(1u64, |n, a| {
        let extent = a.dim.extent(&[]).map_err(|_| Gap::Dimension)?;
        n.checked_mul(u64::try_from(extent).map_err(|_| Gap::Dimension)?)
            .ok_or(Gap::Overflow)
    })
}

fn payload(ty: &Type) -> Count {
    match ty {
        Type::State(t) => payload(t),
        Type::Tuple(fields) => fields.iter().try_fold(0, |n, t| add(n, payload(t)?)),
        Type::Token(_) => Ok(0),
        Type::Tensor(p, _) => {
            let Element::Concrete(dtype) = p.element else {
                return Err(Gap::Representation);
            };
            elements(ty)?
                .checked_mul(u64::from(dtype.bits().div_ceil(8)))
                .ok_or(Gap::Overflow)
        }
        _ => Err(Gap::Representation),
    }
}

fn history(design: &se3::Program) -> Count {
    design
        .regions
        .iter()
        .flat_map(|r| &r.parameters)
        .try_fold(0, |n, p| match p.role {
            Role::State {
                law: StateLaw::Append(_),
                ..
            } => Err(Gap::GrowingState),
            Role::State { delay, .. } => {
                add(n, payload(&p.ty)?.checked_mul(delay).ok_or(Gap::Overflow)?)
            }
            _ => Ok(n),
        })
}

fn materialized(design: &se3::Program, state: Count) -> Count {
    // The committed copies are in state. Charge each state port once
    // more for its draft, including unchanged successors.
    design.regions.iter().try_fold(state?, |n, region| {
        region
            .parameters
            .iter()
            .chain(region.rows.iter().flat_map(|r| &r.results))
            .try_fold(n, |n, p| add(n, payload(&p.ty)?))
    })
}

fn parameters(design: &se3::Program) -> Result<BTreeMap<Slot, &Type>, Gap> {
    let mut slots = BTreeMap::new();
    for p in design.regions.iter().flat_map(|r| &r.parameters) {
        if let Role::Parameter { slot, instance } = p.role
            && let Some(old) = slots.insert((slot, instance), &p.ty)
            && old != &p.ty
        {
            return Err(Gap::ConflictingSlot);
        }
    }
    Ok(slots)
}

fn updated(slots: &BTreeMap<Slot, &Type>, groups: &[(Slot, Group)]) -> Count {
    if slots.len() != groups.len() {
        return Err(Gap::Partition);
    }
    let mut seen = BTreeSet::new();
    let mut n = 0;
    for &(id, group) in groups {
        let ty = slots.get(&id).ok_or(Gap::Partition)?;
        if !seen.insert(id) {
            return Err(Gap::Partition);
        }
        if group != Group::Frozen {
            n = add(n, elements(ty)?)?;
        }
    }
    Ok(n)
}

/// No assumption that every declared weight is trainable.
pub fn estimate_static(design: &se3::Program) -> Result<StaticEstimate, se3::Error> {
    estimate_with_groups(design, &[])
}

/// Count the supplied learning partition for this design. The result
/// describes that partition only, never a derivative or writer check.
pub fn estimate_with_groups(
    design: &se3::Program,
    groups: &[(Slot, Group)],
) -> Result<StaticEstimate, se3::Error> {
    let pins = [se3::Pin::new(
        se3::PROFILE,
        Some(*se3::schema()),
        se3::Codec::Se3,
    )?];
    let bytes = design.encode(&pins, &Default::default())?;
    let root = *se3::read_program(&bytes, &pins)?.root();
    let mut by_operation = BTreeMap::new();
    let mut operations = 0;
    for row in design.regions.iter().flat_map(|r| &r.rows) {
        *by_operation.entry(row.operation.clone()).or_default() += 1;
        operations += 1;
    }
    let (all, active) = match parameters(design) {
        Err(e) => (Err(e), Err(e)),
        Ok(slots) => (
            slots.values().try_fold(0, |n, t| add(n, elements(t)?)),
            updated(&slots, groups),
        ),
    };
    let state = history(design);
    let mut open = BTreeSet::from([Gap::Placement, Gap::Stability, Gap::Derivatives]);
    let mut label = |n: Count, known: fn(u64) -> Metric| match n {
        Ok(value) => known(value),
        Err(reason) => {
            open.insert(reason);
            Metric::Unknown(reason)
        }
    };
    Ok(StaticEstimate {
        root,
        operations: Metric::Computed(operations),
        by_operation,
        parameters: label(all, Metric::Computed),
        trainable: label(active, Metric::Computed),
        state_bytes: label(state, Metric::Computed),
        materialized_bytes: label(materialized(design, state), Metric::Estimated),
        device_peak_bytes: Metric::Unknown(Gap::Placement),
        open,
    })
}
