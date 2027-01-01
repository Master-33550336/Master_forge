//! Resolve positional sources before the first comparison. The definitions
//! and the caller use disjoint number spaces, even if both start at zero.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

// In the transient substitution only, place local variables beyond the
// schema's 65,536 caller slots. They are never serialized or looked up in
// caller lengths. A producer supplies them on return.
const LOCAL: u64 = 65536;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Checks {
    pub bindings: Vec<Dim>,
    pub guards: Vec<(Constraint, Fault)>,
    /// Entry guards run only on visits to this child.
    pub children: Vec<Checks>,
    /// (producer, receiving name), once per distinct name.
    pub fresh: Vec<(u64, u64)>,
    pub(super) export_error: Option<Refusal>,
    pub(super) invalid_index: bool,
    pub(super) call: bool,
    scope: bool,
    producers: Vec<(u64, Producer)>,
    pub(super) stops: bool,
    pub(super) constants: super::control::Constants,
    pub(super) required: Vec<Dim>,
    pub(super) source_error: Option<Refusal>,
    pub(super) local: BTreeSet<u64>,
    // Predecessor and successor in local producer numbers, not port order.
    pub(super) precedes: Vec<(u64, u64)>,
    // A product limit never creates a strict edge.
    shapes: Vec<Vec<Dim>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Producer {
    Builtin {
        computation: String,
        inputs: Vec<u64>,
        range: Range,
        fault: Fault,
    },
    Body {
        row: u64,
        binder: u64,
    },
}

mod visit;
pub use visit::VisitLengths;

impl Checks {
    pub(super) fn producer_ranges(&self) -> impl Iterator<Item = &Range> {
        self.producers.iter().filter_map(|(_, p)| match p {
            Producer::Builtin { range, .. } => Some(range),
            Producer::Body { .. } => None,
        })
    }
    pub fn can_stop(&self) -> bool {
        self.stops
            || !self.producers.is_empty()
            || !self.guards.is_empty()
            || self.children.iter().any(Self::can_stop)
    }
    pub(super) fn scope_limits(scope: &Scope) -> Result<Self> {
        let mut checks = Self {
            scope: true,
            ..Self::default()
        };
        for (i, length) in scope.lengths.iter().enumerate() {
            if matches!(length, Length::Fresh(_)) {
                let k = i as u64;
                checks.local.insert(k);
                checks.fresh.push((k, k));
            }
            if let Length::Open(Some(r)) | Length::Fresh(r) = length {
                r.keep_products(&mut checks)?;
            }
        }
        for c in &scope.constraints {
            c.keep_products(&mut checks)?;
        }
        Ok(checks)
    }
    pub(super) fn sources(&self) -> Result<()> {
        if let Some(e) = &self.source_error {
            return Err(e.clone());
        }
        Ok(())
    }
    fn receive(&mut self, owners: &mut BTreeMap<u64, u64>, k: u64, n: u64) -> Result<()> {
        match owners.get(&n) {
            Some(&other) if other != k => return Err(MULTIPLE.at(n, &[])),
            Some(_) => (),
            None => {
                owners.insert(n, k);
                self.fresh.push((k, n));
            }
        }
        Ok(())
    }
    pub(super) fn receiving_ranges(&mut self, caller: &Scope) -> Result<()> {
        for (k, n) in self.fresh.clone() {
            let Some(Length::Fresh(r)) = caller.lengths.get(index(n)?) else {
                return Err(UNBOUND);
            };
            self.range_guard(LOCAL + k, r)?;
        }
        Ok(())
    }
    fn range_guard(&mut self, k: u64, range: &Range) -> Result<()> {
        range.check()?;
        range.keep_products(self)?;
        self.guards.push((
            Constraint::Within(Dim::Length(k), range.clone()),
            Fault::ShapeMismatch,
        ));
        Ok(())
    }
    pub(super) fn shape(&mut self, dims: &[Dim]) -> Result<()> {
        Dim::check_product(dims)?;
        if dims.iter().any(|d| !matches!(d, Dim::Literal(_))) {
            self.shapes.push(dims.to_vec());
        }
        Ok(())
    }
    pub(super) fn predicate(&mut self, c: Constraint) -> Result<()> {
        c.keep_products(self)?;
        match c.compare()? {
            Comparison::True => (),
            Comparison::False => return Err(SHAPE),
            Comparison::Unknown => self.guards.push((c, Fault::ShapeMismatch)),
        }
        Ok(())
    }
    pub(super) fn ports(&mut self, ports: &[Type]) -> Result<()> {
        for t in ports {
            match t {
                Type::Tensor(..) => self.shape(&t.shape()?)?,
                Type::State(x) => self.ports(std::slice::from_ref(x.as_ref()))?,
                Type::Tuple(ts) => self.ports(ts)?,
                _ => (),
            }
        }
        Ok(())
    }
    pub(super) fn equal(&mut self, x: &Dim, y: &Dim) -> Result<()> {
        match x.compare(y)? {
            Comparison::True => Ok(()),
            Comparison::False => Err(SHAPE),
            Comparison::Unknown => {
                self.guards.push((
                    Constraint::Equal(x.clone(), y.clone()),
                    Fault::ShapeMismatch,
                ));
                Ok(())
            }
        }
    }
    pub(super) fn sign(&mut self, x: &Dim) -> Result<()> {
        if x.negative() {
            self.predicate(Constraint::Within(
                x.clone(),
                Range {
                    low: Dim::Literal(0),
                    high: None,
                },
            ))?;
        }
        Ok(())
    }
    fn substitute(&self, k: u64) -> Result<Dim> {
        self.bindings.get(index(k)?).cloned().ok_or(UNBOUND)
    }
}
impl Type {
    pub fn axis(&self, path: &[u64]) -> Result<&Dim> {
        let mut ty = self;
        for (i, &k) in path.iter().enumerate() {
            ty = match ty {
                Self::State(x) if k == 0 => x,
                Self::Tuple(xs) => xs.get(index(k)?).ok_or(UNBOUND)?,
                Self::Tensor(_, axes) if i + 1 == path.len() => {
                    return Ok(&axes.get(index(k)?).ok_or(UNBOUND)?.dim);
                }
                _ => return Err(UNBOUND),
            }
        }
        Err(UNBOUND)
    }
    pub(super) fn walk_axes(&self, mut f: impl FnMut(&[u64], &Dim) -> Result<()>) -> Result<()> {
        let mut todo = vec![(self, vec![])];
        while let Some((ty, mut path)) = todo.pop() {
            if path.len() >= crate::MAX_TYPE_DEPTH {
                return Err(LIMIT);
            }
            match ty {
                Self::State(t) => {
                    path.push(0);
                    todo.push((t, path))
                }
                Self::Tuple(ts) => {
                    for (i, t) in ts.iter().enumerate().rev() {
                        let mut p = path.clone();
                        p.push(i as u64);
                        todo.push((t, p));
                    }
                }
                Self::Tensor(_, axes) => {
                    for (i, x) in axes.iter().enumerate() {
                        path.push(i as u64);
                        f(&path, &x.dim)?;
                        path.pop();
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
    pub(super) fn shape(&self) -> Result<Vec<Dim>> {
        let Self::Tensor(_, axes) = self else {
            return Err(AXIS);
        };
        Ok(axes.iter().map(|a| a.dim.clone()).collect())
    }
    pub(super) fn key(&self) -> bool {
        match self {
            Self::Key(..) => true,
            Self::State(t) => t.key(),
            Self::Tuple(ts) => ts.iter().any(Self::key),
            _ => false,
        }
    }
}
/// Tracking a closed representative in addition to the source catches
/// [open, 2, 3] without comparing every pair of ports.
#[derive(Default)]
pub(crate) struct Occurrences(BTreeMap<u64, Dim>);
impl Occurrences {
    pub(crate) fn record(
        &mut self,
        k: u64,
        source: &Dim,
        actual: &Dim,
        out: &mut Checks,
    ) -> Result<()> {
        out.equal(source, actual)?;
        if actual.compare(&Dim::Literal(0))? != Comparison::Unknown {
            if let Some(prev) = self.0.get(&k) {
                out.equal(prev, actual)?;
            } else {
                self.0.insert(k, actual.clone());
            }
        }
        Ok(())
    }
}
#[derive(Default)]
struct Match<'a> {
    definition: Option<&'a Signature>,
    elements: BTreeMap<u64, &'a Precision>,
    units: BTreeMap<u64, &'a Option<String>>,
    seen: Occurrences,
}
impl<'a> Match<'a> {
    // A definition checks all elements, then all units, then all floors.
    // A child compares the whole precision in place, as part of the type.
    fn precisions(&mut self, pairs: &[(&Type, &'a Type)]) -> Result<()> {
        let Some(signature) = self.definition else {
            return Ok(());
        };
        let mut todo: Vec<_> = pairs.iter().rev().copied().collect();
        let mut unit_error = false;
        let mut floor_error = false;
        while let Some((formal, actual)) = todo.pop() {
            let (f, a) = match (formal, actual) {
                (Type::Shaped(f) | Type::Tensor(f, _), Type::Tensor(a, _)) => (f, a),
                (Type::State(f), Type::State(a)) => {
                    todo.push((f, a));
                    continue;
                }
                (Type::Tuple(fs), Type::Tuple(xs)) => {
                    todo.extend(fs.iter().zip(xs).rev());
                    continue;
                }
                _ => continue,
            };
            let expected = match f.element {
                Element::Concrete(_) => f,
                Element::Variable(k) => {
                    let v = signature.elements.get(index(k)?).ok_or(ELEMENT)?;
                    if let Element::Concrete(e) = a.element
                        && !v.domain.contains(&e)
                    {
                        return Err(ELEMENT);
                    }
                    match v.unit_class {
                        None => unit_error |= a.unit.is_some(),
                        Some(n) => unit_error |= *self.units.entry(n).or_insert(&a.unit) != &a.unit,
                    }
                    *self.elements.entry(k).or_insert(a)
                }
            };
            if expected.element != a.element {
                return Err(ELEMENT);
            }
            unit_error |= expected.unit != a.unit;
            floor_error |= expected.floor != a.floor;
        }
        if unit_error {
            return Err(UNIT);
        }
        if floor_error {
            return Err(Refusal::new("FloorMismatch", "floor"));
        }
        Ok(())
    }
    fn child_precision(&mut self, f: &Precision, a: &'a Precision) -> Result<()> {
        let expected = match f.element {
            Element::Concrete(_) => f,
            Element::Variable(k) => *self.elements.entry(k).or_insert(a),
        };
        if expected != a {
            return Err(SHAPE);
        }
        Ok(())
    }
    fn pair(&mut self, formal: &Type, actual: &'a Type, out: &mut Checks) -> Result<()> {
        match (formal, actual) {
            (Type::Shaped(_), Type::Tensor(_, _)) if self.definition.is_some() => {
                out.shape(&actual.shape()?)?;
            }
            (Type::Tensor(f, xs), Type::Tensor(a, ys)) => {
                if self.definition.is_none() {
                    self.child_precision(f, a)?;
                }
                if xs.len() != ys.len() {
                    return Err(SHAPE);
                }
                let mut dims = vec![];
                for (x, y) in xs.iter().zip(ys) {
                    if self.definition.is_some() && x.role != AxisRole::None && x.role != y.role {
                        return Err(SHAPE);
                    }
                    let expected = x.dim.replace(&|k| out.substitute(k), 1)?;
                    if let Dim::Length(k) = x.dim {
                        self.seen.record(k, &expected, &y.dim, out)?;
                    } else {
                        out.equal(&expected, &y.dim)?;
                    }
                    dims.push(expected);
                }
                out.shape(&dims)?;
                out.shape(&actual.shape()?)?;
            }
            (Type::State(x), Type::State(y)) => self.pair(x, y, out)?,
            (Type::State(_), _) | (_, Type::State(_)) => return Err(STATE),
            (Type::Tuple(xs), Type::Tuple(ys)) if xs.len() == ys.len() => {
                for (x, y) in xs.iter().zip(ys) {
                    self.pair(x, y, out)?;
                }
            }
            _ if formal == actual => (),
            _ => return Err(SHAPE),
        }
        Ok(())
    }
}
pub(super) fn same(x: &Type, y: &Type, out: &mut Checks) -> Result<()> {
    let mut compare = Match::default();
    x.walk_axes(|_, d| {
        for k in d.variables()? {
            if k >= 65536 {
                return Err(DANGLING);
            }
            while out.bindings.len() <= index(k)? {
                out.bindings.push(Dim::Length(out.bindings.len() as u64));
            }
        }
        Ok(())
    })?;
    compare.pair(x, y, out)
}
impl Boundary {
    /// A program has no caller. Only declared ranges and entry predicates
    /// are checked here. Assumptions are checked at child invocations.
    pub fn entry_checks(&self) -> Result<Checks> {
        self.check_root()?;
        let mut checks = Checks::scope_limits(&self.scope)?;
        for (i, length) in self.scope.lengths.iter().enumerate() {
            if let Length::Open(Some(range)) = length {
                checks.predicate(Constraint::Within(Dim::Length(i as u64), range.clone()))?;
            }
        }
        checks.ports(&self.parameters)?;
        for c in &self.entry {
            checks.predicate(c.clone())?;
        }
        Ok(checks)
    }
    pub fn check_root(&self) -> Result<()> {
        self.scope.validate(&self.entry)?;
        let mut supplied = BTreeSet::new();
        for ty in &self.parameters {
            ty.walk_axes(|_, x| {
                for k in x.variables()? {
                    if matches!(
                        self.scope.lengths.get(index(k)?).ok_or(DANGLING)?,
                        Length::Fresh(_)
                    ) {
                        return Err(UNBOUND.at(k, &[]));
                    }
                }
                if let Dim::Length(k) = x {
                    supplied.insert(*k);
                }
                Ok(())
            })?;
        }
        for (i, l) in self.scope.lengths.iter().enumerate() {
            if !matches!(l, Length::Fresh(_)) && !supplied.contains(&(i as u64)) {
                return Err(UNBOUND.at(i as u64, &[]));
            }
        }
        Ok(())
    }
    pub fn bind(&self, args: &[Type], results: &[Type]) -> Result<Checks> {
        let out = self.bind_ports(args, results, None)?;
        out.sources()?;
        Ok(out)
    }
    pub(super) fn bind_ports(
        &self,
        args: &[Type],
        results: &[Type],
        caller: Option<&Scope>,
    ) -> Result<Checks> {
        if self.parameters.len() != args.len() || self.yields.len() != results.len() {
            return Err(COUNT);
        }
        self.scope.validate(&self.entry)?;
        let pairs = self
            .parameters
            .iter()
            .zip(args)
            .chain(self.yields.iter().zip(results));
        let mut bound = vec![None; self.scope.lengths.len()];
        let mut owners = BTreeMap::new();
        let mut first_sites = BTreeMap::<u64, Source>::new();
        let mut inputs = BTreeSet::new();
        let mut out = Checks::default();
        for (i, (formal, actual)) in pairs.clone().enumerate() {
            actual.walk_axes(|_, d| {
                let variables = d.variables()?;
                if variables.iter().any(|&n| n >= LOCAL) {
                    return Err(DANGLING);
                }
                if i < args.len() {
                    inputs.extend(variables);
                }
                Ok(())
            })?;
            formal.walk_axes(|path, x| {
                for k in x.variables()? {
                    let slot = bound.get_mut(index(k)?).ok_or(DANGLING)?;
                    let fresh = matches!(self.scope.lengths[index(k)?], Length::Fresh(_));
                    if fresh {
                        if i < args.len() {
                            out.source_error.get_or_insert(UNBOUND.at(k, &[]));
                        }
                        if i >= args.len() && out.export_error.is_none() {
                            let site = Source::Result {
                                port: (i - args.len()) as u64,
                                path: path.to_vec(),
                            };
                            out.export_error = Some(MULTIPLE.at(k, &[site]));
                        }
                    }
                    if !matches!(x, Dim::Length(_)) || (!fresh && slot.is_some()) {
                        continue;
                    }
                    // Constructor and rank failures belong to the ordered
                    // port pass below, before missing sources.
                    let Ok(d) = actual.axis(path) else { continue };
                    if fresh {
                        let Dim::Length(n) = d else { continue };
                        if inputs.contains(n)
                            || caller.is_some_and(|scope| {
                                !matches!(scope.lengths.get(*n as usize), Some(Length::Fresh(_)))
                            })
                        {
                            continue;
                        }
                        if i < args.len() {
                            continue;
                        }
                        let site = Source::Result {
                            port: (i - args.len()) as u64,
                            path: path.to_vec(),
                        };
                        if let Err(e) = out.receive(&mut owners, k, *n) {
                            out.source_error
                                .get_or_insert_with(|| e.at(*n, &[first_sites[n].clone(), site]));
                        } else {
                            first_sites.entry(*n).or_insert(site);
                        }
                    } else {
                        if i >= args.len() {
                            out.required.push(d.clone());
                        }
                        *slot = Some(d.clone());
                    }
                }
                Ok(())
            })?;
        }
        for (i, d) in bound.into_iter().enumerate() {
            let k = i as u64;
            let value = match (&self.scope.lengths[i], d) {
                (Length::Fresh(_), _) => Dim::Length(LOCAL + k),
                (_, Some(x)) => x,
                (_, None) => {
                    out.source_error.get_or_insert(UNBOUND.at(k, &[]));
                    Dim::Length(LOCAL + k)
                }
            };
            out.bindings.push(value);
        }
        let mut matcher = Match::default();
        for (x, y) in pairs {
            matcher.pair(x, y, &mut out)?;
        }
        for (i, l) in self.scope.lengths.iter().enumerate() {
            match l {
                Length::Open(Some(r)) => {
                    let range = r.replace(&|k| out.substitute(k))?;
                    out.predicate(Constraint::Within(out.bindings[i].clone(), range))?;
                }
                Length::Fresh(r) => {
                    let range = r.replace(&|k| out.substitute(k))?;
                    // Even a private or unused producer must run on this visit.
                    out.local.insert(i as u64);
                    out.range_guard(LOCAL + i as u64, &range)?;
                }
                _ => (),
            }
        }
        for c in self.entry.iter().chain(&self.scope.constraints) {
            out.predicate(c.replace(&|k| out.substitute(k), 1)?)?;
        }
        if let Some(caller) = caller {
            out.receiving_ranges(caller)?;
        }

        Ok(out)
    }
}
impl ResultRule {
    /// A repeat always has a first port, even with a dynamic count.
    fn first(&self) -> Option<&Port> {
        match self {
            Self::One(p) | Self::Repeat(p, _) => Some(p),
            Self::Group(_) => None,
        }
    }
}
impl Signature {
    pub fn resolve_settings(
        &self,
        defaults: &[Presence],
        given: &[Option<Setting>],
    ) -> Result<Vec<Option<Setting>>> {
        if defaults.len() != self.settings.len() || given.len() != defaults.len() {
            return Err(COUNT);
        }
        defaults
            .iter()
            .zip(given)
            .map(|(default, x)| match (default, x) {
                (_, Some(v)) | (Presence::Default(v), None) => Ok(Some(v.clone())),
                (Presence::Optional, None) => Ok(None),
                _ => Err(SETTING),
            })
            .collect()
    }
    fn pairs<'a>(
        &'a self,
        args: &'a [Type],
        results: &'a [Type],
    ) -> Result<Vec<(&'a Type, &'a Type)>> {
        let mut pairs = vec![];
        for (i, r) in self.operands.iter().enumerate() {
            match r {
                OperandRule::One(p) => pairs.push((&p.ty, args.get(i).ok_or(COUNT)?)),
                OperandRule::Group(n)
                    if i + 1 == self.operands.len() && args.len() - i >= index(*n)? => {}
                _ => return Err(COUNT),
            }
        }
        if !matches!(self.operands.last(), Some(OperandRule::Group(_)))
            && args.len() != self.operands.len()
        {
            return Err(COUNT);
        }
        for (i, r) in self.results.iter().enumerate() {
            match r {
                ResultRule::One(p) => pairs.push((&p.ty, results.get(i).ok_or(COUNT)?)),
                ResultRule::Group(n)
                    if i + 1 == self.results.len() && results.len() - i >= index(*n)? => {}
                ResultRule::Repeat(p, count) if self.results.len() == 1 && !results.is_empty() => {
                    // Other count expressions have already run in the table evaluator.
                    if results.len() > 65536
                        || matches!(count,Expr::Int(n) if *n != results.len() as i64)
                    {
                        return Err(COUNT);
                    }
                    pairs.extend(results.iter().map(|a| (&p.ty, a)))
                }
                _ => return Err(COUNT),
            }
        }
        if !matches!(
            self.results.last(),
            Some(ResultRule::Group(_) | ResultRule::Repeat(..))
        ) && results.len() != self.results.len()
        {
            return Err(COUNT);
        }
        Ok(pairs)
    }
    /// Settings have had defaults applied. The caller exposes only lengths
    /// already in scope and those made at this row.
    pub fn bind(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        caller: &Scope,
    ) -> Result<Checks> {
        self.bind_with_entry(args, results, settings, caller, &[])
    }
    pub fn bind_with_entry(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        caller: &Scope,
        entry: &[Constraint],
    ) -> Result<Checks> {
        self.resolve(args, results, settings, caller, entry, None)
    }
    pub fn bind_body(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        caller: &Scope,
        body: &RowSources,
    ) -> Result<Checks> {
        self.bind_body_with_entry(args, results, settings, caller, &[], body)
    }
    pub fn bind_body_with_entry(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        caller: &Scope,
        entry: &[Constraint],
        body: &RowSources,
    ) -> Result<Checks> {
        body.finish()?;
        let mut out = self.resolve(
            args,
            results,
            settings,
            caller,
            entry,
            Some(&body.producers),
        )?;
        body.producers
            .check_ranges(body.scope, &|k| out.substitute(k))?;
        // Explicit returns can bypass the body visit. Check the declared
        // ranges for every alias that is available at this boundary.
        let exports: BTreeMap<_, _> = out
            .producers
            .iter()
            .filter_map(|(k, p)| match p {
                Producer::Body { row, binder } => Some(((*row, *binder), *k)),
                _ => None,
            })
            .collect();
        let slots: BTreeMap<_, _> = body
            .producers
            .slots()
            .filter_map(|(k, site)| Some((k, *exports.get(&site)?)))
            .collect();
        for (&slot, &k) in &slots {
            let Length::Fresh(range) = &body.scope.lengths[index(slot)?] else {
                return Err(UNBOUND);
            };
            let bound = range.replace(&|n| match body.scope.lengths.get(index(n)?) {
                Some(Length::Fresh(_)) => {
                    slots.get(&n).map(|v| Dim::Length(LOCAL + v)).ok_or(UNBOUND)
                }
                _ => out.substitute(n),
            });
            match bound {
                // A private dependency is checked inside the body.
                Err(e) if e == UNBOUND => (),
                other => out.range_guard(LOCAL + k, &other?)?,
            }
        }
        Ok(out)
    }
    pub(crate) fn resolve(
        &self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        caller: &Scope,
        entry: &[Constraint],
        body: Option<&Producers>,
    ) -> Result<Checks> {
        let mut out = Checks::default();
        let mut produced = BTreeMap::new();
        let mut declared = Scope {
            lengths: vec![Length::Open(None); self.lengths.len()],
            constraints: self.constraints.clone(),
        };
        for (i, sites) in self.lengths.iter().enumerate() {
            let k = i as u64;
            let [site] = sites.as_slice() else {
                return Err(if sites.is_empty() { UNBOUND } else { MULTIPLE }.at(k, sites));
            };
            let err = || UNBOUND.at(k, sites);
            let value = match site {
                Source::Operand { port, path } | Source::Result { port, path } => {
                    let n = index(*port)?;
                    let (formal, actual) = if matches!(site, Source::Operand { .. }) {
                        let Some(OperandRule::One(p)) = self.operands.get(n) else {
                            return Err(err());
                        };
                        (&p.ty, args.get(n))
                    } else {
                        let Some(p) = self.results.get(n).and_then(ResultRule::first) else {
                            return Err(err());
                        };
                        (&p.ty, results.get(n))
                    };
                    if formal.axis(path) != Ok(&Dim::Length(k)) {
                        return Err(err());
                    }
                    actual
                        .ok_or_else(err)?
                        .axis(path)
                        .map_err(|_| err())?
                        .clone()
                }
                Source::Setting(slot) => {
                    let n = index(*slot)?;
                    if self.settings.get(n) != Some(&SettingType::Length(k)) {
                        return Err(err());
                    }
                    let Some(Some(Setting::Length(d))) = settings.get(n) else {
                        return Err(err());
                    };
                    d.clone()
                }
                Source::Fresh(producer) => {
                    if let Fresh::Row { row, result, path } = producer {
                        let n = body
                            .and_then(|b| b.producer(*row, *result, path))
                            .ok_or_else(err)?;
                        if let Some(first) = produced.insert(n, &sites[0]) {
                            return Err(MULTIPLE.at(k, &[first.clone(), sites[0].clone()]));
                        }
                        out.producers.push((
                            k,
                            Producer::Body {
                                row: n.0,
                                binder: n.1,
                            },
                        ));
                    }
                    if let Fresh::Builtin {
                        computation,
                        inputs,
                        range,
                        ..
                    } = producer
                    {
                        if computation.is_empty() || inputs.iter().any(|n| *n >= args.len() as u64)
                        {
                            return Err(err());
                        }
                        declared.lengths[i] = Length::Fresh(range.clone());
                    }
                    out.local.insert(k);
                    Dim::Length(LOCAL + k)
                }
            };
            if matches!(site, Source::Result { .. }) {
                out.required.push(value.clone());
            }
            for n in value.variables()? {
                if !out.local.contains(&k) && n >= caller.lengths.len() as u64 {
                    return Err(err());
                }
            }
            out.bindings.push(value);
        }
        declared.validate_scope(&[])?;
        for arg in &self.operands {
            if let OperandRule::One(p) = arg {
                p.ty.walk_axes(|_, d| {
                    for k in d.variables()? {
                        if out.local.contains(&k) {
                            return Err(UNBOUND.at(k, &self.lengths[index(k)?]));
                        }
                    }
                    Ok(())
                })?;
            }
        }
        if self.settings.len() != settings.len() {
            return Err(COUNT);
        }
        let pairs = self.pairs(args, results)?;
        // Walk each result once, even with many independent producers.
        // A bare fresh name receives the value. Other axes are checks.
        if !out.local.is_empty() {
            let mut owners = BTreeMap::new();
            for (j, actual) in results.iter().enumerate() {
                let rule = match self.results.as_slice() {
                    [repeat @ ResultRule::Repeat(..)] => Some(repeat),
                    rules => rules.get(j),
                };
                if let Some(p) = rule.and_then(ResultRule::first) {
                    p.ty.walk_axes(|path, x| {
                        if let Dim::Length(k) = x
                            && out.local.contains(k)
                            && let Ok(Dim::Length(n)) = actual.axis(path)
                            && matches!(caller.lengths.get(index(*n)?), Some(Length::Fresh(_)))
                            && let Err(e) = out.receive(&mut owners, *k, *n)
                        {
                            let first = &self.lengths[index(owners[n])?][0];
                            let second = &self.lengths[index(*k)?][0];
                            return Err(e.at(*n, &[first.clone(), second.clone()]));
                        }
                        Ok(())
                    })?;
                }
            }
        }
        let mut matcher = Match {
            definition: Some(self),
            ..Default::default()
        };
        matcher.precisions(&pairs)?;
        out.ports(args)?;
        out.ports(results)?;
        for (x, y) in pairs {
            x.walk_axes(|_, d| declared.check_shape(std::slice::from_ref(d)))?;
            y.walk_axes(|_, d| caller.check_axes(std::slice::from_ref(d), entry))?;
            matcher.pair(x, y, &mut out)?;
        }
        for (ty, v) in self.settings.iter().zip(settings) {
            if let (SettingType::Length(k), Some(Setting::Length(x))) = (ty, v) {
                caller.check_axes(std::slice::from_ref(x), entry)?;
                out.shape(std::slice::from_ref(x))?;
                out.sign(x)?;
                matcher.seen.record(*k, &out.substitute(*k)?, x, &mut out)?;
            }
        }
        for ty in results {
            ty.walk_axes(|_, x| out.sign(x))?;
        }
        for c in &self.constraints {
            out.predicate(c.replace(&|k| out.substitute(k), 1)?)?;
        }
        if let Some(body) = body {
            out.producers.sort_by_key(|(_, p)| match p {
                Producer::Body { row, binder } => body.order[&(*row, *binder)],
                Producer::Builtin { .. } => unreachable!("builtins follow below"),
            });
        }
        let mut guards = BTreeMap::new();
        for (i, sites) in self.lengths.iter().enumerate() {
            let k = i as u64;
            if let Source::Fresh(Fresh::Builtin {
                computation,
                inputs,
                range,
                fault,
                guard: Guard::WithinRange,
                site,
            }) = &sites[0]
            {
                let range = range.replace(&|v| out.substitute(v))?;
                for end in range.ends() {
                    for n in end.variables()? {
                        if n < LOCAL {
                            out.required.push(Dim::Length(n));
                        } else if !matches!(
                            self.lengths.get(index(n - LOCAL)?).and_then(|sources|sources.first()),
                            Some(Source::Fresh(Fresh::Builtin { site: earlier, .. })) if earlier < site
                        ) {
                            return Err(UNBOUND.at(k, sites));
                        }
                    }
                }
                range.check()?;
                range.keep_products(&mut out)?;
                let producer = Producer::Builtin {
                    computation: computation.clone(),
                    inputs: inputs.clone(),
                    range,
                    fault: *fault,
                };
                if guards.insert(*site, (k, producer)).is_some() {
                    return Err(UNBOUND.at(k, sites));
                }
            }
        }
        for (i, (site, (k, producer))) in guards.into_iter().enumerate() {
            if site != i as u64 {
                return Err(UNBOUND.at(k, &self.lengths[index(k)?]));
            }
            out.producers.push((k, producer));
        }
        out.precedes
            .extend(out.producers.windows(2).map(|p| (p[0].0, p[1].0)));
        out.receiving_ranges(caller)?;
        Ok(out)
    }
}

// Check even unused producers when the use makes a limit known. A body
// fresh name stays symbolic here. Only the guarded row can supply it.
impl Producers {
    pub(crate) fn has_ranges(&self) -> bool {
        !self.order.is_empty() || !self.ranges.is_empty()
    }
    fn check_ranges(&self, scope: &Scope, open: &impl Fn(u64) -> Result<Dim>) -> Result<()> {
        let ranges = scope.lengths.iter().filter_map(|l| match l {
            Length::Fresh(r) => Some(r),
            _ => None,
        });
        for range in ranges.chain(&self.ranges) {
            range
                .replace(&|k| {
                    if k >= LOCAL || matches!(scope.lengths.get(index(k)?), Some(Length::Fresh(_)))
                    {
                        Ok(Dim::Length(LOCAL + k))
                    } else {
                        open(k)
                    }
                })?
                .check()?;
        }
        Ok(())
    }

    /// Body numbering is independent of the definition. Use the first
    /// bare occurrence in the actual parameters, then in declared yields.
    pub(crate) fn check_use(
        &self,
        b: &Boundary,
        outputs: &[Type],
        parameter: impl Fn(usize, &[u64]) -> Option<Dim>,
    ) -> Result<()> {
        if !self.has_ranges() {
            return Ok(());
        }
        let mut values = BTreeMap::new();
        for (i, t) in b.parameters.iter().chain(&b.yields).enumerate() {
            t.walk_axes(|path, d| {
                if let Dim::Length(k) = d {
                    values.entry(*k).or_insert_with(|| {
                        if i < b.parameters.len() {
                            parameter(i, path)
                        } else {
                            outputs
                                .get(i - b.parameters.len())?
                                .axis(path)
                                .ok()
                                .cloned()
                        }
                    });
                }
                Ok(())
            })?;
        }
        self.check_ranges(&b.scope, &|k| {
            let d = values.get(&k).ok_or_else(|| UNBOUND.at(k, &[]))?;
            Ok(d.clone().unwrap_or(Dim::Length(LOCAL + k)))
        })
    }
}
