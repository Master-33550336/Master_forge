use super::{Error::*, *};

#[derive(Clone)]
enum Value {
    Tensor(Tensor),
    Tuple(Arc<[Value]>),
}
impl Value {
    fn tensor(&self) -> Result<&Tensor> {
        match self {
            Self::Tensor(t) => Ok(t),
            _ => Err(ShapeMismatch),
        }
    }
    fn flatten(
        &self,
        into: &mut Vec<Tensor>,
        depth: usize,
        budget: &mut Option<ReferenceBudget>,
    ) -> Result<()> {
        if depth > MAX_TYPE_DEPTH || into.len() >= mf_wire::MAX_LINKS {
            return Err(Budget);
        }
        match self {
            Self::Tensor(t) => push_tensor(into, t, budget)?,
            Self::Tuple(parts) => {
                for value in parts.iter() {
                    value.flatten(into, depth + 1, budget)?
                }
            }
        }
        Ok(())
    }
}

// Clones share the data Arc, but each owns its descriptor and shape.
fn reserve_tensor(budget: &mut ReferenceBudget, t: &Tensor) -> Result<()> {
    budget.reserve::<Tensor>(1)?;
    budget.reserve::<usize>(t.ty.array()?.1.len())
}

fn push_tensor(
    into: &mut Vec<Tensor>,
    t: &Tensor,
    budget: &mut Option<ReferenceBudget>,
) -> Result<()> {
    if let Some(budget) = budget {
        budget.poll(into.len())?;
        reserve_tensor(budget, t)?;
        into.try_reserve_exact(1).map_err(|_| ReferenceTooLarge)?;
    }
    into.push(t.clone());
    Ok(())
}

// An argument clone owns its shape. A tuple clone shares its member Arc.
fn reserve_arguments(
    budget: &mut ReferenceBudget,
    names: &[String],
    env: &BTreeMap<&str, Value>,
) -> Result<()> {
    budget.reserve::<Value>(names.len())?;
    for name in names {
        if let Value::Tensor(t) = env.get(name.as_str()).ok_or(InvalidProgram)? {
            budget.reserve::<usize>(t.ty.array()?.1.len())?;
        }
    }
    Ok(())
}

struct Run<'a> {
    program: &'a Program,
    inputs: &'a [Tensor],
    state: Vec<Tensor>,
    fuel: usize,
    budget: Option<ReferenceBudget>,
}
pub fn reference(program: &Program, inputs: &[Tensor]) -> Result<Report> {
    execute(program, inputs, None)
}

/// Execute the full declared shapes against the caller's working set and deadline.
/// The sealed entry without a grant retains its original resource profile.
pub fn reference_with_budget(
    program: &Program,
    inputs: &[Tensor],
    budget: ReferenceBudget,
) -> Result<Report> {
    execute(program, inputs, Some(budget))
}

