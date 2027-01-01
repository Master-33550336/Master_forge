//! Apply the type rule at a use, including checks outside the generic signature.
use super::*;
use region::Summary;
mod choices;
pub(super) use choices::Choices;
pub(super) struct Row<'a> {
    pub m: &'a [u8],
    pub sig: &'a Signature,
    pub settings: &'a [Option<Setting>],
    pub children: Vec<&'a Summary>,
    pub body: Option<&'a Summary>,
}

fn precision_matches(a: &Precision, b: &Precision, choices: &mut Choices) -> bool {
    if a == b {
        return true;
    }
    if a.floor != b.floor
        || a.unit != b.unit
        || matches!(
            (a.element, b.element),
            (Element::Concrete(_), Element::Concrete(_))
        )
    {
        return false;
    }
    choices.equal(a.element, b.element);
    true
}

// State parts must agree exactly, including axis roles. Only an element
// slot can be specialised, and tuple nesting must still match.
fn exact(x: &Type, y: &Type, choices: &mut Choices) -> bool {
    let mut pairs = vec![(x, y)];
    while let Some((a, b)) = pairs.pop() {
        match (a, b) {
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                pairs.extend(xs.iter().zip(ys).rev())
            }
            (Type::Tensor(p, xs), Type::Tensor(q, ys))
                if xs == ys && precision_matches(p, q, choices) => {}
            _ if a == b => (),
            _ => return false,
        }
    }
    true
}

fn same(x: &Type, y: &Type, choices: &mut Choices) -> Result<bool> {
    match (x, y) {
        (Type::Tensor(a, xs), Type::Tensor(b, ys))
            if precision_matches(a, b, choices) && xs.len() == ys.len() =>
        {
            let mut stop = false;
            for (a, b) in xs.iter().zip(ys) {
                match a.dim.compare(&b.dim)? {
                    Comparison::True => (),
                    Comparison::False => return Err(shape()),
                    Comparison::Unknown => stop = true,
                }
            }
            Ok(stop)
        }
        (Type::State(a), Type::State(b)) if exact(a, b, choices) => Ok(false),
        _ if x == y => Ok(false),
        (Type::State(_), _) | (_, Type::State(_)) => Err(state()),
        _ => Err(shape()),
    }
}

fn stack(inputs: &[Type], result: &Type, choices: &mut Choices) -> Result<bool> {
    fn tensor(ty: &Type) -> Result<(&Precision, &[Axis])> {
        match ty {
            Type::Tensor(p, axes) => Ok((p, axes)),
            Type::State(_) => Err(state()),
            _ => Err(shape()),
        }
    }

    let (first, rest) = inputs.split_first().ok_or_else(count)?;
    let (precision, axes) = tensor(first)?;
    let mut seen = Occurrences::default();
    let mut checks = Checks::default();
    // Compare the whole operand before advancing. The result tail shares
    // the same occurrences, even when the first operand has open lengths.
    let mut compare_axes = |other: &[Axis]| -> Result<()> {
        if other.len() != axes.len() {
            return Err(shape());
        }
        for (i, (a, b)) in axes.iter().zip(other).enumerate() {
            seen.record(i as u64, &a.dim, &b.dim, &mut checks)?;
        }
        Ok(())
    };
    for input in rest {
        let (p, other) = tensor(input)?;
        if !precision_matches(p, precision, choices) {
            return Err(shape());
        }
        compare_axes(other)?;
    }

    let (p, output) = tensor(result)?;
    if !precision_matches(p, precision, choices) {
        return Err(shape());
    }
    let (count, tail) = output.split_first().ok_or_else(shape)?;
    let open = match count.dim.compare(&Dim::Literal(inputs.len() as i64))? {
        Comparison::True => false,
        Comparison::False => return Err(shape()),
        Comparison::Unknown => true,
    };
    compare_axes(tail)?;
    Ok(open || checks.can_stop())
}

