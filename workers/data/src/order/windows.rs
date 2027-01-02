use super::{Error, Result, Tail, Window, ascending, require};

/// Counts over stride-aligned starts inside one logical record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Starts {
    pub full: u64,
    eligible: u64,
    pub excluded: u64,
    stride: u64,
}

impl Starts {
    pub fn eligible(&self) -> u64 {
        self.eligible
    }
    pub fn iter(&self) -> impl Iterator<Item = u64> {
        (0..self.eligible).map(|j| j * self.stride)
    }
}

impl Window {
    pub(super) fn check(&self) -> Result<()> {
        require(
            self.length != 0 && self.stride != 0 && self.alignment != 0,
            "window length, stride and alignment",
        )?;
        require(
            ascending(&self.scored) && self.scored.last().is_some_and(|&s| s < self.length),
            "scored positions",
        )
    }

    /// A padded start needs a real target, even for sparse scoring.
    pub fn starts(&self, length: u64) -> Result<Starts> {
        self.check()?;
        let margin = self.context.checked_add(self.horizon).ok_or(Error::Limit)?;
        let span = margin.checked_add(self.length).ok_or(Error::Limit)?;
        let count = |required| {
            length
                .checked_sub(required)
                .map_or(0, |room| room / self.stride + 1)
        };
        let full = count(span);
        let eligible = match self.tail {
            Tail::Drop => full,
            Tail::Pad(_) => count(margin + self.scored[0] + 1),
        };
        Ok(Starts {
            full,
            eligible,
            excluded: length.div_ceil(self.stride) - eligible,
            stride: self.stride,
        })
    }
}
