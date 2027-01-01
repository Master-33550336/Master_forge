//! Submitted values have no wire order. Check spelling across the whole
//! design before reporting duplicates, and only then enforce field limits.
use super::*;

fn spelling() -> Error {
    error("NotCanonical", "spelling")
}

// Walk even an over-depth submission without recursive projection. A
// compound closed expression has a bottom-most operation on literals.
fn dim(d: &Dim) -> Result<()> {
    let mut pending = vec![d];
    while let Some(x) = pending.pop() {
        match x {
            Dim::Length(_) | Dim::Literal(_) => (),
            Dim::Add(a, b) | Dim::Product(a, b) => {
                if matches!((&**a, &**b), (Dim::Literal(_), Dim::Literal(_))) {
                    return Err(spelling());
                }
                pending.extend([&**a, &**b]);
            }
            Dim::Scale(_, a) | Dim::Quotient(a, _) | Dim::Remainder(a, _) => {
                if matches!(**a, Dim::Literal(_)) {
                    return Err(spelling());
                }
                pending.push(a)
            }
        }
    }
    Ok(())
}
fn range(r: &Range) -> Result<()> {
    dim(&r.low)?;
    if let Some(h) = &r.high {
        dim(h)?
    }
    Ok(())
}
fn port(p: &Port) -> Result<()> {
    let mut stack = vec![&p.ty];
    while let Some(ty) = stack.pop() {
        match ty {
            Type::Tensor(_, axes) => {
                for a in axes {
                    dim(&a.dim)?
                }
            }
            Type::Tuple(ts) => stack.extend(ts),
            Type::State(t) | Type::Distribution(t) | Type::Set(t) => stack.push(t),
            _ => (),
        }
    }
    Ok(())
}

fn predicates(cs: &[Constraint], entry: bool, duplicate: &mut bool) -> Result<()> {
    let mut pending = vec![(cs, entry)];
    let mut projection = Projection::default();
    while let Some((set, entry)) = pending.pop() {
        let mut seen = BTreeSet::new();
        for c in set {
            // Project one entry at a time. On a nested duplicate or limit
            // continue into that set to look for a higher-priority spelling.
            match projection.constraint(c, 1) {
                Ok(bytes) => {
                    if entry && wire::entry_spelling(&bytes) {
                        return Err(spelling());
                    }
                    match Value::read("constraint", &bytes) {
                        Ok(_) => {
                            if !*duplicate && !seen.insert(bytes) {
                                *duplicate = true
                            }
                        }
                        Err(e) if e.name == "LimitExceeded" => (),
                        Err(e) => return Err(e),
                    }
                }
                Err(e) => {
                    *duplicate |= e.name == "Duplicate";
                    match c {
                        Constraint::Conditioned {
                            left,
                            right,
                            premises,
                        } => {
                            dim(left)?;
                            dim(right)?;
                            pending.push((premises, false))
                        }
                        Constraint::Equal(a, b) => {
                            dim(a)?;
                            dim(b)?
                        }
                        Constraint::Within(d, r) => {
                            dim(d)?;
                            range(r)?
                        }
                        Constraint::Divisible(d, _) => dim(d)?,
                    }
                }
            }
        }
    }
    Ok(())
}
pub(super) fn check(regions: &[Region]) -> Result<()> {
    let mut duplicate = false;
    for r in regions {
        for p in r
            .parameters
            .iter()
            .chain(r.yields.iter().map(|y| &y.0))
            .chain(r.rows.iter().flat_map(|n| &n.results))
        {
            port(p)?
        }
        for l in &r.scope.lengths {
            if let Length::Open(Some(range_value)) | Length::Fresh(range_value) = l {
                range(range_value)?;
                if matches!(l, Length::Open(_))
                    && !matches!(range_value.low, Dim::Literal(_))
                    && range_value.high.as_ref() == Some(&range_value.low)
                {
                    return Err(spelling());
                }
            }
        }
        predicates(&r.scope.constraints, false, &mut duplicate)?;
        predicates(&r.interface.entry, true, &mut duplicate)?;
        for start in &r.starts {
            if matches!(start,Start::Literal(b) if b.iter().all(|x|*x==0)) {
                return Err(spelling());
            }
        }
        for (i, reset) in r.resets.iter().enumerate() {
            if matches!(reset,Reset::Literal(b) if b.iter().all(|x|*x==0))
                || match (r.starts.get(i), reset) {
                    (Some(Start::Zeros), Reset::Zeros) => true,
                    (Some(Start::Literal(a)), Reset::Literal(b)) => a == b,
                    _ => false,
                }
            {
                return Err(spelling());
            }
        }
        for s in r
            .rows
            .iter()
            .flat_map(|n| n.attributes.settings.iter().flatten())
        {
            if let Setting::Length(d) = s {
                dim(d)?
            }
        }
    }
    if duplicate {
        return Err(error("Duplicate", "entry"));
    }
    Ok(())
}
