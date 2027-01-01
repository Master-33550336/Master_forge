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

// Keep a region and its producer ledger paired when slicing ports or
// visiting siblings. Standalone boundary checks have no ledger.
struct Child<'a> {
    boundary: &'a Boundary,
    sources: Option<&'a Producers>,
}

impl<'a> Child<'a> {
    fn boundaries(children: &'a [Boundary]) -> Vec<Self> {
        children
            .iter()
            .map(|boundary| Self {
                boundary,
                sources: None,
            })
            .collect()
    }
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
        self.check_in(args, results, children, literal, None)
    }
    /// Check a standalone visit with the caller's length declarations.
    pub fn check_in(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[Boundary],
        literal: Option<i128>,
        caller: Option<&Scope>,
    ) -> Result<Checks> {
        let checks = self.check_ports(
            args,
            results,
            &Child::boundaries(children),
            literal,
            caller,
            false,
        )?;
        checks.check_index()?;
        checks.constants.check()?;
        checks.constants.tokens()?;
        Ok(checks)
    }
    /// A region checks constants after all rows and yields. Pass these
    /// checks to its source ledger, including for unused rows.
    pub fn check_row(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[Boundary],
        literal: Option<i128>,
        caller: &Scope,
    ) -> Result<Checks> {
        self.check_ports(
            args,
            results,
            &Child::boundaries(children),
            literal,
            Some(caller),
            false,
        )
    }
    /// Use a checked region, including guards on private and unused rows.
    /// A boundary alone describes the ports but not their computations.
    pub fn check_row_with_sources(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[&RowSources<'_>],
        literal: Option<i128>,
        caller: &Scope,
    ) -> Result<Checks> {
        let checked = children
            .iter()
            .map(|rows| {
                rows.finish()?;
                Ok((rows.boundary.ok_or(UNBOUND)?, &rows.producers))
            })
            .collect::<Result<Vec<_>>>()?;
        self.check_regions(args, results, &checked, literal, caller, false)
    }
    pub(crate) fn check_regions(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[(&Boundary, &Producers)],
        literal: Option<i128>,
        caller: &Scope,
        signature_checked: bool,
    ) -> Result<Checks> {
        let regions = children
            .iter()
            .map(|&(boundary, sources)| Child {
                boundary,
                sources: Some(sources),
            })
            .collect::<Vec<_>>();
        self.check_ports(
            args,
            results,
            &regions,
            literal,
            Some(caller),
            signature_checked,
        )
    }
    fn check_ports(
        &self,
        args: &[Type],
        results: &[Type],
        children: &[Child<'_>],
        literal: Option<i128>,
        caller: Option<&Scope>,
        signature_checked: bool,
    ) -> Result<Checks> {
        use Control::*;
        if results.is_empty() {
            return Err(COUNT);
        }
        let mut out = Checks::with_region_elements(signature_checked);
        match (self, children) {
            (Call, [child]) => {
                out.call = true;
                out.admit_child(child, args, results, caller)?;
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
                // Region admission has already constrained this slot to the
                // selector types of the signature. A standalone check has not.
                if !(valid || signature_checked && matches!(p.element, Element::Variable(_))) {
                    return Err(ELEMENT);
                }
                if p.unit.is_some() {
                    return Err(UNIT);
                }
                if !axes.is_empty() {
                    return Err(SHAPE);
                }
                for child in branches {
                    out.admit_child(child, rest, results, None)?;
                }
                out.stops = *self == Switch;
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
                out.constants.record(&args[n..]);
                let ordinary = args
                    .iter()
                    .filter(|x| !matches!(x, Type::State(_) | Type::Key(..) | Type::Token(_)))
                    .cloned()
                    .collect::<Vec<_>>();
                if matches!(test.boundary.yields.as_slice(),[Type::Tensor(p,_)] if p.unit.is_some())
                {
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
                out.admit_child(test, &ordinary, &[boolean], None)?;
                out.admit_child(body, args, results, None)?;
                out.stops = true;
            }
            _ => return Err(COUNT),
        }
        // A cut axis still contributes factors to the full port.
        out.ports(args)?;
        out.ports(results)?;
        for t in results {
            t.walk_axes(|_, x| out.sign(x))?;
        }
        for child in &out.children {
            child.sources()?;
            out.required.extend_from_slice(&child.required);
            if *self != Call
                && let Some(e) = &child.export_error
            {
                return Err(e.clone());
            }
        }
        // Preserve the order of port and source errors before checking
        // ranges. The child bindings already include their own aliases.
        for (i, child) in children.iter().enumerate() {
            if let Some(sources) = child.sources {
                out.child_sources(i, sources)?;
            }
        }
        // A row checks source availability before its constant index.
        out.invalid_index =
            *self == Switch && literal.is_some_and(|i| i < 0 || i >= children.len() as i128);
        Ok(out)
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(super) struct Constants {
    state: bool,
    key: bool,
    token: bool,
}
impl Constants {
    fn record(&mut self, types: &[Type]) {
        for ty in types {
            self.state |= matches!(ty, Type::State(_));
            self.key |= ty.key();
            self.token |= matches!(ty, Type::Token(_));
        }
    }
    pub(super) fn merge(&mut self, other: Self) {
        self.state |= other.state;
        self.key |= other.key;
        self.token |= other.token;
    }
    pub(super) fn check(&self) -> Result<()> {
        if self.state {
            return Err(STATE);
        }
        if self.key {
            return Err(Refusal::new("KeyReused", "key"));
        }
        Ok(())
    }
    pub(super) fn tokens(&self) -> Result<()> {
        if self.token {
            return Err(Refusal::new("TokenMisused", "token"));
        }
        Ok(())
    }
}
impl Checks {
    pub(super) fn check_index(&self) -> Result<()> {
        if self.invalid_index {
            return Err(Refusal::new("SwitchIndexOutside", "index"));
        }
        Ok(())
    }

    fn admit_child(
        &mut self,
        child: &Child<'_>,
        args: &[Type],
        results: &[Type],
        caller: Option<&Scope>,
    ) -> Result<()> {
        let check = child.boundary.bind_child(
            args,
            results,
            caller,
            child.sources,
            self.region_elements,
        )?;
        if self.call {
            self.fresh.clone_from(&check.fresh);
            self.local.clone_from(&check.local);
            for &k in &check.local {
                if let Length::Fresh(range) = &child.boundary.scope.lengths[index(k)?] {
                    for end in range.ends() {
                        for v in end.variables()? {
                            if check.local.contains(&v) {
                                self.precedes.push((v, k));
                            }
                        }
                    }
                }
            }
        }
        self.children.push(check);
        Ok(())
    }

    fn rounds(
        &mut self,
        args: &[Type],
        results: &[Type],
        body: &Child<'_>,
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
        self.constants.record(&args[end..]);
        self.admit_child(body, &params, &yields, None)
    }
}