pub(super) fn special(
    op: &str,
    inputs: &[Type],
    outputs: &[Type],
    settings: &[Option<Setting>],
    choices: &mut Choices,
) -> Result<bool> {
    let mut open = false;
    match op {
        "state_read" | "state_out" => {
            let Some(Type::State(t)) = inputs.first() else {
                return Err(state());
            };
            let parts = ports::parts(t).collect::<Vec<_>>();
            if op == "state_read" {
                if inputs.len() != 1 || outputs.len() != parts.len() {
                    return Err(count());
                }
                for (result, part) in outputs.iter().zip(parts) {
                    if matches!(result, Type::State(_)) {
                        return Err(state());
                    }
                    if !exact(result, part, choices) {
                        return Err(shape());
                    }
                }
            } else {
                if inputs.len() != parts.len() + 1 || outputs.len() != 1 {
                    return Err(count());
                }
                for (a, b) in parts.into_iter().zip(&inputs[1..]) {
                    open |= same(a, b, choices)?
                }
                open |= same(&inputs[0], &outputs[0], choices)?
            }
        }
        "index" => {
            let Type::Tensor(p, axes) = &inputs[0] else {
                return Err(shape());
            };
            let rest = axes.get(1..).ok_or_else(|| error("AxisMissing", "axis"))?;
            open |= same(
                &Type::Tensor(p.clone(), rest.to_vec()),
                &outputs[0],
                choices,
            )?;
        }
        "stack" => open = stack(inputs, &outputs[0], choices)?,
        "const" => {
            let bits = match &settings[0] {
                Some(Setting::Literal(b)) => Some(b.as_slice()),
                _ => None,
            };
            if !ports::literal(&outputs[0], bits) {
                return Err(error("SettingInvalid", "type"));
            }
        }
        _ => (),
    }
    Ok(open)
}

fn control(op: &str, settings: &[Option<Setting>]) -> Option<Control> {
    let value = |i: usize| match &settings[i] {
        Some(Setting::Number(d, b)) => settings::number(*d, b).map(|n| n as u64),
        _ => None,
    };
    Some(match op {
        "call" => Control::Call,
        "map" => Control::Map {
            sliced: value(0)?,
            axis: value(1)? as u8,
        },
        "scan" => Control::Scan {
            carries: value(0)?,
            sequences: value(1)?,
            axis: value(2)? as u8,
            reverse: value(3)? != 0,
        },
        "cond" => Control::Cond,
        "switch" => Control::Switch,
        "while" => Control::While {
            carries: value(0)?,
            maximum: value(1),
        },
        _ => return None,
    })
}

