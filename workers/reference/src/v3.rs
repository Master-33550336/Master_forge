//! Reference execution for typed air-se/3 rows. A child is entered only
//! through the visit callback, after the row's own checks have passed.
use super::{
    Element, Error::*, MAX_ELEMENTS, Node, Number, Result, Tensor, Type, count, ops, types,
};
use mf_air::inspection::v3_types::{
    Axis, AxisRole, Boundary, Checks, Control, Dim, Element as E, Fault, Length, Precision, Scope,
    Stop, Type as Port, VisitLengths,
};

mod state;
pub use state::{StatePart, StateValue};

pub fn positions(n: i64) -> Result<Tensor> {
    let n = usize::try_from(n).map_err(|_| ShapeMismatch)?;
    count(&[n])?;
    Ok(Tensor {
        ty: Type::Array(Element::I64, vec![n]),
        data: (0..n).map(|i| Number::Int(i as i128)).collect(),
    })
}
pub fn extent(d: &Dim, lengths: &[i64]) -> Result<Tensor> {
    let n = d.extent(lengths).map_err(|e| {
        if e.kind == "ProductTooLarge" {
            Budget
        } else {
            ShapeMismatch
        }
    })?;
    Ok(Tensor {
        ty: Type::Array(Element::I64, vec![]),
        data: [Number::Int(n.into())].into(),
    })
}
fn input(t: &Tensor) -> Result<()> {
    let dims =
        t.ty.array()?
            .1
            .iter()
            .map(|&n| Ok(Dim::Literal(n.try_into().map_err(|_| Budget)?)))
            .collect::<Result<Vec<_>>>()?;
    Dim::check_product(&dims).map_err(|_| Budget)?;
    t.check("input")
}
fn scalar(t: &Tensor) -> Result<i128> {
    let (_, []) = t.ty.array()? else {
        return Err(ShapeMismatch);
    };
    let [Number::Int(n)] = &*t.data else {
        return Err(ShapeMismatch);
    };
    Ok(*n)
}
/// Slice a concrete tensor. This helper does not bind a symbolic length.
pub fn prefix(x: &Tensor, k: &Tensor) -> Result<Tensor> {
    input(x)?;
    input(k)?;
    let (Element::I32, [width]) = x.ty.array()? else {
        return Err(ShapeMismatch);
    };
    if k.ty.array()?.0 == Element::Bool {
        return Err(ShapeMismatch);
    }
    let n = usize::try_from(scalar(k)?).map_err(|_| ShapeMismatch)?;
    if n > *width {
        return Err(ShapeMismatch);
    }
    Ok(Tensor {
        ty: Type::Array(Element::I32, vec![n]),
        data: x.data[..n].into(),
    })
}
pub fn arithmetic(name: &str, element: Element, args: &[Tensor]) -> Result<Tensor> {
    if !matches!(name, "add" | "sub" | "mul" | "neg" | "square" | "convert") {
        return Err(Unsupported(name.into()));
    }
    for t in args {
        input(t)?;
    }
    let dims = args.first().ok_or(ShapeMismatch)?.ty.array()?.1;
    let mut n = Node::new(name, 0);
    n.types.push(Type::Array(element, dims.to_vec()));
    let result = ops::eval(&n, &args.iter().collect::<Vec<_>>())?;
    result.check(name)?;
    Ok(result)
}
fn port(ty: &Type) -> Result<Port> {
    let (e, dims) = ty.array()?;
    let mut axes = vec![];
    for &n in dims {
        axes.push(Axis {
            dim: Dim::Literal(n.try_into().map_err(|_| Budget)?),
            role: AxisRole::None,
        });
    }
    Ok(Port::Tensor(
        Precision {
            element: E::Concrete(types::dtype(e)?),
            unit: None,
            floor: None,
        },
        axes,
    ))
}
fn item(ty: &Type, axis: usize) -> Result<Type> {
    let (e, d) = ty.array()?;
    if axis >= d.len() {
        return Err(AxisMissing);
    }
    let mut shape = d.to_vec();
    shape.remove(axis);
    Ok(Type::Array(e, shape))
}
/// Row-major blocks after the selected axis. An empty slice has no blocks,
/// even if its trailing stride would overflow.
fn stride(ty: &Type, axis: usize) -> Result<usize> {
    let dims = ty.array()?.1;
    if count(dims)? == 0 {
        return Ok(1);
    }
    count(&dims[axis + 1..])
}
fn slice(x: &Tensor, axis: usize, j: usize, steps: usize) -> Result<Tensor> {
    let ty = item(&x.ty, axis)?;
    let width = stride(&x.ty, axis)?;
    let mut data = Vec::with_capacity(x.data.len() / steps);
    if !x.data.is_empty() {
        for block in x.data.chunks_exact(steps * width) {
            data.extend_from_slice(&block[j * width..(j + 1) * width]);
        }
    }
    Ok(Tensor {
        ty,
        data: data.into(),
    })
}
fn verify(ys: &[Tensor], expected: &[Type]) -> Result<()> {
    if ys.len() != expected.len() {
        return Err(ShapeMismatch);
    }
    for (y, t) in ys.iter().zip(expected) {
        if &y.ty != t {
            return Err(ShapeMismatch);
        }
        y.check("result")?;
    }
    Ok(())
}
/// The callback receives the child number, input position and the frame.
/// Its effects are committed in visit order. A fault leaves no partial result.
pub fn run_control(
    control: Control,
    args: &[Tensor],
    results: &[Type],
    children: &[Boundary],
    visit: impl FnMut(usize, usize, &[Tensor]) -> Result<Vec<Tensor>>,
) -> Result<Vec<Tensor>> {
    let inputs = args
        .iter()
        .map(|x| port(&x.ty))
        .collect::<Result<Vec<_>>>()?;
    let outputs = results.iter().map(port).collect::<Result<Vec<_>>>()?;
    TypedControl {
        op: control,
        inputs: &inputs,
        outputs: &outputs,
        children,
    }
    .run(args, results, &[], visit)
}