fn execute(
    program: &Program,
    inputs: &[Tensor],
    budget: Option<ReferenceBudget>,
) -> Result<Report> {
    arithmetic()?;
    budget::poll(budget, 0)?;
    let mut fuel = if budget.is_some() {
        usize::MAX
    } else {
        16 * MAX_ELEMENTS
    };
    types::check(program, &mut fuel, budget)?;
    let mut run = Run {
        program,
        inputs,
        state: vec![],
        fuel,
        budget,
    };
    let mut outputs = vec![];
    for value in run.region("main", &[], 0)? {
        value.flatten(&mut outputs, 0, &mut run.budget)?
    }
    let state = run.state;
    let mut nonfinite = 0;
    for t in outputs.iter().chain(&state) {
        for (i, v) in t.data.iter().enumerate() {
            budget::poll(budget, i)?;
            nonfinite += u64::from(matches!(v,Number::Float(x) if !x.is_finite()));
        }
    }
    budget::poll(budget, 0)?;
    Ok(Report {
        outputs,
        state,
        nonfinite,
    })
}
impl Run<'_> {
    // Reserve all live results before evaluating a node. Results stay in the
    // region environment until it exits. The caller already reserved the
    // declared returns, but state written by a child outlives that region.
    fn prepare(&mut self, n: &Node, env: &BTreeMap<&str, Value>) -> Result<usize> {
        let Some(budget) = &mut self.budget else {
            self.fuel = self.fuel.checked_sub(1).ok_or(Budget)?;
            for ty in &n.types {
                if let Type::Array(_, d) = ty {
                    self.fuel = self.fuel.checked_sub(count(d)?).ok_or(Budget)?;
                }
            }
            return Ok(0);
        };
        budget.check()?;
        budget.reserve::<(&str, Value)>(n.types.len())?;
        if n.op == "tuple" {
            reserve_arguments(budget, &n.args, env)?;
        }
        let mut scratch = 0;
        for ty in &n.types {
            if let Type::Array(_, dims) = ty {
                let len = ops::elements(dims).map_err(|_| ReferenceTooLarge)?;
                budget.reserve::<usize>(dims.len())?;
                budget.reserve::<Number>(len)?;
                scratch = scratch.max(len);
            }
        }
        // The temporary arguments and loop frame stay live across child calls.
        // Only tuple members and other results persist after this node.
        let before = budget.memory_bytes;
        reserve_arguments(budget, &n.args, env)?;
        if matches!(n.op.as_str(), "scan" | "while") {
            reserve_arguments(budget, &n.args, env)?;
        }
        let mut peak = *budget;
        peak.reserve::<Number>(scratch)?;
        Ok(before - budget.memory_bytes)
    }

    fn region(&mut self, name: &str, params: &[Value], depth: usize) -> Result<Vec<Value>> {
        nested(depth)?;
        let saved = self.budget;
        let state_start = self.state.len();
        let region = self.program.regions.get(name).ok_or(InvalidProgram)?;
        let mut env = BTreeMap::<&str, Value>::new();
        for n in &region.nodes {
            n.setting()?;
            let temporary = self.prepare(n, &env)?;
            let mut args = Vec::new();
            args.try_reserve_exact(n.args.len())
                .map_err(|_| ReferenceTooLarge)?;
            for name in &n.args {
                args.push(env.get(name.as_str()).ok_or(InvalidProgram)?.clone());
            }
            let ys = self.apply(n, &args, params, depth + 1)?;
            drop(args);
            if let Some(budget) = &mut self.budget {
                budget.memory_bytes = budget
                    .memory_bytes
                    .checked_add(temporary)
                    .ok_or(ReferenceTooLarge)?;
            }
            if ys.len() != n.results.len() || ys.len() != n.types.len() {
                return Err(ShapeMismatch);
            }
            for ((key, ty), val) in n.results.iter().zip(&n.types).zip(ys) {
                match &val {
                    Value::Tensor(t) if &t.ty == ty => t.check_with_budget(&n.op, self.budget)?,
                    Value::Tuple(_) if ty == &Type::Tuple => {}
                    _ => return Err(ShapeMismatch),
                }
                if env.insert(key, val).is_some() {
                    return Err(InvalidProgram);
                }
            }
        }
        // The return vector coexists with the environment. At the root it
        // also stays allocated while the report flattens repeated tuples.
        let mut peak = self.budget;
        let mut returns = Vec::new();
        if let Some(budget) = &mut peak {
            budget.reserve::<Value>(region.returns.len())?;
            returns
                .try_reserve_exact(region.returns.len())
                .map_err(|_| ReferenceTooLarge)?;
        }
        for name in &region.returns {
            let value = env.get(name.as_str()).ok_or(InvalidProgram)?;
            if let Some(budget) = &mut peak
                && let Value::Tensor(t) = value
            {
                budget.reserve::<usize>(t.ty.array()?.1.len())?;
            }
            returns.push(value.clone());
        }
        // A tuple can keep its component buffers alive across this boundary.
        // Keep the region charge in that case.
        if depth == 0 {
            self.budget = peak;
        } else if let Some(mut outer) = saved
            && !returns.iter().any(|v| matches!(v, Value::Tuple(_)))
        {
            for t in &self.state[state_start..] {
                reserve_tensor(&mut outer, t)?;
                outer.reserve::<Number>(t.data.len())?;
            }
            self.budget = Some(outer);
        }
        Ok(returns)
    }
    fn apply(
        &mut self,
        n: &Node,
        args: &[Value],
        params: &[Value],
        depth: usize,
    ) -> Result<Vec<Value>> {
        use Value::{Tensor as T, Tuple};
        let i = n.word as usize;
        let v = match (n.op.as_str(), args, n.regions.as_slice()) {
            ("input" | "weight", [], []) => T(self.inputs.get(i).ok_or(SettingInvalid)?.clone()),
            ("param", [], []) => params.get(i).ok_or(SettingInvalid)?.clone(),
            ("tuple", _, []) => Tuple(args.into()),
            ("proj", [Tuple(parts)], []) => parts.get(i).ok_or(SettingInvalid)?.clone(),
            ("state_in", [], []) => T(self.inputs.first().ok_or(SettingInvalid)?.clone()),
            ("state_out", [_, next], []) => {
                let next = next.tensor()?;
                push_tensor(&mut self.state, next, &mut self.budget)?;
                T(next.clone())
            }
            ("call", _, [body]) => return self.region(body, args, depth),
            ("cond", [T(c), rest @ ..], [yes, no]) => {
                return self.region(if c.data[0].truth() { yes } else { no }, rest, depth);
            }
            ("while", [_, ..], [test, body]) => {
                let mut frame = args.to_vec();
                let mut left = n.bound.ok_or(SettingInvalid)?;
                loop {
                    let result = self.region(test, &frame, depth)?;
                    let [T(c)] = result.as_slice() else {
                        return Err(ShapeMismatch);
                    };
                    if !c.data[0].truth() {
                        break;
                    }
                    left = left.checked_sub(1).ok_or(LoopBoundExceeded)?;
                    frame.splice(..1, self.region(body, &frame, depth)?);
                }
                frame.remove(0)
            }
            ("scan", [_, T(xs), ..], [body]) => {
                let (xe, xd) = xs.ty.array()?;
                let [steps, rest @ ..] = xd else {
                    return Err(ShapeMismatch);
                };
                let [_, yt] = n.types.as_slice() else {
                    return Err(ShapeMismatch);
                };
                let (_, yd) = yt.array()?;
                let mut frame = args.to_vec();
                let len = if self.budget.is_some() {
                    ops::elements(yd)?
                } else {
                    count(yd)?
                };
                let mut data = vec![Number::Int(0); len];
                for t in 0..*steps {
                    budget::poll(self.budget, t)?;
                    let j = if n.reverse { steps - 1 - t } else { t };
                    let width = xs.data.len() / steps;
                    frame[1] = T(Tensor {
                        ty: Type::Array(xe, rest.to_vec()),
                        data: xs.data[j * width..(j + 1) * width].into(),
                    });
                    let [carry, y] = self
                        .region(body, &frame, depth)?
                        .try_into()
                        .map_err(|_| ShapeMismatch)?;
                    let y = y.tensor()?;
                    let start = j * y.data.len();
                    data[start..start + y.data.len()].copy_from_slice(&y.data);
                    frame[0] = carry;
                }
                return Ok(vec![
                    frame.remove(0),
                    T(Tensor {
                        ty: yt.clone(),
                        data: data.into(),
                    }),
                ]);
            }
            ("rng_split" | "fold_in", [T(key), rest @ ..], []) => {
                let word = |v: Number| {
                    if let Number::Int(x) = v {
                        x as u32
                    } else {
                        unreachable!()
                    }
                };
                let key = [word(key.data[0]), word(key.data[1])];
                let child = |index| {
                    T(Tensor {
                        ty: key_type(),
                        data: block(key, index).map(|v| Number::Int(v.into())).into(),
                    })
                };
                match (n.op.as_str(), rest) {
                    ("rng_split", []) => {
                        return Ok((0..i).map(|j| child(j as u64)).collect());
                    }
                    ("fold_in", [T(d)]) => child(word(d.data[0]).into()),
                    _ => return Err(ShapeMismatch),
                }
            }
            (_, _, []) => T(ops::eval_with_budget(
                n,
                &args.iter().map(Value::tensor).collect::<Result<Vec<_>>>()?,
                self.budget,
            )?),
            _ => return Err(InvalidProgram),
        };
        Ok(vec![v])
    }
}
fn key_type() -> Type {
    Type::Array(Element::U32, vec![2])
}