pub(super) fn child_count(sig: &Signature, n: usize) -> Result<()> {
    match sig.children {
        ChildRule::Exactly(k) if k == n as u64 => Ok(()),
        ChildRule::AtLeast(k) if k <= n as u64 => Ok(()),
        _ => Err(Cursor::default().failure("children", count())),
    }
}
impl Row<'_> {
    fn arity(&self, e: &Expr, expected: usize, site: RuleSite) -> Result<()> {
        match table::arity_at(e, self.settings, Some((site, expected))) {
            Ok(_) => Ok(()),
            Err(mut e) => {
                if e.name == "DefinitionInvalid" {
                    e.name = "PortMismatch";
                    e.reason = "count";
                }
                Err(e)
            }
        }
    }
    pub fn counts(&self, args: usize, results: usize) -> Result<()> {
        let sig = self.sig;
        child_count(sig, self.children.len())?;
        if !match sig.operands.last() {
            Some(OperandRule::Group(k)) => args
                .checked_sub(sig.operands.len() - 1)
                .is_some_and(|x| x as u64 >= *k),
            _ => args == sig.operands.len(),
        } {
            return Err(Cursor::default().failure("operands", count()));
        }
        if !match sig.results.last() {
            Some(ResultRule::Group(k)) => results
                .checked_sub(sig.results.len() - 1)
                .is_some_and(|x| x as u64 >= *k),
            Some(ResultRule::Repeat(_, e)) => {
                self.arity(e, results, RuleSite::Repeat)?;
                true
            }
            _ => results == sig.results.len(),
        } {
            return Err(Cursor::default().failure("results", count()));
        }
        let rule = field(self.m, 6);
        if tag(rule) == 3
            && let Some(e) = table::emit_count(arg(rule, 0))?
        {
            self.arity(&e, data_results(sig, results), RuleSite::EmitCount)?;
        }
        Ok(())
    }
    pub fn forced(&self) -> bool {
        match text(field(self.m, 2)) {
            "switch" | "while" => true,
            "cond" => self.children.iter().any(|s| s.strict),
            _ => false,
        }
    }

    // The promise concerns the body only. The caller's own open checks
    // still stop independently (§9.1). Keep each unpromised stopping case
    // conditional until later rows and callers have restricted the slots.
    fn body_stops(
        &self,
        body: &Summary,
        variables: &[Element],
        actual: &[Element],
        stops: &mut Stops,
    ) {
        let b = &body.boundary;
        let mut inner = Stops {
            always: !b.entry.is_empty()
                || !b.scope.constraints.is_empty()
                || b.scope
                    .lengths
                    .iter()
                    .any(|l| !matches!(l, Length::Open(None))),
            ..Stops::default()
        };
        inner.inherit(&body.stops, variables);
        let Some(bits) = some(field(self.m, 14)) else {
            stops.merge(&inner);
            return;
        };
        // The promise already lists the signature product, last slot
        // changing fastest. Never expand the surrounding region's product.
        for (mut index, bit) in items(bits).enumerate() {
            if bit == [1] {
                continue;
            }
            let mut case = vec![];
            let mut chosen = Choices::default();
            for (var, &e) in self.sig.elements.iter().zip(actual).rev() {
                let d = var.domain[index % var.domain.len()];
                index /= var.domain.len();
                chosen.restrict(e, &[d]);
                case.push((e, d));
            }
            if chosen.check().is_ok() {
                let mut candidate = inner.clone();
                candidate.restrict(&chosen);
                if candidate.any() {
                    stops.cases.insert(case);
                }
            }
        }
    }

    pub fn check(
        &self,
        args: &[Type],
        results: &[Type],
        caller: &Boundary,
        literal: Option<i128>,
        choices: &mut Choices,
    ) -> Result<(Checks, Stops)> {
        let name = text(field(self.m, 2));
        let rule = field(self.m, 6);
        let mut checks = self.sig.resolve::<true>(
            args,
            results,
            self.settings,
            &caller.scope,
            &caller.entry,
            self.body.map(|body| &body.producers),
        )?;
        choices.equalities(&checks);
        for (formal, &actual) in self.sig.elements.iter().zip(&checks.elements) {
            choices.restrict(actual, &formal.domain);
        }
        let mut stops = Stops {
            always: checks.can_stop(),
            ..Stops::default()
        };
        if tag(rule) == 0 {
            if let Some(ctrl) = control(name, self.settings) {
                let children = self
                    .children
                    .iter()
                    .map(|c| (&c.boundary, &c.producers))
                    .collect::<Vec<_>>();
                checks =
                    ctrl.check_regions(args, results, &children, literal, &caller.scope, true)?;
                choices.equalities(&checks);
                for (child, binding) in self.children.iter().zip(&checks.children) {
                    choices.equalities(binding);
                    choices.inherit(&child.choices, &binding.elements)?;
                }
                stops.always |= checks.can_stop();
            } else {
                stops.always |= special(name, args, results, self.settings, choices)?
            }
            match registry::stopping_rule(text(arg(rule, 0))).ok_or_else(unsupported)? {
                "0" => (),
                "1" => stops.always = true,
                "children" => {
                    for (child, binding) in self.children.iter().zip(&checks.children) {
                        stops.inherit(&child.stops, &binding.elements);
                    }
                }
                "cast" | "integers" => {
                    let from = ports::precisions(&args[0])
                        .next()
                        .ok_or_else(element)?
                        .element;
                    let to = ports::precisions(&results[0])
                        .next()
                        .ok_or_else(element)?
                        .element;
                    stops.add(
                        match name {
                            "cast" => "cast",
                            "sub" => "sub",
                            "mul" => "mul",
                            _ => "add",
                        },
                        from,
                        to,
                    )
                }
                _ => return Err(unsupported()),
            }
        } else {
            stops.always |= table::expand(self, args, results, &mut checks)?;
            let body = self.body.ok_or_else(unsupported)?;
            if tag(rule) == 2 {
                let aligned = elementwise(&[args, results].concat())?;
                stops.always |= aligned.can_stop();
                body.producers
                    .check_use(&mut checks, Some(&body.boundary), results, |_, _| {
                        aligned.bindings.first().cloned()
                    })?;
            } else if tag(rule) == 1 {
                body.producers.check_use(
                    &mut checks,
                    Some(&body.boundary),
                    results,
                    |i, path| args.get(i)?.axis(path).ok().cloned(),
                )?;
            }
            let types = variables(&body.boundary, rule, args, results)?;
            self.body_stops(body, &types, &checks.elements, &mut stops);
        }
        Ok((checks, stops))
    }
}

