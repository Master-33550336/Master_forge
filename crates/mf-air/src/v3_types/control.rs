//! Data ports of region operations. The strict chain is outside these lists.
use super::binding::{Occurrences, same};
use super::*;
use crate::{Slot, Writing};

/// The named fault reached through the scalar body of a tensor operation.
pub fn arithmetic_fault(name: &str, from: DType, to: DType) -> Option<Fault> {
    match name {
        "add" | "sub" | "mul" | "neg" | "square" if !from.floating() && from != DType::Bool => {
            Some(Fault::IntegerOverflow)
        }
        "convert" | "cast"
            if from != to && from != DType::Bool && !(from.floating() && to.floating()) =>
        {
            Some(Fault::NotExact)
        }
        _ => None,
    }
}
/// Compare every occurrence of the aligned shape, including the result.
pub fn elementwise(types: &[Type]) -> Result<Checks> {
    let first = types.first().ok_or(COUNT)?.shape()?;
    let mut out = Checks::default();
    let mut seen = Occurrences::default();
    for ty in types {
        let shape = ty.shape()?;
        if shape.len() != first.len() {
            return Err(SHAPE);
        }
        out.shape(&shape)?;
        for (i, (x, y)) in first.iter().zip(&shape).enumerate() {
            seen.record(i as u64, x, y, &mut out)?;
        }
    }
    out.bindings.push(elements(&first)?);
    Ok(out)
}
/// A derived body extent. Balance the tree so a wide tensor does not
/// consume a level of nesting per axis.
fn elements(shape: &[Dim]) -> Result<Dim> {
    Dim::check_product(shape)?;
    fn product(xs: &[Dim]) -> Dim {
        match xs {
            [] => Dim::Literal(1),
            [x] => x.clone(),
            _ => {
                let (a, b) = xs.split_at(xs.len() / 2);
                Dim::Product(Box::new(product(a)), Box::new(product(b)))
            }
        }
    }
    Ok(product(shape))
}
pub fn reshape(input: &[Dim], output: &[Dim]) -> Result<Checks> {
    let a = elements(input)?;
    let b = elements(output)?;
    let mut out = Checks::default();
    out.shape(input)?;
    out.shape(output)?;
    match a.compare(&b)? {
        Comparison::False => return Err(Refusal::new("ElementCount", "elements")),
        Comparison::Unknown => out
            .guards
            .push((Constraint::Equal(a, b), Fault::ElementCount)),
        Comparison::True => (),
    }
    Ok(out)
}
/// Where a cut axis came from, after tracing views and nested calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AxisOrigin {
    Known(Vec<(usize, usize)>),
    Unknown,
}
impl Control {
    pub fn check_writing(
        &self,
        slot: &Slot,
        origins: &[AxisOrigin],
    ) -> std::result::Result<(), crate::Error> {
        crate::edit::declared(&crate::Role::Mechanism(slot.clone()))?;
        let Self::Scan {
            sequences, reverse, ..
        } = self
        else {
            return Ok(());
        };
        let Some(Writing {
            port,
            axis,
            backward,
        }) = slot.writing
        else {
            return Ok(());
        };
        if origins.len() as u64 != *sequences {
            return Err(crate::Error::Invalid(
                "trace the axis of every scan sequence",
            ));
        }
        for origin in origins {
            let AxisOrigin::Known(sources) = origin else {
                return Err(crate::Error::Invalid(
                    "trace the scan axis to the writing port",
                ));
            };
            if sources.contains(&(port, axis)) && backward != *reverse {
                return Err(crate::Error::Invalid(
                    "run each scan over the writing axis in the writing direction",
                ));
            }
        }
        Ok(())
    }
    pub fn check(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[Boundary],
        literal: Option<i128>,
    ) -> Result<Checks> {
        use Control::*;
        if results.is_empty() {
            return Err(COUNT);
        }
        let mut out = Checks::default();
        match (self, children) {
            (Call, [child]) => {
                let check = child.bind(args, results)?;
                out.fresh.clone_from(&check.fresh);
                out.children.push(check);
            }
            (Cond | Switch, branches)
                if !branches.is_empty() && (*self == Switch || branches.len() == 2) =>
            {
                let (condition, rest) = args.split_first().ok_or(COUNT)?;
                let Type::Tensor(p, axes) = condition else {
                    return Err(SHAPE);
                };
                let valid = matches!(
                    (self, p.element),
                    (Cond, Element::Concrete(DType::Bool))
                        | (
                            Switch,
                            Element::Concrete(DType::I32 | DType::I64 | DType::U32 | DType::U64)
                        )
                );
                if !valid {
                    return Err(ELEMENT);
                }
                if p.unit.is_some() {
                    return Err(UNIT);
                }
                if !axes.is_empty() {
                    return Err(SHAPE);
                }
                for child in branches {
                    let checks = child.bind(rest, results)?;
                    if !checks.fresh.is_empty() {
                        return Err(MULTIPLE);
                    }
                    out.children.push(checks);
                }
                if *self == Switch {
                    if literal.is_some_and(|i| i < 0 || i >= branches.len() as i128) {
                        return Err(Refusal::new("SwitchIndexOutside", "index"));
                    }
                    out.stops = true;
                }
            }
            (Map { sliced, axis }, [body]) => out.rounds(args, results, body, 0, *sliced, *axis)?,
            (
                Scan {
                    carries,
                    sequences,
                    axis,
                    ..
                },
                [body],
            ) => out.rounds(args, results, body, *carries, *sequences, *axis)?,
            (While { carries, .. }, [test, body]) => {
                let n = index(*carries)?;
                if n == 0 || n > args.len() || results.len() != n {
                    return Err(COUNT);
                }
                for (x, y) in args.iter().zip(results) {
                    same(x, y, &mut out)?;
                }
                constants(&args[n..])?;
                let ordinary = args
                    .iter()
                    .filter(|x| !matches!(x, Type::State(_) | Type::Key(..) | Type::Token(_)))
                    .cloned()
                    .collect::<Vec<_>>();
                if matches!(test.yields.as_slice(),[Type::Tensor(p,_)] if p.unit.is_some()) {
                    return Err(UNIT);
                }
                let boolean = Type::Tensor(
                    Precision {
                        element: Element::Concrete(DType::Bool),
                        floor: None,
                        unit: None,
                    },
                    vec![],
                );
                out.children.push(test.bind(&ordinary, &[boolean])?);
                out.children.push(body.bind(args, results)?);
                out.stops = true;
            }
            _ => return Err(COUNT),
        }
        for t in results {
            t.walk_axes(|_, x| out.sign(x))?;
        }
        Ok(out)
    }
}
fn constants(types: &[Type]) -> Result<()> {
    for ty in types {
        match ty {
            Type::State(_) => return Err(STATE),
            _ if ty.key() => return Err(Refusal::new("KeyReused", "key")),
            Type::Token(_) => return Err(Refusal::new("TokenMisused", "token")),
            _ => (),
        }
    }
    Ok(())
}
impl Checks {
    fn rounds(
        &mut self,
        args: &[Type],
        results: &[Type],
        body: &Boundary,
        carries: u64,
        sequences: u64,
        axis: u8,
    ) -> Result<()> {
        if sequences == 0 {
            return Err(SETTING);
        }
        let (c, n, axis) = (index(carries)?, index(sequences)?, usize::from(axis));
        let end = c.checked_add(n).ok_or(COUNT)?;
        if end > args.len() || c > results.len() {
            return Err(COUNT);
        }
        let mut params = args.to_vec();
        let mut yields = results.to_vec();
        let mut first = None;
        let mut seen = Occurrences::default();
        for ty in params[c..end].iter_mut().chain(&mut yields[c..]) {
            let Type::Tensor(_, dims) = ty else {
                return Err(AXIS);
            };
            if axis >= dims.len() {
                return Err(AXIS);
            }
            let d = dims.remove(axis).dim;
            seen.record(0, first.get_or_insert_with(|| d.clone()), &d, self)?;
        }
        for (x, y) in args[..c].iter().zip(&results[..c]) {
            same(x, y, self)?;
        }
        constants(&args[end..])?;
        let checks = body.bind(&params, &yields)?;
        if !checks.fresh.is_empty() {
            return Err(MULTIPLE);
        }
        self.children.push(checks);
        Ok(())
    }
}
