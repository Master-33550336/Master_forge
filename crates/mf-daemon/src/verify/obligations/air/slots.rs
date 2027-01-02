//! Structural coverage only. A matching answer still needs its evidence,
//! applicability and current policy checked before use.
use super::{LinkPosition, RetainedSites};
use mf_types::records::{Action, FiniteRequest, FiniteResponse, Slot};
use mf_types::{ObjectType, Reason};
use std::collections::BTreeMap;

impl RetainedSites {
    /// The use family for one retained segment. Resolve each link against
    /// the pinned declarations in declaration order, independently of any
    /// generated request. Even a skipped use needs an explicit disposition.
    pub fn required_uses(
        &self,
        action: Action,
        mut declarations: impl FnMut(usize, LinkPosition, usize) -> Result<Vec<Slot>, Reason>,
    ) -> Result<FiniteRequest, Reason> {
        let mut required = Vec::new();
        for (row, link, source) in self.uses() {
            let position = match link {
                LinkPosition::Operand(i) | LinkPosition::Child(i) | LinkPosition::Exit(i) => i,
            };
            let slots = declarations(row, link, source)?;
            if slots.is_empty() {
                return Err(Reason::Missing);
            }
            for slot in slots {
                if slot.action != action || slot.use_position != position as u64 {
                    return Err(Reason::Malformed);
                }
                if slot.applicability.trim().is_empty() {
                    return Err(Reason::Missing);
                }
                required.push(slot);
            }
        }
        Ok(FiniteRequest {
            design: *self.id.as_bytes(),
            required,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotStatus {
    Match,
    Missing,
    Duplicate,
    Surplus,
    WrongField,
}

/// Indices are positions in the ordered sequences, including any excess tail.
#[derive(Debug)]
#[must_use]
pub struct Reconciliation {
    pub generated: Vec<SlotStatus>,
    pub answers: Vec<SlotStatus>,
}

/// Bind the response to its actual request, then judge both independently.
/// The caller supplies the enclosing record byte and depth limits.
/// Match describes the slot and claim binding only, never the proof result.
pub fn reconcile(
    required: &FiniteRequest,
    generated: &FiniteRequest,
    response: &FiniteResponse,
    limit: usize,
    depth: usize,
) -> Result<Reconciliation, Reason> {
    if required.design != generated.design {
        return Err(Reason::Digest);
    }
    let bytes = generated.encode(limit, depth)?;
    if ObjectType::BLOB.id_of(&bytes).as_bytes() != &response.request {
        return Err(Reason::Digest);
    }
    let expected = &required.required;
    let generated = compare(expected, &generated.required, |slot| slot, limit, depth)?;
    let mut answers = compare(
        expected,
        &response.answers,
        |entry| &entry.slot,
        limit,
        depth,
    )?;
    for (status, entry) in answers.iter_mut().zip(&response.answers) {
        if *status == SlotStatus::Match && entry.answer.claim != entry.slot.claim {
            *status = SlotStatus::WrongField;
        }
    }
    Ok(Reconciliation { generated, answers })
}

fn compare<T>(
    required: &[Slot],
    supplied: &[T],
    slot: fn(&T) -> &Slot,
    limit: usize,
    depth: usize,
) -> Result<Vec<SlotStatus>, Reason> {
    use SlotStatus::{Duplicate, Match, Missing, Surplus, WrongField};
    let mut statuses = Vec::with_capacity(required.len().max(supplied.len()));
    // Reserve exact matches first. A second copy cannot consume the
    // occurrence that already matches in its own position.
    let mut remaining = BTreeMap::new();
    for (i, expected) in required.iter().enumerate() {
        let status = match supplied.get(i) {
            None => Missing,
            Some(item) if slot(item) == expected => Match,
            Some(_) => WrongField,
        };
        statuses.push(status);
        if status != Match {
            *remaining
                .entry(expected.encode(limit, depth)?)
                .or_insert(0usize) += 1;
        }
    }
    if remaining.is_empty() && supplied.len() == required.len() {
        return Ok(statuses);
    }
    for (expected, status) in required.iter().zip(&statuses) {
        if *status == Match {
            remaining.entry(expected.encode(limit, depth)?).or_default();
        }
    }
    statuses.resize(statuses.len().max(supplied.len()), Surplus);
    for (item, status) in supplied.iter().zip(&mut statuses) {
        if *status != Match {
            let key = slot(item).encode(limit, depth)?;
            if let Some(left) = remaining.get_mut(&key) {
                if *left == 0 {
                    *status = Duplicate;
                } else {
                    *left -= 1;
                }
            }
        }
    }
    Ok(statuses)
}
