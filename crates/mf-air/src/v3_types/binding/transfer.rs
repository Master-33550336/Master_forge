//! Transport fresh checks through the same port substitution as their values.
//! The ordered checks determine fault order. Only actual dependencies
//! constrain admission, never the order of a topological traversal.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::v3_types) struct RangeCheck {
    // A private value still needs its range checked at every substitution.
    pub(super) target: Option<u64>,
    pub(super) range: Range,
    pub(super) fault: Fault,
}
impl RangeCheck {
    pub(in crate::v3_types) fn declared(k: u64, range: Range) -> Self {
        Self {
            target: Some(k),
            range,
            fault: Fault::ShapeMismatch,
        }
    }
    fn map(
        &self,
        slots: &BTreeMap<u64, u64>,
        replace: &impl Fn(u64) -> Result<Dim>,
    ) -> Result<Self> {
        let range = self.range.replace(replace)?;
        range.check()?;
        Ok(Self {
            target: self.target.and_then(|k| slots.get(&k).copied()),
            range,
            fault: self.fault,
        })
    }
}

// Map hidden vertices too. An omitted port may still lie on a path
// between two exported producers. The extra vertices are never lengths.
fn transfer_edges(edges: &[(u64, u64)], slots: &BTreeMap<u64, u64>, dst: &mut Vec<(u64, u64)>) {
    if slots.is_empty() || edges.is_empty() {
        return;
    }
    let mut next = LOCAL + 2 * dst.len() as u64;
    let mut hidden = BTreeMap::new();
    let mut map = |k: u64| {
        slots.get(&k).copied().unwrap_or_else(|| {
            *hidden.entry(k).or_insert_with(|| {
                let id = next;
                next += 1;
                id
            })
        })
    };
    for &(a, b) in edges {
        dst.push((map(a), map(b)));
    }
}

impl Checks {
    pub(in crate::v3_types) fn region_checks(&self) -> Vec<RangeCheck> {
        let mut rules = self.inherited.clone();
        for (k, producer) in &self.producers {
            if let Producer::Builtin { range, fault, .. } = producer {
                rules.push(RangeCheck {
                    target: Some(*k),
                    range: range.clone(),
                    fault: *fault,
                });
            }
        }
        for child in &self.children {
            for rule in &child.inherited {
                let mut rule = rule.clone();
                if !self.call {
                    rule.target = None;
                }
                rules.push(rule);
            }
        }
        rules
    }

    /// Apply an admitted child summary in addition to the boundary's own
    /// declarations. The parent call shares the child's local slots.
    pub(in crate::v3_types) fn child_sources(
        &mut self,
        i: usize,
        sources: &Producers,
    ) -> Result<()> {
        if !sources.has_ranges() {
            return Ok(());
        }
        let child = self.children.get_mut(i).ok_or(COUNT)?;
        let slots: BTreeMap<_, _> = child
            .local
            .iter()
            .map(|&k| (k, child.aliases.get(&k).copied().unwrap_or(k)))
            .collect();
        let mapped = sources
            .rules
            .iter()
            .map(|r| {
                r.map(&slots, &|k| {
                    if k >= LOCAL {
                        Ok(Dim::Length(2 * LOCAL + k))
                    } else {
                        child.substitute(slots.get(&k).copied().unwrap_or(k))
                    }
                })
            })
            .collect::<Result<Vec<_>>>()?;
        // A full summary already includes the child's receiving guards.
        child.inherited = mapped;
        if self.call {
            // The admitted ledger already includes the child declarations.
            self.precedes.clear();
            transfer_edges(&sources.edges, &slots, &mut self.precedes);
        }
        Ok(())
    }
}

impl Producers {
    pub(crate) fn has_ranges(&self) -> bool {
        !self.rules.is_empty()
    }

    pub(in crate::v3_types) fn record(
        &mut self,
        checks: &Checks,
        rules: Vec<RangeCheck>,
        edges: Vec<(u64, u64)>,
    ) -> Result<()> {
        let mut names = BTreeMap::new();
        for &(producer, slot) in &checks.fresh {
            names.entry(producer).or_insert(slot);
        }
        let mapped = rules
            .iter()
            .map(|rule| {
                rule.map(&names, &|k| {
                    // A private dependency has no outer value. Keep it symbolic,
                    // separate from the open slots at the next use.
                    if k < LOCAL {
                        return Ok(Dim::Length(k));
                    }
                    Ok(Dim::Length(names.get(&(k - LOCAL)).copied().unwrap_or(k)))
                })
            })
            .collect::<Result<Vec<_>>>()?;
        self.rules.extend(mapped);
        transfer_edges(&edges, &names, &mut self.edges);
        if !names.is_empty() {
            // Join consecutive rows without ordering simultaneous results.
            if !self.last_row.is_empty() {
                let join = LOCAL + 2 * self.edges.len() as u64;
                self.edges.extend(self.last_row.iter().map(|&k| (k, join)));
                self.edges.extend(names.values().map(|&k| (join, k)));
            }
            self.last_row = names.into_values().collect();
        }
        Ok(())
    }

    /// Numbering is local to the body. Read open values at the first bare
    /// parameter axis, then the first bare yield axis. Never use the
    /// signature's slot number as a body slot number.
    pub(crate) fn check_use(
        &self,
        out: &mut Checks,
        b: Option<&Boundary>,
        outputs: &[Type],
        parameter: impl Fn(usize, &[u64]) -> Option<Dim>,
    ) -> Result<()> {
        if !self.has_ranges() {
            return Ok(());
        }
        let exports: BTreeMap<_, _> = out
            .producers
            .iter()
            .filter_map(|(k, p)| match p {
                Producer::Body { row, binder } => Some(((*row, *binder), *k)),
                _ => None,
            })
            .collect();
        let slots: BTreeMap<_, _> = self
            .slots()
            .filter_map(|(k, site)| Some((k, *exports.get(&site)?)))
            .collect();
        let mut values = BTreeMap::new();
        if let Some(b) = b {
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
        }
        let fresh: BTreeSet<_> = self.slots().map(|(k, _)| k).collect();
        for rule in &self.rules {
            let mapped = rule.map(&slots, &|k| {
                if let Some(&slot) = slots.get(&k) {
                    return Ok(Dim::Length(LOCAL + slot));
                }
                if k >= LOCAL || fresh.contains(&k) {
                    return Ok(Dim::Length(2 * LOCAL + k));
                }
                values
                    .get(&k)
                    .cloned()
                    .flatten()
                    .ok_or_else(|| UNBOUND.at(k, &[]))
            })?;
            out.inherited.push(mapped);
        }
        transfer_edges(&self.edges, &slots, &mut out.precedes);
        Ok(())
    }
}
