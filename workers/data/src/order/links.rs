use super::{
    Boundary, Component, Error, OrderCursor, OrderProgram, OrderRecord, Result, Segment, require,
    tickets::Tickets,
};
use mf_types::ObjectId;
use std::collections::{BTreeMap, BTreeSet};

/// From the controller's verified decision history. The segment ID
/// binds the branch, decision, revision, predecessor cut and exact suffix.
#[derive(Clone, Copy)]
pub struct SegmentApproval {
    pub rule: ObjectId,
    pub segment: ObjectId,
}

fn approved(
    curriculum: &super::Curriculum,
    approvals: &[SegmentApproval],
    id: ObjectId,
) -> Result<()> {
    require(
        approvals
            .iter()
            .any(|a| a.segment == id && curriculum.rules.binary_search(&a.rule).is_ok()),
        "the approved segment and its permitted rule",
    )
}

/// Order fields resolved from the trajectory, its step plan and cut history.
/// These comparisons do not authorize a branch or a cut.
pub struct OrderLinks<'a> {
    pub order: ObjectId,
    pub initial: &'a [ObjectId],
    pub alternatives: &'a [ObjectId],
    pub approvals: &'a [SegmentApproval],
    pub seed: u64,
    pub step_order: ObjectId,
    pub predecessor: Boundary,
    pub current_cut: ObjectId,
}

mod comparison;
pub use comparison::{OrderLock, Playback};
mod replay;
pub use replay::{Draw, Replay};

/// Verified order metadata. Cut authority, manifest contents and delivery
/// receipts must still be checked separately by the trusted reader.
pub struct VerifiedOrder<'a> {
    pub(super) program: &'a OrderProgram,
    curriculum: &'a super::Curriculum,
    approvals: &'a [SegmentApproval],
    segments: Vec<&'a Segment>,
    pub(super) cursor: &'a OrderCursor,
    prefix: Prefix,
    current_cut: ObjectId,
}

impl VerifiedOrder<'_> {
    /// Counts in allocation order, including dropped and zero-weight components.
    pub fn counts(&self) -> impl Iterator<Item = u64> {
        self.prefix.assigned.iter().map(|&(_, count)| count)
    }

    pub fn mixture(&self, k: u64, limit: usize) -> Result<Vec<u8>> {
        require(k <= self.cursor.k, "coverage of the compared updates")?;
        super::codec::mixture(&self.segments, k, limit)
    }

    /// Common part of both locks. This alone establishes neither exact
    /// delivery nor a comparison of run budgets.
    pub fn same_mixture(&self, other: &Self, k: u64, limit: usize) -> Result<bool> {
        Ok(self.difference(other, k, limit)?.is_none())
    }
}

impl<'links> OrderLinks<'links> {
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
        self.verify(program, curriculum, chain, cursor, limit)
            .map(drop)
    }

    pub fn verify<'a>(
        &self,
        program: &'a OrderRecord,
        curriculum: &'a OrderRecord,
        chain: &'a [OrderRecord],
        cursor: &'a OrderRecord,
        limit: usize,
    ) -> Result<VerifiedOrder<'a>>
    where
        'links: 'a,
    {
        let (OrderRecord::Program(p), OrderRecord::Curriculum(c), OrderRecord::Cursor(at)) =
            (program, curriculum, cursor)
        else {
            return Err(Error::Invalid("record kinds"));
        };
        curriculum.check()?;
        cursor.check()?;
        require(
            program.id(limit)? == self.order && c.order == self.order,
            "trajectory order program",
        )?;
        require(self.step_order == self.order, "step plan order program")?;
        require(at.program == self.order, "cursor order program")?;
        require(c.segments == self.initial, "trajectory initial chain")?;
        require(
            at.chain.starts_with(self.initial) && chain.len() == at.chain.len(),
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
        let mut segments = Vec::new();
        segments
            .try_reserve_exact(chain.len())
            .map_err(|_| Error::Limit)?;
        let mut prefix = Prefix::default();
        for (n, entry) in chain.iter().enumerate() {
            let OrderRecord::Segment(s) = entry else {
                return Err(Error::Invalid("segment chain"));
            };
            require(entry.id(limit)? == at.chain[n], "segment ID")?;
            require(s.program == self.order, "segment order program")?;
            require(s.index == n as u64, "segment index")?;
            require(
                s.predecessor == n.checked_sub(1).map(|k| at.chain[k]),
                "segment predecessor",
            )?;
            if let Some(d) = s.decision {
                approved(c, self.approvals, at.chain[n])?;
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
            segments.push(s);
        }
        prefix.check_cursor(at)?;
        Ok(VerifiedOrder {
            program: p,
            curriculum: c,
            approvals: self.approvals,
            segments,
            cursor: at,
            prefix,
            current_cut: self.current_cut,
        })
    }
}

#[derive(Default)]
struct Prefix {
    numbers: BTreeMap<ObjectId, usize>,
    assigned: Vec<(Component, u64)>,
    positions: u64,
    local: Vec<u64>,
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
        self.local.clear();
        let local = &mut self.local;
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
            let (_, before) = Tickets::new(local, &stage.weights)?.at(count)?;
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
                let (pass, slot) = match std::num::NonZeroU64::new(component.units) {
                    Some(units) => (*count / units, *count % units),
                    None => (0, 0),
                };
                (n as u64, pass, slot)
            });
        require(
            c.counters.iter().copied().eq(expected),
            "cursor component numbers, passes and slots",
        )
    }
}

impl VerifiedOrder<'_> {
    /// Apply an already authorized decision at its verified cut. Rebuild
    /// the prefix when opening the resulting cursor, including new counters.
    pub fn activate(
        &self,
        entry: &OrderRecord,
        cut: ObjectId,
        limit: usize,
    ) -> Result<OrderRecord> {
        let OrderRecord::Segment(s) = entry else {
            return Err(Error::Invalid("a segment decision"));
        };
        let id = entry.id(limit)?;
        require(
            s.program == self.cursor.program
                && s.predecessor_cut == Some(cut)
                && s.boundary == self.cursor.k,
            "the decision's cut and effective boundary",
        )?;
        approved(self.curriculum, self.approvals, id)?;
        if self.cursor.chain.last() == Some(&id) {
            return Ok(OrderRecord::Cursor(self.cursor.clone()));
        }
        require(
            cut == self.current_cut,
            "the verified cut for a new segment",
        )?;
        require(
            s.index == self.segments.len() as u64
                && s.predecessor == self.cursor.chain.last().copied()
                && self
                    .segments
                    .last()
                    .is_some_and(|p| p.boundary < s.boundary),
            "the next segment link",
        )?;
        require(
            !self.segments.iter().any(|p| p.decision == s.decision),
            "a distinct decision per change",
        )?;
        let mut prefix = Prefix {
            positions: self.prefix.positions,
            assigned: self.prefix.assigned.clone(),
            numbers: self.prefix.numbers.clone(),
            local: vec![],
        };
        prefix.apply(self.program, s, s.boundary)?;
        let mut c = self.cursor.clone();
        c.boundary = Boundary::CommittedCut(cut);
        c.chain.push(id);
        for n in c.counters.len()..prefix.assigned.len() {
            c.counters.push((n as u64, 0, 0));
        }
        Ok(OrderRecord::Cursor(c))
    }
}