// §6.5. The body sees the arguments of emit, in order. Use the same
// mapping for domain coverage and for a particular call's stop conditions.
fn body_inputs(
    rule: &[u8],
    n: usize,
    operand: impl Fn(usize) -> Vec<Element>,
) -> Result<Vec<Vec<Element>>> {
    if tag(rule) != 3 {
        return Ok((0..n).map(operand).collect());
    }
    let emit = items(field(arg(rule, 0), 1))
        .last()
        .ok_or_else(|| error("DefinitionInvalid", "rule"))?;
    Ok(items(arg(emit, 1))
        .map(|a| {
            let source = arg(a, 0);
            if tag(a) == 1 {
                return vec![Element::Concrete(decode::dtype(source))];
            }
            let i = unsigned(source) as usize;
            if i < n {
                operand(i)
            } else {
                // An open instruction appends the two Key words as a u32 tensor.
                vec![Element::Concrete(DType::U32)]
            }
        })
        .collect())
}

fn variables(b: &Boundary, rule: &[u8], args: &[Type], results: &[Type]) -> Result<Vec<Element>> {
    let elements = |ty: &Type| ports::precisions(ty).map(|p| p.element).collect::<Vec<_>>();
    let inputs = body_inputs(rule, args.len(), |i| elements(&args[i]))?;
    let mut vars = vec![];
    for (formal, actual) in b
        .parameters
        .iter()
        .zip(inputs)
        .chain(b.yields.iter().zip(results.iter().map(elements)))
    {
        for (f, a) in ports::precisions(formal).zip(actual) {
            if let Element::Variable(i) = f.element
                && i == vars.len() as u64
            {
                vars.push(a)
            }
        }
    }
    Ok(vars)
}

// A body may be strict for just some of the element choices. Keep that
// dependence through child calls, so a float use need not carry its token.
#[derive(Default, Clone)]
pub(super) struct Stops {
    always: bool,
    dependent: Vec<(&'static str, Element, Element)>,
    cases: std::collections::HashSet<Vec<(Element, DType)>>,
}
impl Stops {
    pub fn any(&self) -> bool {
        self.always || !self.dependent.is_empty() || !self.cases.is_empty()
    }
    pub fn restrict(&mut self, choices: &Choices) {
        self.cases.retain(|case| {
            case.iter().enumerate().all(|(i, &(e, dtype))| {
                choices.any(e, |t| t == dtype)
                    && case[..i]
                        .iter()
                        .all(|&(other, t)| t == dtype || !choices.same(e, other))
            })
        });
        // Only a cast can depend on two different arithmetic operands.
        self.dependent.retain(|&(op, x, y)| {
            choices.any(x, |a| {
                if choices.same(x, y) {
                    arithmetic_fault(op, a, a).is_some()
                } else {
                    choices.any(y, |b| arithmetic_fault(op, a, b).is_some())
                }
            })
        });
    }
    fn add(&mut self, op: &'static str, x: Element, y: Element) {
        if let (Element::Concrete(a), Element::Concrete(b)) = (x, y) {
            self.always |= arithmetic_fault(op, a, b).is_some()
        } else if !(op == "cast" && (x == y || x == Element::Concrete(DType::Bool)))
            && !self.dependent.contains(&(op, x, y))
        {
            self.dependent.push((op, x, y))
        }
    }
    fn inherit(&mut self, other: &Self, variables: &[Element]) {
        let map = |e| match e {
            Element::Variable(k) => variables.get(k as usize).copied().unwrap_or(e),
            _ => e,
        };
        self.always |= other.always;
        for case in &other.cases {
            self.cases
                .insert(case.iter().map(|&(e, d)| (map(e), d)).collect());
        }
        for &(op, a, b) in &other.dependent {
            self.add(op, map(a), map(b))
        }
    }
    pub fn merge(&mut self, other: &Self) {
        self.inherit(other, &[])
    }
}

#[cfg(test)]
mod emit_tests;
