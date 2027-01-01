//! Source availability is checked in submitted order, including dead rows.
//! Each region owns its own ledger. Only a successful row publishes lengths.
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub struct RowSources<'a> {
    scope: &'a Scope,
    next: u64,
    constants: super::control::Constants,
    supplied: BTreeSet<u64>,
    pub(super) producers: Producers,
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
        self.next = self.next.checked_add(1).ok_or(LIMIT)?;
        self.constants.merge(checks.constants);
        self.producers.sites.extend(places);
        self.supplied.extend(new.into_keys());
        Ok(())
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
    sites: BTreeMap<(u64, u64, Vec<u64>), (u64, u64)>,
}
impl Producers {
    pub(super) fn producer(&self, row: u64, result: u64, path: &[u64]) -> Option<(u64, u64)> {
        self.sites
            .get(&(row, result, path.to_vec()))
            .map(|&(k, _)| (row, k))
    }
}
