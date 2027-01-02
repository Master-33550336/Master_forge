use super::{Boundary, Error, ObjectId, OrderRecord, Result, VerifiedOrder, require};
use crate::order::OrderCursor;

/// Reader evidence over a committed prefix. A changed world ends exact
/// coverage at the verified cut even when the new mapping is compatible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Live,
    Snapshot { verified_through: u64 },
    ContinuedResharded { at: u64 },
}

impl Playback {
    fn covers(self, k: u64) -> bool {
        match self {
            Self::Live => false,
            Self::Snapshot { verified_through } => k <= verified_through,
            Self::ContinuedResharded { at } => k <= at,
        }
    }
}

#[derive(Clone, Copy)]
pub enum OrderLock {
    Distributional,
    Exact(Playback, Playback),
}

impl VerifiedOrder<'_> {
    pub(super) fn difference(
        &self,
        other: &Self,
        k: u64,
        limit: usize,
    ) -> Result<Option<&'static str>> {
        let left = self.mixture(k, limit)?;
        let right = other.mixture(k, limit)?;
        Ok(
            if self.curriculum != other.curriculum
                || self.program.manifests != other.program.manifests
            {
                Some("the curriculum and manifests")
            } else if left != right {
                Some("the realized mixture")
            } else {
                None
            },
        )
    }

    fn realized_chain(&self, k: u64) -> &[ObjectId] {
        &self.cursor.chain[..self.segments.partition_point(|s| s.boundary < k)]
    }

    /// Use each arm's trusted delivery evidence for Exact. Budget matching
    /// and authorization of the runs are separate checks.
    pub fn check_lock(&self, other: &Self, k: u64, lock: OrderLock, limit: usize) -> Result<()> {
        if let Some(field) = self.difference(other, k, limit)? {
            return Err(Error::Invalid(field));
        }
        if let OrderLock::Exact(left, right) = lock {
            require(
                left.covers(k) && right.covers(k),
                "replayable sources and verified order",
            )?;
            require(
                self.cursor.seed == other.cursor.seed,
                "identical order seeds",
            )?;
            require(
                self.realized_chain(k) == other.realized_chain(k),
                "the realized segment chain",
            )?;
        }
        Ok(())
    }

    /// JOIN: W5 compares the installed cut under the writer fence. Bind
    /// its cursor digest before replacing the stored predecessor.
    pub fn restore(&self, cut: ObjectId, stored: ObjectId, limit: usize) -> Result<OrderRecord> {
        let mut result = OrderRecord::Cursor(self.cursor.clone());
        require(
            self.cursor.k > 0 && cut == self.current_cut && result.id(limit)? == stored,
            "the committed cut and stored cursor IDs",
        )?;
        if let OrderRecord::Cursor(c) = &mut result {
            c.boundary = Boundary::CommittedCut(cut);
        }
        Ok(result)
    }

    /// Check both state and reduction compatibility at the cut. No pending
    /// positions or permutation cache from the previous world survive.
    pub fn reshard(
        &self,
        cut: ObjectId,
        stored: ObjectId,
        world: u64,
        limit: usize,
        mapping: impl FnOnce(&OrderCursor, u64) -> Result<Option<ObjectId>>,
    ) -> Result<(OrderRecord, Playback)> {
        require(
            world != 0 && world != self.cursor.world,
            "a changed nonzero world size",
        )?;
        let mut result = self.restore(cut, stored, limit)?;
        if let OrderRecord::Cursor(c) = &mut result {
            c.carry = mapping(c, world)?;
            c.world = world;
        }
        Ok((result, Playback::ContinuedResharded { at: self.cursor.k }))
    }
}
