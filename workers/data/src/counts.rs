//! Validation totals.
use mf_types::records::{Disposition, ReasonCount, Set};
use std::{collections::BTreeMap, fmt};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    Accepted,
    Rejected(&'a str),
    Quarantined(&'a str),
}

#[derive(Default)]
pub struct Counts {
    framed: u64,
    accepted: u64,
    rejected: u64,
    quarantined: u64,
    rejected_reasons: BTreeMap<String, u64>,
    quarantined_reasons: BTreeMap<String, u64>,
}

pub struct Totals {
    pub framed: u64,
    pub accepted: u64,
    pub rejected: u64,
    pub quarantined: u64,
    pub reasons: Set<ReasonCount>,
}

#[derive(Debug)]
pub struct CountOverflow;
impl fmt::Display for CountOverflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Too many framed rows. Check the source inventory and framing.")
    }
}
impl std::error::Error for CountOverflow {}

impl Counts {
    pub fn record(&mut self, row: Row<'_>) -> Result<(), CountOverflow> {
        // Every other counter is bounded by framed. Update it first, so a
        // failed increment leaves the complete previous prefix intact.
        self.framed = self.framed.checked_add(1).ok_or(CountOverflow)?;
        let (counts, reason) = match row {
            Row::Accepted => {
                self.accepted += 1;
                return Ok(());
            }
            Row::Rejected(reason) => {
                self.rejected += 1;
                (&mut self.rejected_reasons, reason)
            }
            Row::Quarantined(reason) => {
                self.quarantined += 1;
                (&mut self.quarantined_reasons, reason)
            }
        };
        if let Some(count) = counts.get_mut(reason) {
            *count += 1;
        } else {
            counts.insert(reason.to_owned(), 1);
        }
        Ok(())
    }

    pub fn finish(self) -> Totals {
        let mut reasons = Vec::new();
        // Set order compares the disposition tag, then the reason's
        // little-endian length and bytes. Each pair occurs only once.
        for (disposition, counts) in [
            (Disposition::Rejected, self.rejected_reasons),
            (Disposition::Quarantined, self.quarantined_reasons),
        ] {
            let start = reasons.len();
            reasons.extend(counts.into_iter().map(|(reason, count)| ReasonCount {
                disposition: disposition.clone(),
                reason,
                count,
            }));
            reasons[start..].sort_unstable_by(|a, b| {
                (a.reason.len() as u64)
                    .to_le_bytes()
                    .cmp(&(b.reason.len() as u64).to_le_bytes())
                    .then_with(|| a.reason.cmp(&b.reason))
            });
        }
        Totals {
            framed: self.framed,
            accepted: self.accepted,
            rejected: self.rejected,
            quarantined: self.quarantined,
            reasons: Set(reasons),
        }
    }
}
