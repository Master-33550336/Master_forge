//! Apply the type rule at a use, including checks outside the generic signature.
use super::*;
use region::Summary;
use std::borrow::Cow;
pub(super) struct Row<'a> {
    pub m: &'a [u8],
    pub sig: &'a Signature,
    pub settings: &'a [Option<Setting>],
    pub children: Vec<&'a Summary>,
    pub body: Option<&'a Summary>,
}

fn same(x: &Type, y: &Type) -> Result<bool> {
    match (x, y) {
        (Type::Tensor(a, xs), Type::Tensor(b, ys)) if a == b && xs.len() == ys.len() => {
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
        _ if x == y => Ok(false),
        (Type::State(_), _) | (_, Type::State(_)) => Err(state()),
        _ => Err(shape()),
    }
}

fn stack(inputs: &[Type], result: &Type) -> Result<bool> {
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
        if p != precision {
            return Err(shape());
        }
        compare_axes(other)?;
    }

    let (p, output) = tensor(result)?;
    if p != precision {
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
                    if result != part {
                        return Err(shape());
                    }
                }
            } else {
                if inputs.len() != parts.len() + 1 || outputs.len() != 1 {
                    return Err(count());
                }
                for (a, b) in parts.into_iter().zip(&inputs[1..]) {
                    open |= same(a, b)?
                }
                open |= same(&inputs[0], &outputs[0])?
            }
        }
        "index" => {
            let Type::Tensor(p, axes) = &inputs[0] else {
                return Err(shape());
            };
            let rest = axes.get(1..).ok_or_else(|| error("AxisMissing", "axis"))?;
            open |= same(&Type::Tensor(p.clone(), rest.to_vec()), &outputs[0])?;
        }
        "stack" => open = stack(inputs, &outputs[0])?,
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
        _ => Err(count()),
    }
}
impl Row<'_> {
    pub fn counts(&self, args: usize, results: usize) -> Result<()> {
        let sig = self.sig;
        child_count(sig, self.children.len())?;
        if !match sig.operands.last() {
            Some(OperandRule::Group(k)) => args
                .checked_sub(sig.operands.len() - 1)
                .is_some_and(|x| x as u64 >= *k),
            _ => args == sig.operands.len(),
        } {
            return Err(count());
        }
        if !match sig.results.last() {
            Some(ResultRule::Group(k)) => results
                .checked_sub(sig.results.len() - 1)
                .is_some_and(|x| x as u64 >= *k),
            Some(ResultRule::Repeat(_, e)) => table::arity(e, self.settings)? == results,
            _ => results == sig.results.len(),
        } {
            return Err(count());
        }
        let rule = field(self.m, 6);
        if tag(rule) == 3
            && let Some(e) = table::emit_count(arg(rule, 0))?
            && table::arity(&e, self.settings)? != results
        {
            return Err(count());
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

    fn promised(&self, types: &[Element]) -> bool {
        let Some(bits) = some(field(self.m, 14)) else {
            return false;
        };
        let mut index = 0;
        for (var, &elem) in self.sig.elements.iter().zip(types) {
            let Element::Concrete(d) = elem else {
                return items(bits).all(|b| b == [1]);
            };
            let Some(j) = var.domain.iter().position(|x| *x == d) else {
                return false;
            };
            index = index * var.domain.len() + j;
        }
        items(bits).nth(index) == Some(&[1][..])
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
        let operands = choices.fixed(args, |i| match self.sig.operands.get(i)? {
            OperandRule::One(port) => Some(&port.ty),
            OperandRule::Group(_) => None,
        });
        let outputs = choices.fixed(results, |i| match self.sig.results.as_slice() {
            [ResultRule::Repeat(port, _)] => Some(&port.ty),
            rules => match rules.get(i)? {
                ResultRule::One(port) => Some(&port.ty),
                _ => None,
            },
        });
        let mut checks = self.sig.resolve(
            &operands,
            &outputs,
            self.settings,
            &caller.scope,
            &caller.entry,
            self.body.map(|body| &body.producers),
        )?;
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
                checks = ctrl.check_regions(
                    &operands,
                    results,
                    &children,
                    literal,
                    &caller.scope,
                    true,
                )?;
                for (child, binding) in self.children.iter().zip(&checks.children) {
                    for (&k, domain) in &child.choices.domains {
                        choices.restrict(
                            *binding.elements.get(k as usize).ok_or_else(element)?,
                            domain,
                        );
                    }
                }
                stops.always |= checks.can_stop();
            } else {
                stops.always |= special(name, args, results, self.settings)?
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
            let types = variables(&body.boundary, args, results);
            if !self.promised(&types) {
                stops.inherit(&body.stops, &types);
                let b = &body.boundary;
                stops.always |= !b.entry.is_empty()
                    || !b.scope.constraints.is_empty()
                    || b.scope
                        .lengths
                        .iter()
                        .any(|l| !matches!(l, Length::Open(None)));
            }
        }
        Ok((checks, stops))
    }
}

