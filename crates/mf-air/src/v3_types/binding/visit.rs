//! A visit starts with the caller's known lengths. Output expectations
//! stay outside the frame until their producer has passed its guard.
use super::*;

type Run<T> = std::result::Result<T, Stop>;

#[derive(Debug)]
pub struct VisitLengths {
    slots: BTreeMap<u64, Option<i64>>,
}
impl VisitLengths {
    fn resolve(&self, k: u64) -> Result<Dim> {
        match self.slots.get(&k) {
            Some(Some(n)) if *n >= 0 => Ok(Dim::Literal(*n)),
            Some(None) => Ok(Dim::Length(k)),
            _ => Err(SHAPE),
        }
    }
    fn ready(&self, k: u64) -> Result<Dim> {
        match self.resolve(k)? {
            Dim::Length(_) => Err(UNBOUND),
            d => Ok(d),
        }
    }
    /// None is a pending producer. A missing input is an error.
    pub fn extent(&self, d: &Dim) -> Run<Option<i64>> {
        match d.replace(&|k| self.ready(k), 1) {
            Err(e) if e == UNBOUND => Ok(None),
            other => Ok(Some(other?.extent(&[])?)),
        }
    }
    /// Read a guarded candidate by its local binder, including private ones.
    pub fn produced(&self, k: u64) -> Option<i64> {
        self.slots.get(&LOCAL.checked_add(k)?).copied().flatten()
    }
}
fn dense(lengths: &[i64]) -> Vec<Option<i64>> {
    lengths.iter().copied().map(Some).collect()
}

