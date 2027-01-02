//! Single synchronous pool. Offsets are relative to the start of each
//! frame. A call reuses a preallocated subframe after joining all readers.
//! No buffer is donated, and no operation is repeated to meet a budget.

use super::{Order, OrderedRegion, RegionFacts, ValueFacts};
use mf_air::se3;
use mf_air::v3_types::{Role, StateLaw};
use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct PoolLimits {
    /// Required byte alignment of the base and every slot.
    pub alignment: u64,
    pub capacity: u64,
    /// Other simultaneous reservations including weights outside the frame,
    /// scratch, staging, slack, recovery, forks and quarantined allocations.
    pub reserved: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MemoryError {
    Root,
    Alignment,
    Unbounded,
    Overflow,
    Grant { required: u64, granted: u64 },
    Capacity { required: u64, available: u64 },
}

impl std::fmt::Display for MemoryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Root => f.write_str("Use the order for this design."),
            Self::Alignment => f.write_str("Supply a nonzero pool alignment in bytes."),
            Self::Unbounded => {
                f.write_str("Supply fixed sizes and a bounded state and child schedule.")
            }
            Self::Overflow => f.write_str("Byte counts overflow. Reduce the frame or reservation."),
            Self::Grant { required, granted } => {
                write!(f, "Request {required} bytes. The grant covers {granted}.")
            }
            Self::Capacity {
                required,
                available,
            } => write!(
                f,
                "Choose a smaller plan. It needs {required} bytes and only {available} are available."
            ),
        }
    }
}
impl std::error::Error for MemoryError {}

#[derive(Debug, Default)]
pub struct Frame {
    pub parameters: Vec<Range<u64>>,
    /// Row then result port, in submitted order.
    pub results: Vec<Vec<Range<u64>>>,
    /// At each call, the selected child's offsets are relative to this span.
    pub children: Vec<Option<Range<u64>>>,
    /// Separate destination for each state link, including passthroughs.
    pub drafts: Vec<Range<u64>>,
    /// Simultaneously occupied bytes, including child frame reservations.
    pub live_peak: u64,
    /// High end of the packed frame, including alignment holes.
    pub bytes: u64,
}

#[derive(Debug)]
pub struct MemoryPlan {
    frames: Vec<Frame>,
    /// Packed entry frame plus simultaneous reservations, in bytes.
    required: u64,
    alignment: u64,
}

impl MemoryPlan {
    pub fn required(&self) -> u64 {
        self.required
    }
    pub(super) fn alignment(&self) -> u64 {
        self.alignment
    }
    pub fn frames(&self) -> &[Frame] {
        &self.frames
    }

    pub fn entry(&self) -> &Frame {
        self.frames.last().expect("checked program has an entry")
    }
}

struct Pool {
    alignment: u64,
    // Disjoint half-open spans. Empty values never occupy a slot.
    free: BTreeMap<u64, u64>,
    ending: Vec<Vec<Range<u64>>>,
    live: u64,
    peak: u64,
    bytes: u64,
}

impl Pool {
    fn aligned(&self, n: u64) -> Option<u64> {
        let pad = (self.alignment - n % self.alignment) % self.alignment;
        n.checked_add(pad)
    }

    // Each saved version is addressable independently. The last payload
    // needs no trailing padding. A single version needs no stride.
    fn history(&self, size: u64, delay: u64) -> Result<u64, MemoryError> {
        if delay == 1 {
            return Ok(size);
        }
        self.aligned(size)
            .and_then(|stride| stride.checked_mul(delay - 1))
            .and_then(|prefix| prefix.checked_add(size))
            .ok_or(MemoryError::Overflow)
    }

    fn take(&mut self, size: u64, through: usize) -> Result<Range<u64>, MemoryError> {
        if size == 0 {
            return Ok(0..0);
        }
        // Search in offset order. Compute padding by subtraction so that
        // rounding near the end of the address space cannot wrap.
        let (lo, hi, start, end) = self
            .free
            .iter()
            .find_map(|(&lo, &hi)| {
                let start = self.aligned(lo)?;
                let end = start.checked_add(size)?;
                (end <= hi).then_some((lo, hi, start, end))
            })
            .ok_or(MemoryError::Overflow)?;
        self.free.remove(&lo);
        if lo < start {
            self.free.insert(lo, start);
        }
        if end < hi {
            self.free.insert(end, hi);
        }
        self.live = self.live.checked_add(size).ok_or(MemoryError::Overflow)?;
        self.peak = self.peak.max(self.live);
        self.bytes = self.bytes.max(end);
        self.ending[through].push(start..end);
        Ok(start..end)
    }

