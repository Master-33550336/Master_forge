use super::{Error::ReferenceTooLarge, Result};
use std::time::Instant;

/// The permitted working memory and absolute monotonic deadline for this
/// invocation. Repeated calls on one assignment share the same deadline.
#[derive(Clone, Copy, Debug)]
pub struct ReferenceBudget {
    pub memory_bytes: usize,
    pub deadline: Instant,
}

impl ReferenceBudget {
    pub(super) fn check(self) -> Result<()> {
        if Instant::now() >= self.deadline {
            Err(ReferenceTooLarge)
        } else {
            Ok(())
        }
    }

    pub(super) fn poll(self, i: usize) -> Result<()> {
        // Amortize clock reads. Always check again before publishing a result.
        if i.is_multiple_of(1024) {
            self.check()?;
        }
        Ok(())
    }

    pub(super) fn reserve<T>(&mut self, count: usize) -> Result<()> {
        let bytes = count.checked_mul(size_of::<T>()).ok_or(ReferenceTooLarge)?;
        if bytes > isize::MAX as usize {
            return Err(ReferenceTooLarge);
        }
        self.memory_bytes = self
            .memory_bytes
            .checked_sub(bytes)
            .ok_or(ReferenceTooLarge)?;
        Ok(())
    }
}

pub(super) fn poll(budget: Option<ReferenceBudget>, i: usize) -> Result<()> {
    if let Some(budget) = budget {
        budget.poll(i)?;
    }
    Ok(())
}