/// Validate the symbolic row once before looking at concrete lengths.
/// A comparison that remains open on a child runs only on entry to it.
pub struct TypedControl<'a> {
    pub op: Control,
    pub inputs: &'a [Port],
    pub outputs: &'a [Port],
    pub children: &'a [Boundary],
}
fn matches_port(port: &Port, ty: &Type, lengths: &VisitLengths, output: bool) -> Result<()> {
    let Port::Tensor(p, axes) = port else {
        return Err(ShapeMismatch);
    };
    let (e, d) = ty.array()?;
    if p.element != E::Concrete(types::dtype(e)?) || d.len() != axes.len() {
        return Err(ShapeMismatch);
    }
    for (axis, &width) in axes.iter().zip(d) {
        match lengths.extent(&axis.dim)? {
            Some(n) if n as u64 == width as u64 => (),
            None if output => (),
            _ => return Err(ShapeMismatch),
        }
    }
    Ok(())
}
impl From<Stop> for super::Error {
    fn from(s: Stop) -> Self {
        match s {
            Stop::Limit => Budget,
            Stop::Fault(f) => match f {
                Fault::ShapeMismatch => ShapeMismatch,
                Fault::AxisMissing => AxisMissing,
                Fault::ElementCount => ElementCount,
                Fault::NotPermutation => NotPermutation,
                Fault::SettingInvalid => SettingInvalid,
                Fault::EmptyAxis => EmptyAxis,
                Fault::IntegerOverflow => IntegerOverflow,
                Fault::NotExact => NotExact,
                Fault::IndexOutside => IndexOutside,
                Fault::DivisorNotPositive => DivisorNotPositive,
                Fault::SwitchIndexOutside => SwitchIndexOutside,
                Fault::LoopBoundExceeded => LoopBoundExceeded,
                Fault::OpaqueFault => OpaqueFault,
            },
        }
    }
}

