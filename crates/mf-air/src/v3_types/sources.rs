//! Source availability is checked in submitted order, including dead rows.
//! Each region owns its own ledger. Only a successful row publishes lengths.
use super::binding::RangeCheck;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct RowSources<'a> {
    pub(super) boundary: Option<&'a Boundary>,
    pub(super) scope: &'a Scope,
    next: u64,
    constants: super::control::Constants,
    supplied: BTreeSet<u64>,
    pub(super) producers: Producers,
}
impl Boundary {
    /// Keep the actual body port mapping with its row ledger. A scope
    /// alone cannot map open numbers into a definition's signature.
    pub fn rows(&self) -> Result<RowSources<'_>> {
        let mut rows = self.scope.rows_with_entry(&self.entry)?;
        rows.boundary = Some(self);
        Ok(rows)
    }
}
impl Scope {
    pub fn rows(&self) -> Result<RowSources<'_>> {
        self.rows_with_entry(&[])
    }
    pub fn rows_with_entry(&self, entry: &[Constraint]) -> Result<RowSources<'_>> {
        self.validate(entry)?;
        let supplied = self
            .lengths
            .iter()
            .enumerate()
            .filter_map(|(i, l)| matches!(l, Length::Open(_)).then_some(i as u64))
            .collect();
        Ok(RowSources {
            boundary: None,
            scope: self,
            next: 0,
            constants: Default::default(),
            supplied,
            producers: Producers::default(),
        })
    }
}
impl RowSources<'_> {
    pub fn admit(
        &mut self,
        args: &[Type],
        results: &[Type],
        settings: &[Option<Setting>],
        checks: &Checks,
    ) -> Result<()> {
        let mut new = BTreeMap::new();
        let available = |d: &Dim| -> Result<()> {
            for k in d.variables()? {
                if !self.supplied.contains(&k) {
                    return Err(UNBOUND.at(k, &[]));
                }
            }
            Ok(())
        };
        for a in args {
            a.walk_axes(|_, x| available(x))?;
        }
        for s in settings.iter().flatten() {
            if let Setting::Length(d) = s {
                available(d)?;
            }
        }
        // A Result source, like an operand, must have a value before
        // this row can propose any fresh lengths.
        for d in &checks.required {
            available(d)?;
        }
        for &(producer, k) in &checks.fresh {
            if new.insert(k, producer).is_some() {
                return Err(MULTIPLE.at(k, &[]));
            }
        }
        let edges = self.range_order(checks, &new)?;
        let mut found = BTreeSet::new();
        let mut places = vec![];
        for (i, t) in results.iter().enumerate() {
            t.walk_axes(|path, d| {
                if let Dim::Length(k) = d
                    && let Some(&producer) = new.get(k)
                {
                    found.insert(*k);
                    if self.supplied.contains(k) {
                        let mut sites = Vec::new();
                        if let Some(((row, result, path), _)) =
                            self.producers.sites.iter().find(|(_, (_, slot))| slot == k)
                        {
                            sites.push(Source::Fresh(Fresh::Row {
                                row: *row,
                                result: *result,
                                path: path.clone(),
                            }));
                        }
                        sites.push(Source::Fresh(Fresh::Row {
                            row: self.next,
                            result: i as u64,
                            path: path.to_vec(),
                        }));
                        return Err(MULTIPLE.at(*k, &sites));
                    }
                    places.push(((self.next, i as u64, path.to_vec()), (producer, *k)));
                }
                for k in d.variables()? {
                    if !self.supplied.contains(&k) && !new.contains_key(&k) {
                        return Err(UNBOUND.at(k, &[]));
                    }
                }
                Ok(())
            })?;
        }
        if let Some(&k) = new.keys().find(|k| !found.contains(k)) {
            return Err(UNBOUND.at(k, &[]));
        }
        checks.check_index()?;
        let next = self.next.checked_add(1).ok_or(LIMIT)?;
        let mut rules = checks.region_checks()?;
        for (&slot, &producer) in &new {
            if let Length::Fresh(range) = &self.scope.lengths[index(slot)?] {
                rules.push(RangeCheck::declared(producer, range.clone()));
            }
        }
        self.producers.record(checks, rules, edges)?;
        self.next = next;
        self.constants.merge(checks.constants);
        self.producers.sites.extend(places);
        self.supplied.extend(new.into_keys());
        Ok(())
    }
    // Check the joint order before publishing anything. A call may return
    // its producers in any port order. A builtin cannot reorder its guards.
    fn range_order(&self, checks: &Checks, new: &BTreeMap<u64, u64>) -> Result<Vec<(u64, u64)>> {
        if new.is_empty() {
            return Ok(vec![]);
        }
        let mut pending = BTreeMap::<u64, usize>::new();
        let mut after = BTreeMap::<u64, Vec<u64>>::new();
        let mut edges = vec![];
        let mut require = |a, b| {
            edges.push((a, b));
            after.entry(a).or_default().push(b);
            *pending.entry(b).or_default() += 1;
        };
        for &(a, b) in &checks.precedes {
            require(a, b);
        }
        for (&k, &producer) in new {
            if !checks.local.contains(&producer) {
                return Err(UNBOUND.at(k, &[]));
            }
            let Some(Length::Fresh(range)) = self.scope.lengths.get(index(k)?) else {
                return Err(UNBOUND.at(k, &[]));
            };
            for end in range.ends() {
                for v in end.variables()? {
                    if !self.supplied.contains(&v) {
                        require(*new.get(&v).ok_or_else(|| UNBOUND.at(v, &[]))?, producer);
                    }
                }
            }
        }
        let mut ready: Vec<_> = after
            .keys()
            .copied()
            .filter(|k| !pending.contains_key(k))
            .collect();
        while let Some(k) = ready.pop() {
            for v in after.get(&k).into_iter().flatten() {
                let count = pending.get_mut(v).ok_or(UNBOUND)?;
                *count -= 1;
                if *count == 0 {
                    ready.push(*v);
                }
            }
        }
        if let Some((&k, _)) = new
            .iter()
            .find(|(_, p)| pending.get(*p).is_some_and(|n| *n != 0))
        {
            return Err(UNBOUND.at(k, &[]));
        }
        Ok(edges)
    }
    /// Run after state links and before checking key uses.
    pub fn check_constants(&self) -> Result<()> {
        self.constants.check()
    }
    /// Run after key uses and before checking token uses.
    pub fn check_token_constants(&self) -> Result<()> {
        self.constants.tokens()
    }
    pub fn finish(&self) -> Result<()> {
        for i in 0..self.scope.lengths.len() as u64 {
            if !self.supplied.contains(&i) {
                return Err(UNBOUND.at(i, &[]));
            }
        }
        Ok(())
    }
    pub(crate) fn into_producers(self) -> Producers {
        self.producers
    }
}

/// Only checked result sites survive a region walk. Keep them with the
/// boundary so uses of a definition can resolve a body row without replay.
#[derive(Default, Clone)]
pub(crate) struct Producers {
    pub(super) rules: Vec<RangeCheck>,
    sites: BTreeMap<(u64, u64, Vec<u64>), (u64, u64)>,
    pub(super) edges: Vec<(u64, u64)>,
    pub(super) last_row: Vec<u64>,
}
impl Producers {
    pub(super) fn slots(&self) -> impl Iterator<Item = (u64, (u64, u64))> + '_ {
        self.sites
            .iter()
            .map(|(&(row, _, _), &(binder, k))| (k, (row, binder)))
    }
    pub(super) fn producer(&self, row: u64, result: u64, path: &[u64]) -> Option<(u64, u64)> {
        self.sites
            .get(&(row, result, path.to_vec()))
            .map(|&(k, _)| (row, k))
    }
}
