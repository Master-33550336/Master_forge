//! Local port checks and the state links of a program (§4 and §10).
use super::*;
#[derive(Clone, Copy)]
pub(super) enum Place {
    Input,
    Output,
    Row,
    StateOut,
    StateRead,
    Formal,
}

impl Place {
    pub(super) fn result(name: &str) -> Self {
        match name {
            "state_read" => Self::StateRead,
            "state_out" => Self::StateOut,
            _ => Self::Row,
        }
    }
}

pub(super) fn parts(t: &Type) -> impl Iterator<Item = &Type> {
    let mut stack = vec![t];
    std::iter::from_fn(move || {
        loop {
            match stack.pop()? {
                Type::Tuple(v) => stack.extend(v.iter().rev()),
                Type::State(inner) => stack.push(inner),
                part => return Some(part),
            }
        }
    })
}
pub(super) fn key_type(t: &Type) -> bool {
    parts(t).any(|t| matches!(t, Type::Key(..)))
}
pub(super) fn strict(t: &Type) -> bool {
    matches!(t, Type::Token(Channel::Strict))
}
pub(super) fn precisions(t: &Type) -> impl Iterator<Item = &Precision> {
    parts(t).filter_map(|v| match v {
        Type::Tensor(p, _) | Type::Shaped(p) => Some(p),
        _ => None,
    })
}
pub(super) fn axes(t: &Type) -> impl Iterator<Item = &Dim> {
    parts(t)
        .flat_map(|v| match v {
            Type::Tensor(_, a) => a.as_slice(),
            _ => &[],
        })
        .map(|a| &a.dim)
}

pub(super) fn check(p: &Port, place: Place, b: &Boundary) -> Result<()> {
    use Place::*;
    let mut pending = vec![(&p.ty, false)];
    while let Some((t, nested)) = pending.pop() {
        match t {
            Type::State(inner) if !nested => pending.push((inner, true)),
            Type::Tuple(v) if nested => pending.extend(v.iter().map(|x| (x, true))),
            Type::Token(_) if !nested => (),
            Type::Key(s, 1) if s == "threefry2x32" => (),
            Type::Tensor(..) => (),
            Type::Shaped(_) if matches!(place, Formal) => (),
            _ => return Err(unsupported()),
        }
    }
    let valid = match p.role {
        Role::Value => true,
        _ if strict(&p.ty) || matches!(place, StateRead | Formal) => false,
        Role::Input | Role::Parameter { .. } => matches!(place, Input),
        Role::Output | Role::Metric | Role::Objective => matches!(place, Output),
        Role::State { .. } => {
            matches!(p.ty, Type::State(_)) && matches!(place, Input | Output | StateOut)
        }
        _ => true,
    };
    if !valid || p.name.is_some() && (!matches!(place, Input | Output) || strict(&p.ty)) {
        return Err(role());
    }
    let dims = axes(&p.ty).cloned().collect::<Vec<_>>();
    for d in &dims {
        let mut todo = vec![d];
        while let Some(x) = todo.pop() {
            match x {
                Dim::Length(i) if *i >= b.scope.lengths.len() as u64 => return Err(dangling()),
                Dim::Product(x, y) | Dim::Add(x, y) => todo.extend([x.as_ref(), y.as_ref()]),
                Dim::Scale(_, x) | Dim::Quotient(x, _) | Dim::Remainder(x, _) => todo.push(x),
                _ => (),
            }
        }
    }
    for t in precisions(&p.ty) {
        let float = matches!(t.element,Element::Concrete(d) if d.floating());
        if t.floor.is_some_and(|d| !float || !d.floating())
            || float
                && t.floor.is_none()
                && matches!(p.role, Role::State { .. } | Role::RuleState | Role::Decay)
        {
            return Err(error("FloorMismatch", "floor"));
        }
        if matches!(t.element, Element::Variable(_)) && t.unit.is_some() {
            return Err(error("UnitMismatch", "unit"));
        }
    }
    for t in parts(&p.ty) {
        if let Type::Tensor(_, a) = t {
            b.scope.check_axes(
                &a.iter().map(|v| v.dim.clone()).collect::<Vec<_>>(),
                &b.entry,
            )?
        }
    }
    Ok(())
}
pub(super) fn literal(t: &Type, bytes: Option<&[u8]>) -> bool {
    let Type::Tensor(p, axes) = t else {
        return false;
    };
    let n = axes.iter().try_fold(1u64, |n, a| match a.dim {
        Dim::Literal(x) => n.checked_mul(u64::try_from(x).ok()?),
        _ => None,
    });
    let Some(n) = n else { return false };
    match (p.element, bytes) {
        (Element::Concrete(d), Some(b)) => {
            n.checked_mul(u64::from(d.bits().div_ceil(8))) == Some(b.len() as u64)
                && (d != DType::Bool || b.iter().all(|x| *x <= 1))
        }
        (Element::Variable(_), None) => true,
        _ => false,
    }
}
pub(super) fn states([links, starts, resets]: [&[u8]; 3], params: &[Port]) -> Result<()> {
    let state_ports = params
        .iter()
        .enumerate()
        .filter(|(_, p)| matches!(p.role, Role::State { .. }))
        .collect::<Vec<_>>();
    let links = items(links).collect::<Vec<_>>();
    if links.len() != state_ports.len() {
        return Err(state());
    }
    for ((i, p), link) in state_ports.iter().zip(&links) {
        let Role::State { law, delay } = p.role else {
            unreachable!()
        };
        if unsigned(field(link, 0)) != *i as u64 || delay == 0 || key_type(&p.ty) && delay != 1 {
            return Err(state());
        }
        if let StateLaw::Append(axis) = law
            && !matches!(&p.ty,Type::State(t) if matches!(&**t,Type::Tensor(_,a) if a.len()>usize::from(axis)))
        {
            return Err(state());
        }
    }
    for (reset, fields) in [(false, starts), (true, resets)] {
        let values = items(fields).collect::<Vec<_>>();
        if values.len() != links.len() {
            return Err(state());
        }
        for ((_, p), v) in state_ports.iter().zip(values) {
            let Type::State(t) = &p.ty else {
                return Err(state());
            };
            if reset && key_type(t) && tag(v) != 3 {
                return Err(state());
            }
            match tag(v) {
                1 if !matches!(**t, Type::Tensor(..)) => return Err(state()),
                2 if !literal(t, Some(arg(v, 0))) => return Err(state()),
                _ => (),
            }
        }
    }
    Ok(())
}
pub(super) fn state_links(links: &[u8], params: &[Port], ys: &[Port]) -> Result<()> {
    let mut seen = BTreeSet::new();
    for (p, link) in params
        .iter()
        .filter(|p| matches!(p.role, Role::State { .. }))
        .zip(items(links))
    {
        let i = unsigned(field(link, 1));
        if !seen.insert(i)
            || !ys
                .get(usize::try_from(i).map_err(|_| state())?)
                .is_some_and(|y| p.ty == y.ty && p.role == y.role)
        {
            return Err(state());
        }
    }
    Ok(())
}