/// The checked operation supplies the computation. It sees only the
/// selected operands. The caller can allocate results only after success.
pub fn run_producer(
    checks: &Checks,
    args: &[Tensor],
    lengths: &[Option<i64>],
    body: &[VisitLengths],
    mut compute: impl FnMut(&str, &[&Tensor]) -> Result<i64>,
) -> Result<VisitLengths> {
    for arg in args {
        input(arg)?;
    }
    checks.produce(lengths, body, |name, selectors| {
        let selected = selectors
            .iter()
            .map(|&k| {
                args.get(usize::try_from(k).map_err(|_| InvalidProgram)?)
                    .ok_or(InvalidProgram)
            })
            .collect::<Result<Vec<_>>>()?;
        compute(name, &selected)
    })
}

impl TypedControl<'_> {
    pub fn run(
        &self,
        args: &[Tensor],
        results: &[Type],
        lengths: &[i64],
        mut visit: impl FnMut(usize, usize, &[Tensor]) -> Result<Vec<Tensor>>,
    ) -> Result<Vec<Tensor>> {
        let inputs = lengths.iter().copied().map(Some).collect::<Vec<_>>();
        self.execute(None, args, results, &inputs, |i, j, frame, produced| {
            let ys = visit(i, j, frame)?;
            // A bare result axis exposes a computed value directly. Do
            // not infer a length by inverting an expression.
            let boundary = &self.children[i];
            let mut seen = std::collections::BTreeSet::new();
            for (formal, y) in boundary.yields.iter().zip(&ys) {
                let Port::Tensor(_, axes) = formal else {
                    continue;
                };
                for (axis, &width) in axes.iter().zip(y.ty.array()?.1) {
                    if let Dim::Length(k) = axis.dim
                        && matches!(
                            boundary.scope.lengths.get(k as usize),
                            Some(Length::Fresh(_))
                        )
                        && seen.insert(k)
                    {
                        produced.push((k, i64::try_from(width).map_err(|_| Budget)?));
                    }
                }
            }
            Ok(ys)
        })
    }
    /// Use caller declarations to distinguish new result names from
    /// checks against independent inputs. Report one value per child
    /// producer, including private ones, in the selected visit only.
    pub fn run_in(
        &self,
        caller: &Scope,
        args: &[Tensor],
        results: &[Type],
        lengths: &[Option<i64>],
        visit: impl FnMut(usize, usize, &[Tensor], &mut Vec<(u64, i64)>) -> Result<Vec<Tensor>>,
    ) -> Result<Vec<Tensor>> {
        self.execute(Some(caller), args, results, lengths, visit)
    }
    /// A call can return data-dependent widths without a predicted
    /// result type. Publish values and bindings together after all checks.
    pub fn call_in(
        &self,
        caller: &Scope,
        args: &[Tensor],
        lengths: &[Option<i64>],
        visit: impl FnOnce(&[Tensor], &mut Vec<(u64, i64)>) -> Result<Vec<Tensor>>,
    ) -> Result<(Vec<Tensor>, VisitLengths)> {
        if self.op != Control::Call {
            return Err(InvalidProgram);
        }
        let checks = self.prepare(Some(caller), args, None, lengths)?;
        self.call_results(&checks, args, lengths, visit)
    }
    fn call_results(
        &self,
        checks: &Checks,
        args: &[Tensor],
        lengths: &[Option<i64>],
        visit: impl FnOnce(&[Tensor], &mut Vec<(u64, i64)>) -> Result<Vec<Tensor>>,
    ) -> Result<(Vec<Tensor>, VisitLengths)> {
        let mut produced = Vec::new();
        let ys = visit(args, &mut produced)?;
        let values = checks.return_values(lengths, &produced)?;
        if ys.len() != self.outputs.len() {
            return Err(ShapeMismatch);
        }
        for (p, y) in self.outputs.iter().zip(&ys) {
            matches_port(p, &y.ty, &values, false)?;
            y.check("result")?;
        }
        Ok((ys, values))
    }
    fn prepare(
        &self,
        caller: Option<&Scope>,
        args: &[Tensor],
        results: Option<&[Type]>,
        lengths: &[Option<i64>],
    ) -> Result<Checks> {
        let control = self.op;
        let children = self.children;
        let checks = control
            .check_in(self.inputs, self.outputs, children, None, caller)
            .map_err(|err| match err.kind {
                "AxisMissing" => AxisMissing,
                "SettingInvalid" => SettingInvalid,
                "ProductTooLarge" | "LimitExceeded" => Budget,
                _ => ShapeMismatch,
            })?;
        if self.inputs.len() != args.len()
            || results.is_some_and(|ys| self.outputs.len() != ys.len())
        {
            return Err(ShapeMismatch);
        }
        let entry = checks.entry_values(lengths)?;
        for (p, t) in self.inputs.iter().zip(args) {
            input(t)?;
            matches_port(p, &t.ty, &entry, false)?;
        }
        for (p, t) in self.outputs.iter().zip(results.into_iter().flatten()) {
            matches_port(p, t, &entry, true)?;
        }
        Ok(checks)
    }
    fn execute(
        &self,
        caller: Option<&Scope>,
        args: &[Tensor],
        results: &[Type],
        lengths: &[Option<i64>],
        mut visit: impl FnMut(usize, usize, &[Tensor], &mut Vec<(u64, i64)>) -> Result<Vec<Tensor>>,
    ) -> Result<Vec<Tensor>> {
        let control = self.op;
        let children = self.children;
        let checks = self.prepare(caller, args, Some(results), lengths)?;
        if control == Control::Call {
            let (ys, _) = self.call_results(&checks, args, lengths, |frame, produced| {
                visit(0, 0, frame, produced)
            })?;
            verify(&ys, results)?;
            return Ok(ys);
        }
        let mut enter = |i: usize, j, frame: &[Tensor], expected: &[Type]| {
            let child = checks.children.get(i).ok_or(InvalidProgram)?;
            child.entry_values(lengths)?;
            let mut produced = Vec::new();
            let ys = visit(i, j, frame, &mut produced)?;
            child.return_values(lengths, &produced)?;
            verify(&ys, expected)?;
            Ok(ys)
        };
        let (c, s, axis, reverse) = match control {
            Control::Call => unreachable!("call handled above"),
            Control::Switch | Control::Cond => {
                let (selector, rest) = args.split_first().ok_or(ShapeMismatch)?;
                let n = scalar(selector)?;
                let i = if control == Control::Cond {
                    usize::from(n == 0)
                } else {
                    usize::try_from(n)
                        .ok()
                        .filter(|i| *i < children.len())
                        .ok_or(SwitchIndexOutside)?
                };
                return enter(i, 0, rest, results);
            }
            Control::While { carries, maximum } => {
                let mut frame = args.to_vec();
                for round in 0..=16 * MAX_ELEMENTS {
                    let test = enter(0, round, &frame, &[Type::Array(Element::Bool, vec![])])?;
                    if scalar(&test[0])? == 0 {
                        frame.truncate(carries as usize);
                        return Ok(frame);
                    }
                    if maximum == Some(round as u64) {
                        return Err(LoopBoundExceeded);
                    }
                    if round == 16 * MAX_ELEMENTS {
                        return Err(Budget);
                    }
                    let ys = enter(1, round, &frame, results)?;
                    frame[..ys.len()].clone_from_slice(&ys);
                }
                return Err(Budget);
            }
            Control::Map { sliced, axis } => (0, sliced as usize, axis as usize, false),
            Control::Scan {
                carries,
                sequences,
                axis,
                reverse,
            } => (carries as usize, sequences as usize, axis as usize, reverse),
        };
        let steps = args[c].ty.array()?.1[axis];
        if steps > 16 * MAX_ELEMENTS {
            return Err(Budget);
        }
        let mut frame = args.to_vec();
        let mut expected = results[..c].to_vec();
        let mut stacks = vec![];
        let mut fuel = 16 * MAX_ELEMENTS;
        for ty in &results[c..] {
            expected.push(item(ty, axis)?);
            let n = count(ty.array()?.1)?;
            fuel = fuel.checked_sub(n).ok_or(Budget)?;
            stacks.push(vec![Number::Int(0); n]);
        }
        for round in 0..steps {
            let j = if reverse { steps - 1 - round } else { round };
            fuel = fuel.checked_sub(1).ok_or(Budget)?;
            for i in c..c + s {
                fuel = fuel.checked_sub(args[i].data.len() / steps).ok_or(Budget)?;
                frame[i] = slice(&args[i], axis, j, steps)?;
            }
            let ys = enter(0, j, &frame, &expected)?;
            frame[..c].clone_from_slice(&ys[..c]);
            for ((dest, ty), y) in stacks.iter_mut().zip(&results[c..]).zip(&ys[c..]) {
                if dest.is_empty() {
                    continue;
                }
                let width = stride(ty, axis)?;
                for (src, block) in y
                    .data
                    .chunks_exact(width)
                    .zip(dest.chunks_exact_mut(width * steps))
                {
                    block[j * width..(j + 1) * width].copy_from_slice(src);
                }
            }
        }
        frame.truncate(c);
        frame.extend(results[c..].iter().zip(stacks).map(|(ty, data)| Tensor {
            ty: ty.clone(),
            data: data.into(),
        }));
        Ok(frame)
    }
}

