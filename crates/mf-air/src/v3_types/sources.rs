//! Source availability is checked in submitted order, including dead rows.
//! Each region owns its own ledger. Only a successful row publishes lengths.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct RowSources<'a> {
    scope: &'a Scope,
    next: u64,
    supplied: BTreeSet<u64>,
    producers: BTreeMap<(u64, u64, Vec<u64>), u64>,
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
            scope: self,
            next: 0,
            supplied,
            producers: BTreeMap::new(),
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
        let mut new = BTreeSet::new();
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
        for &(_, k) in &checks.fresh {
            if self.supplied.contains(&k) || !new.insert(k) {
                return Err(MULTIPLE.at(k, &[]));
            }
            let Some(Length::Fresh(range)) = self.scope.lengths.get(index(k)?) else {
                return Err(UNBOUND.at(k, &[]));
            };
            available(&range.low)?;
            if let Some(h) = &range.high {
                available(h)?;
            }
        }
        let mut found = BTreeSet::new();
        let mut places = vec![];
        for (i, t) in results.iter().enumerate() {
            t.walk_axes(|path, d| {
                if let Dim::Length(k) = d
                    && new.contains(k)
                {
                    found.insert(*k);
                    places.push(((self.next, i as u64, path.to_vec()), *k));
                }
                for k in d.variables()? {
                    if !self.supplied.contains(&k) && !new.contains(&k) {
                        return Err(UNBOUND.at(k, &[]));
                    }
                }
                Ok(())
            })?;
        }
        if let Some(&k) = new.difference(&found).next() {
            return Err(UNBOUND.at(k, &[]));
        }
        self.next = self.next.checked_add(1).ok_or(LIMIT)?;
        self.producers.extend(places);
        self.supplied.extend(new);
        Ok(())
    }
    pub fn finish(&self) -> Result<()> {
        for i in 0..self.scope.lengths.len() as u64 {
            if !self.supplied.contains(&i) {
                return Err(UNBOUND.at(i, &[]));
            }
        }
        Ok(())
    }
    pub(super) fn producer(&self, row: u64, result: u64, path: &[u64]) -> Option<u64> {
        self.producers.get(&(row, result, path.to_vec())).copied()
    }
}
