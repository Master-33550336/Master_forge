use super::{
    Boundary, Component, Error, OrderCursor, OrderProgram, OrderRecord, Result, Segment, require,
    tickets::Tickets,
};
use mf_types::ObjectId;
use std::collections::{BTreeMap, BTreeSet};

/// Order fields resolved from the trajectory, its step plan and cut history.
/// These comparisons do not authorize a branch or a cut.
pub struct OrderLinks<'a> {
    pub order: ObjectId,
    pub initial: &'a [ObjectId],
    pub alternatives: &'a [ObjectId],
    pub seed: u64,
    pub step_order: ObjectId,
    pub predecessor: Boundary,
    pub current_cut: ObjectId,
}

impl OrderLinks<'_> {
    /// Recompute all counters for a stored cursor, including components
    /// absent from the current segment. No prefetch state enters the prefix.
    pub fn check(
        &self,
        program: &OrderRecord,
        curriculum: &OrderRecord,
        chain: &[OrderRecord],
        cursor: &OrderRecord,
        limit: usize,
    ) -> Result<()> {
        let (OrderRecord::Program(p), OrderRecord::Curriculum(c), OrderRecord::Cursor(at)) =
            (program, curriculum, cursor)
        else {
            return Err(Error::Invalid("record kinds"));
        };
        curriculum.check()?;
        cursor.check()?;
        require(
            program.id(limit)? == self.order
                && c.order == self.order
                && self.step_order == self.order
                && at.program == self.order,
            "the common order program",
        )?;
        require(
            c.segments == self.initial
                && at.chain.starts_with(self.initial)
                && chain.len() == at.chain.len(),
            "the initial and current chains",
        )?;
        require(
            c.rules.iter().all(|r| self.alternatives.contains(r)),
            "the permitted rules",
        )?;
        require(
            at.seed == self.seed && at.k <= p.planned_updates,
            "trajectory seed and completed updates",
        )?;
        require(
            at.boundary == self.predecessor
                && at.boundary != Boundary::CommittedCut(self.current_cut),
            "the cut predecessor",
        )?;
        let mut decisions = BTreeSet::new();
        let mut prefix = Prefix::default();
        for (n, entry) in chain.iter().enumerate() {
            let OrderRecord::Segment(s) = entry else {
                return Err(Error::Invalid("segment chain"));
            };
            require(
                entry.id(limit)? == at.chain[n]
                    && s.program == self.order
                    && s.index == n as u64
                    && s.predecessor == n.checked_sub(1).map(|k| at.chain[k]),
                "segment ID, program, index and predecessor",
            )?;
            if let Some(d) = s.decision {
                require(decisions.insert(d), "a distinct decision per change")?;
            }
            let end = match chain.get(n + 1) {
                Some(OrderRecord::Segment(next)) if next.boundary > s.boundary => next.boundary,
                Some(_) => return Err(Error::Invalid("rising segment boundaries")),
                None => at.k,
            };
            require(
                s.boundary <= end && end <= at.k,
                "effective segment boundaries",
            )?;
            prefix.apply(p, s, end)?;
        }
        prefix.check_cursor(at)
    }
}

#[derive(Default)]
struct Prefix {
    numbers: BTreeMap<ObjectId, usize>,
    assigned: Vec<(Component, u64)>,
    positions: u64,
}

impl Prefix {
    fn apply(&mut self, p: &OrderProgram, s: &Segment, end: u64) -> Result<()> {
        require(
            s.counters.iter().copied().eq(self
                .assigned
                .iter()
                .enumerate()
                .map(|(i, (_, count))| (i as u64, *count))),
            "all counters at the branch boundary",
        )?;
        let mut local = Vec::with_capacity(s.components.len());
        for &component in &s.components {
            require(
                component.units <= p.bounds.max_units,
                "the component unit bound",
            )?;
            let n = *self.numbers.entry(component.identity).or_insert_with(|| {
                self.assigned.push((component, 0));
                self.assigned.len() - 1
            });
            require(
                self.assigned[n].0 == component,
                "the table and units of a returning component",
            )?;
            local.push(n as u64);
        }
        require(
            s.stages
                .last()
                .is_some_and(|stage| stage.end == p.planned_updates),
            "the planned stage end",
        )?;
        // Check the entire plan as admitted at this boundary, even if a
        // later segment replaces the suffix. Consume only its realized part.
        let mut planned = self.positions;
        for stage in &s.stages {
            require(
                stage.weights.iter().all(|&w| w <= p.bounds.max_weight),
                "the weight bound",
            )?;
            let positions = |until: u64| {
                (until - stage.start)
                    .checked_mul(stage.batch)
                    .ok_or(Error::Limit)
            };
            planned = planned
                .checked_add(positions(stage.end)?)
                .ok_or(Error::Limit)?;
            if stage.start >= end {
                continue;
            }
            let count = positions(stage.end.min(end))?;
            let (_, before) = Tickets::new(&local, &stage.weights)?.at(count)?;
            self.positions = self.positions.checked_add(count).ok_or(Error::Limit)?;
            for (&n, delta) in local.iter().zip(before) {
                let consumed = &mut self.assigned[n as usize].1;
                *consumed = consumed.checked_add(delta).ok_or(Error::Limit)?;
            }
        }
        Ok(())
    }

    fn check_cursor(&self, c: &OrderCursor) -> Result<()> {
        require(c.i == self.positions, "the global position")?;
        let expected = self
            .assigned
            .iter()
            .enumerate()
            .map(|(n, (component, count))| {
                let units = component.units;
                let (pass, slot) = if units == 0 {
                    (0, 0)
                } else {
                    (count / units, count % units)
                };
                (n as u64, pass, slot)
            });
        require(
            c.counters.iter().copied().eq(expected),
            "cursor component numbers, passes and slots",
        )
    }
}