    fn join(&mut self, time: usize) {
        for span in self.ending[time].drain(..) {
            let (mut lo, mut hi) = (span.start, span.end);
            self.live -= hi - lo;
            if let Some((&start, &end)) = self.free.range(..lo).next_back()
                && end == lo
            {
                lo = start;
                self.free.remove(&lo);
            }
            if let Some(end) = self.free.remove(&hi) {
                hi = end;
            }
            self.free.insert(lo, hi);
        }
    }
}

fn bytes(value: &ValueFacts<'_>) -> Result<u64, MemoryError> {
    value.bytes.ok_or(MemoryError::Unbounded)
}

fn pack(
    region: &RegionFacts<'_>,
    order: &OrderedRegion<'_>,
    earlier: &[Frame],
    alignment: u64,
) -> Result<Frame, MemoryError> {
    let exit = region.rows.len() + 1;
    let mut pool = Pool {
        alignment,
        free: BTreeMap::from([(0, u64::MAX)]),
        ending: vec![Vec::new(); exit + 1],
        live: 0,
        peak: 0,
        bytes: 0,
    };
    let mut frame = Frame::default();
    for param in &region.parameters {
        let size = bytes(param)?;
        let (size, through) = match param.port.role {
            Role::State {
                law: StateLaw::Recurrent,
                delay,
            } => (pool.history(size, delay)?, exit),
            Role::State {
                law: StateLaw::Append(_),
                ..
            } => return Err(MemoryError::Unbounded),
            _ => (size, param.last_use),
        };
        frame.parameters.push(pool.take(size, through)?);
    }
    pool.join(0);
    for round in order.rounds() {
        for i in round.clone() {
            let row = &region.rows[i];
            let mut results = Vec::new();
            for value in &row.results {
                results.push(pool.take(bytes(value)?, value.last_use)?);
            }
            frame.results.push(results);
            let node = row.node;
            let child = if node.children.is_empty() {
                None
            } else {
                // Branches are mutually exclusive. Scan and map are serial
                // here, with carry copied out before the next invocation.
                match node.operation.as_str() {
                    "core.ctrl/call@1" | "core.ctrl/cond@1" | "core.ctrl/switch@1"
                    | "core.ctrl/scan@1" | "core.ctrl/map@1" => (),
                    _ => return Err(MemoryError::Unbounded),
                }
                let size = node
                    .children
                    .iter()
                    .map(|&c| earlier[c].bytes)
                    .max()
                    .unwrap();
                Some(pool.take(size, i + 1)?)
            };
            frame.children.push(child);
        }
        // The last user in an earlier row of this round may still be
        // reading while a later row writes. Release only after the barrier.
        for i in round.clone() {
            pool.join(i + 1);
        }
    }
    for link in &region.region.states {
        let param = &region.parameters[link.parameter as usize];
        frame.drafts.push(pool.take(bytes(param)?, exit)?);
    }
    frame.live_peak = pool.peak;
    frame.bytes = pool.bytes;
    Ok(frame)
}

/// Use MemoryPlan::bind_pool for a single pool. This is a local candidate
/// only. Admission still needs the complete placement, reservations and fences.
pub fn plan_state(
    root: se3::Digest,
    schedule: &Order<'_>,
    granted: u64,
    limits: PoolLimits,
) -> Result<MemoryPlan, MemoryError> {
    if root != schedule.root() {
        return Err(MemoryError::Root);
    }
    if limits.alignment == 0 {
        return Err(MemoryError::Alignment);
    }
    let mut frames = Vec::new();
    for (region, order) in schedule.facts.regions().iter().zip(schedule.regions()) {
        frames.push(pack(region, order, &frames, limits.alignment)?);
    }
    let entry = frames.last().expect("checked program has an entry");
    let required = entry
        .bytes
        .checked_add(limits.reserved)
        .ok_or(MemoryError::Overflow)?;
    if required > granted {
        return Err(MemoryError::Grant { required, granted });
    }
    if required > limits.capacity {
        return Err(MemoryError::Capacity {
            required,
            available: limits.capacity,
        });
    }
    Ok(MemoryPlan {
        frames,
        required,
        alignment: limits.alignment,
    })
}