impl Checks {
    /// Specialise with values already available. A region can have only a
    /// prefix of published values, but a completed row must supply them all.
    pub fn run(&self, lengths: &[i64]) -> Run<()> {
        let mut values = BTreeMap::new();
        if !self.scope {
            for &(k, n) in &self.fresh {
                if let Some(&value) = lengths.get(index(n)?) {
                    values.entry(k).or_insert(value);
                }
            }
        }
        self.run_with_fresh(lengths, &values.into_iter().collect::<Vec<_>>())
    }
    pub fn run_entry(&self, lengths: &[i64]) -> Run<()> {
        self.entry_values(&dense(lengths)).map(drop)
    }
    pub fn run_with_fresh(&self, lengths: &[i64], produced: &[(u64, i64)]) -> Run<()> {
        self.return_values(&dense(lengths), produced).map(drop)
    }
    pub fn entry_values(&self, inputs: &[Option<i64>]) -> Run<VisitLengths> {
        if inputs.len() > LOCAL as usize {
            return Err(Stop::Limit);
        }
        let mut slots: BTreeMap<_, _> = inputs
            .iter()
            .enumerate()
            .filter_map(|(k, x)| x.map(|n| (k as u64, Some(n))))
            .collect();
        for &k in &self.local {
            slots.insert(LOCAL + k, None);
        }
        for &(k, n) in &self.fresh {
            // Scope inputs are prior publications. At a row, an input
            // at a receiving position is only a return expectation.
            let prior = if self.scope {
                slots.get(&n).copied().flatten()
            } else {
                None
            };
            slots.insert(n, prior);
            slots.insert(LOCAL + k, prior);
        }
        let visit = VisitLengths { slots };
        self.check_values(&visit)?;
        Ok(visit)
    }
    /// Bind a child return, or specialise an invocation with explicit
    /// candidates. The producer guard is identical on both paths.
    pub fn return_values(
        &self,
        inputs: &[Option<i64>],
        produced: &[(u64, i64)],
    ) -> Run<VisitLengths> {
        let mut values = BTreeMap::new();
        for &(k, n) in produced {
            if !self.local.contains(&k) || values.insert(k, n).is_some() {
                return Err(SHAPE.into());
            }
        }
        let child = if self.call {
            self.children.first().ok_or(COUNT)?
        } else {
            self
        };
        for (&alias, &source) in &child.aliases {
            if let Some(&n) = values.get(&alias) {
                values.entry(source).or_insert(n);
            }
        }
        for (&alias, &source) in &child.aliases {
            if let Some(&n) = values.get(&source) {
                values.entry(alias).or_insert(n);
            }
        }
        self.invoke(inputs, Some(&values), |k, _| Ok(values.get(&k).copied()))
    }
    /// Execute the computations in the checked operation. Body exports
    /// refer to an already guarded producer, never to a second computation.
    pub fn produce<E: From<Stop>>(
        &self,
        inputs: &[Option<i64>],
        body: &[VisitLengths],
        mut compute: impl FnMut(&str, &[u64]) -> std::result::Result<i64, E>,
    ) -> std::result::Result<VisitLengths, E> {
        self.invoke(inputs, None, |_, source| match source {
            Some(Producer::Builtin {
                computation,
                inputs,
                ..
            }) => compute(computation, inputs).map(Some),
            Some(Producer::Body { row, binder }) => Ok(usize::try_from(*row)
                .ok()
                .and_then(|i| body.get(i))
                .and_then(|v| v.produced(*binder))),
            None => Ok(None),
        })
    }
    fn invoke<E: From<Stop>>(
        &self,
        inputs: &[Option<i64>],
        explicit: Option<&BTreeMap<u64, i64>>,
        mut value: impl FnMut(u64, Option<&Producer>) -> std::result::Result<Option<i64>, E>,
    ) -> std::result::Result<VisitLengths, E> {
        let mut visit = self.entry_values(inputs)?;
        // Explicit candidates have not run the body. A completed body
        // visit already ran its guards and must not execute them again.
        if let Some(values) = explicit {
            let inherited = if self.call {
                &self
                    .children
                    .first()
                    .ok_or(COUNT)
                    .map_err(Stop::from)?
                    .inherited
            } else {
                &self.inherited
            };
            for check in inherited {
                let Some(k) = check.target else { continue };
                let &n = values.get(&k).ok_or(Stop::from(UNBOUND))?;
                if n < 0 {
                    return Err(Stop::Fault(check.fault).into());
                }
                let range = check
                    .range
                    .replace(&|v| {
                        if v >= LOCAL {
                            return values
                                .get(&(v - LOCAL))
                                .copied()
                                .map(Dim::Literal)
                                .ok_or(UNBOUND);
                        }
                        visit.ready(v)
                    })
                    .map_err(Stop::from)?;
                Constraint::Within(Dim::Literal(n), range).enforce(&[], check.fault)?;
            }
        }
        // A signature owns computations in guard order. A boundary
        // receives the child's guarded lengths by binder number.
        let sites = self.producers.iter().map(|(k, p)| (*k, Some(p)));
        let returned = self
            .local
            .iter()
            .filter(|_| self.producers.is_empty())
            .map(|&k| (k, None));
        for (k, source) in sites.chain(returned) {
            let Some(n) = value(k, source)? else {
                if self.scope {
                    continue;
                }
                return Err(Stop::from(UNBOUND).into());
            };
            if let Some(Producer::Builtin { range, fault, .. }) = source {
                if n < 0 {
                    return Err(Stop::Fault(*fault).into());
                }
                let range = range.replace(&|v| visit.ready(v)).map_err(Stop::from)?;
                Constraint::Within(Dim::Literal(n), range).enforce(&[], *fault)?;
            } else if n < 0 {
                return Err(Stop::from(SHAPE).into());
            }
            visit.slots.insert(LOCAL + k, Some(n));
        }
        for &(k, n) in &self.fresh {
            if let Some(v) = visit.produced(k) {
                if inputs
                    .get(n as usize)
                    .is_some_and(|x| x.is_some_and(|x| x != v))
                {
                    return Err(Stop::from(SHAPE).into());
                }
                visit.slots.insert(n, Some(v));
            }
        }
        self.check_values(&visit)?;
        Ok(visit)
    }
    fn check_values(&self, visit: &VisitLengths) -> Run<()> {
        for shape in &self.shapes {
            // A pending factor counts as one and cannot hide overflow
            // in the remaining factors of the same shape.
            let dims = shape
                .iter()
                .map(|d| d.replace(&|k| visit.resolve(k), 1))
                .collect::<Result<Vec<_>>>()?;
            Dim::check_product(&dims)?;
        }
        for (c, fault) in &self.guards {
            match c.replace(&|k| visit.ready(k), 1) {
                Err(e) if e == UNBOUND => (),
                other => other?.enforce(&[], *fault)?,
            }
        }
        if self.call {
            self.children.first().ok_or(COUNT)?.check_values(visit)?;
        }
        Ok(())
    }
}
