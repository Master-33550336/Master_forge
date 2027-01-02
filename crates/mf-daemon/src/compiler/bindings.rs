//! Assemble resolved records. These local checks do not certify a schedule,
//! prove its maps or authorize dispatch.
use super::MemoryPlan;
use mf_air::se3::Digest;
use mf_types::{
    Reason,
    records::{
        Arithmetic, Capacity, PhysicalBuffer, Placement, Program, ProgramMaps, RegionSupport,
        Support,
    },
};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy)]
pub struct RecordLimits {
    pub bytes: usize,
    pub depth: usize,
}

/// Inputs are the resolved arithmetic, placement and source maps in order.
/// Issue neither ID for an unencodable or overflowing placement.
pub(super) fn assemble_program(
    (arithmetic, placement, maps): (Arithmetic, Placement, ProgramMaps),
    limits: RecordLimits,
) -> Result<Program, Reason> {
    let mut ids = BTreeSet::new();
    for b in &placement.buffers {
        if !ids.insert(b.id) {
            return Err(Reason::Duplicate);
        }
        if b.alignment == 0
            || !b.offset.is_multiple_of(b.alignment)
            || b.offset.checked_add(b.capacity).is_none()
        {
            return Err(Reason::Malformed);
        }
    }
    let schedule_id = arithmetic.schedule_id(limits.bytes, limits.depth)?;
    let program = Program {
        schedule_id,
        arithmetic,
        placement,
        maps,
    };
    program.program_id(limits.bytes, limits.depth)?;
    Ok(program)
}

impl MemoryPlan {
    /// Bind the single entry pool in allocation order: parameters, each
    /// row's results and optional child frame, then state drafts. Child
    /// offsets within each frame remain relative to its reserved span.
    /// Validate the complete binding before changing any output.
    pub fn bind_pool(
        &self,
        buffers: &mut [PhysicalBuffer],
        capacity: &mut Capacity,
    ) -> Result<(), Reason> {
        if self.required() > capacity.available_bytes {
            return Err(Reason::Quota);
        }
        let f = self.entry();
        let spans = f
            .parameters
            .iter()
            .chain(
                f.results
                    .iter()
                    .zip(&f.children)
                    .flat_map(|(values, frame)| values.iter().chain(frame)),
            )
            .chain(&f.drafts);
        let mut ids = BTreeSet::new();
        let mut check = spans.clone();
        for b in buffers.iter() {
            let span = check.next().ok_or(Reason::Surplus)?;
            if !ids.insert(b.id) {
                return Err(Reason::Duplicate);
            }
            if b.alignment == 0
                || !self.alignment().is_multiple_of(b.alignment)
                || span.end > self.required()
                || !span.start.is_multiple_of(b.alignment)
                || b.capacity != span.end - span.start
            {
                return Err(Reason::Malformed);
            }
        }
        if check.next().is_some() {
            return Err(Reason::Missing);
        }
        for (b, span) in buffers.iter_mut().zip(spans) {
            b.offset = span.start;
        }
        capacity.required_bytes = self.required();
        Ok(())
    }
}

/// Compare a reopened support response with the exact query and live
/// inventory. The caller must still verify the referenced evidence.
pub fn current_support(
    reply: &RegionSupport,
    query: Digest,
    epoch: u64,
    device: Digest,
    driver: Digest,
) -> bool {
    reply.query == query
        && reply.inventory_epoch == epoch
        && reply.device == device
        && reply.driver == driver
        && matches!(reply.answer, Support::Yes(_))
}