pub fn roll(x: &Tensor, axis: u8, shift: i32) -> Result<Tensor> {
    input(x)?;
    if !(-8388608..=8388607).contains(&shift) {
        return Err(SettingInvalid);
    }
    let mut n = Node::new("roll", u32::from(axis) | ((shift as u32) << 8));
    n.types.push(x.ty.clone());
    ops::eval(&n, &[x])
}
/// Keep the selected axes as a list. The older mask cannot name axis 32.
pub fn reduce_max(x: &Tensor, axes: &[u8]) -> Result<Tensor> {
    input(x)?;
    let (e, shape) = x.ty.array()?;
    if !super::numbers::floating(e) {
        return Err(ShapeMismatch);
    }
    let mut selected = vec![false; shape.len()];
    for &axis in axes {
        let flag = selected.get_mut(usize::from(axis)).ok_or(AxisMissing)?;
        if *flag {
            return Err(AxisRepeated);
        }
        *flag = true;
    }
    if axes.iter().any(|&axis| shape[usize::from(axis)] == 0) {
        return Err(EmptyAxis);
    }
    let dims = shape
        .iter()
        .zip(&selected)
        .filter_map(|(&n, &cut)| (!cut).then_some(n))
        .collect::<Vec<_>>();
    let mut data = vec![None; count(&dims)?];
    for (mut offset, &value) in x.data.iter().enumerate() {
        let (mut dest, mut stride) = (0, 1);
        for (&width, &cut) in shape.iter().zip(&selected).rev() {
            if !cut {
                dest += stride * (offset % width);
                stride *= width;
            }
            offset /= width;
        }
        data[dest] = Some(match data[dest] {
            None => value,
            Some(prev) => ops::binary("reduce_max", prev, value, e)?,
        });
    }
    let data = data
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or(ShapeMismatch)?;
    Ok(Tensor {
        ty: Type::Array(e, dims),
        data: data.into(),
    })
}

/// Evaluate one admitted scalar cast. The source walk keeps intermediate
/// floats in f64 until this row, even for a narrower declared operand.
pub fn cast(name: &str, to: Element, x: &Tensor) -> Result<Tensor> {
    let (from, []) = x.ty.array()? else {
        return Err(ShapeMismatch);
    };
    let [value] = *x.data else {
        return Err(ShapeMismatch);
    };
    x.check(name)?;
    super::numbers::supported(to, name)?;
    let value = match name {
        "core.scalar/cast@1" => value,
        "core.scalar/cast@2" if super::numbers::floating(from) && to == Element::U64 => {
            let Number::Float(n) = value else {
                return Err(ShapeMismatch);
            };
            Number::Float(n.round_ties_even())
        }
        "core.scalar/cast@2" => return Err(ShapeMismatch),
        _ => return Err(Unsupported(name.into())),
    };
    // The exact conversion checks nonfinite values and the integer range
    // after rounding, before any narrowing to u64.
    Ok(Tensor {
        ty: Type::Array(to, vec![]),
        data: [value.convert(to)?].into(),
    })
}