fn variables(b: &Boundary, args: &[Type], results: &[Type]) -> Vec<Element> {
    let mut vars = vec![];
    for (formal, actual) in b
        .parameters
        .iter()
        .zip(args)
        .chain(b.yields.iter().zip(results))
    {
        for (f, a) in ports::precisions(formal).zip(ports::precisions(actual)) {
            if let Element::Variable(i) = f.element
                && i == vars.len() as u64
            {
                vars.push(a.element)
            }
        }
    }
    vars
}

// Each signature lists independent domains. Repeated occurrences already
// bind to one element in Match, so the intersection factors by variable.
// Keep only constrained slots, never enumerate the Cartesian product.
#[derive(Default, Clone)]
pub(super) struct Choices {
    domains: BTreeMap<u64, Vec<DType>>,
    empty: bool,
}
impl Choices {
    // A fixed signature port constrains an open slot to a singleton. Pass
    // the element to the matcher only at that port, leaving the region open.
    fn fixed<'a, 'b>(
        &mut self,
        actual: &'a [Type],
        formal: impl Fn(usize) -> Option<&'b Type>,
    ) -> Cow<'a, [Type]> {
        let mut bound = Cow::Borrowed(actual);
        for (i, ty) in actual.iter().enumerate() {
            let Type::Tensor(p, _) = ty else { continue };
            if !matches!(p.element, Element::Variable(_)) {
                continue;
            }
            let Some(Type::Tensor(f, _) | Type::Shaped(f)) = formal(i) else {
                continue;
            };
            if let Element::Concrete(t) = f.element {
                self.restrict(p.element, &[t]);
                if let Type::Tensor(q, _) = &mut bound.to_mut()[i] {
                    q.element = f.element;
                }
            }
        }
        bound
    }

    fn restrict(&mut self, actual: Element, domain: &[DType]) {
        match actual {
            Element::Concrete(t) => self.empty |= !domain.contains(&t),
            Element::Variable(k) => {
                let left = self.domains.entry(k).or_insert_with(|| domain.to_vec());
                left.retain(|d| domain.contains(d));
                self.empty |= left.is_empty();
            }
        }
    }
    pub fn check(&self) -> Result<()> {
        if self.empty { Err(element()) } else { Ok(()) }
    }
    fn any(&self, e: Element, mut f: impl FnMut(DType) -> bool) -> bool {
        match e {
            Element::Concrete(t) => f(t),
            Element::Variable(k) => self
                .domains
                .get(&k)
                .map_or(decode::DTYPES, Vec::as_slice)
                .iter()
                .copied()
                .any(f),
        }
    }
}

// A body may be strict for just some of the element choices. Keep that
// dependence through child calls, so a float use need not carry its token.
#[derive(Default, Clone)]
pub(super) struct Stops {
    always: bool,
    dependent: Vec<(&'static str, Element, Element)>,
}
impl Stops {
    pub fn any(&self) -> bool {
        self.always || !self.dependent.is_empty()
    }
    // Only a cast can depend on two different variables.
    pub fn restrict(&mut self, choices: &Choices) {
        self.dependent.retain(|&(op, x, y)| {
            choices.any(x, |a| {
                if x == y {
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
        for &(op, a, b) in &other.dependent {
            self.add(op, map(a), map(b))
        }
    }
    pub fn merge(&mut self, other: &Self) {
        self.inherit(other, &[])
    }
}
